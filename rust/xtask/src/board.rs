//! Autoteste da placa: pede pela porta serial que o firmware jogue todos os jogos do cartão com o
//! roteiro de `nes_core::trial`, sem esperar o vídeo, e confere cada um com o mesmo jogo rodando
//! no PC. A imagem tem que ser igual em todos os quadros, e o pior quadro tem que caber no tempo
//! de um quadro de tela.

use crate::roms;
use crate::snes::with_console;
use nes_core::{Nes, trial};
use serialport::{SerialPort, SerialPortType};
use snes_core::cart::copier_header;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// VID e PID da porta serial do firmware (`board/src/serial.rs`)
const USB_ID: (u16, u16) = (0x16C0, 0x27DD);
/// tempo de um quadro de tela, em microssegundos
const FRAME_US: u32 = 16_667;
/// a placa sem dizer nada por este tempo, para cada minuto de jogo, travou (30 segundos de um
/// jogo pesado levam uns 30 s)
const SILENCE: Duration = Duration::from_secs(90);

/// O jogo no PC: a soma da imagem de `frames` quadros (`None` se o núcleo não abre).
fn on_pc(rom: &[u8], snes: bool, frames: u32) -> Option<u32> {
    if snes {
        return with_console(rom, |snes| {
            (0..frames).fold(trial::DIGEST, |h, f| {
                snes.bus.pads = [trial::snes_buttons(f), 0];
                snes.run_frame();
                snes.bus.spc.dsp.n = 0;
                snes_core::line::digest(h, snes.bus.ppu.screen)
            })
        })
        .ok();
    }
    let mut nes = Box::new(Nes::<false>::new(rom).ok()?);
    Some((0..frames).fold(trial::DIGEST, |h, f| {
        nes.bus.pad = [trial::buttons(f), 0];
        nes.run_frame();
        trial::digest_frame(h, &nes.bus.ppu.fb)
    }))
}

/// A soma da imagem de cada jogo de `roms/` que a placa jogou, pela soma do arquivo.
fn expected(played: &HashSet<u32>, frames: u32, folder: Option<&str>) -> HashMap<u32, Option<u32>> {
    let mut games = roms::games();
    if let Some(Ok(more)) = folder.map(std::fs::read_dir) {
        games.extend(more.flatten().map(|e| e.path()));
    }
    let (next, out) = (AtomicUsize::new(0), Mutex::new(HashMap::new()));
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(p) = games.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Ok(rom) = std::fs::read(p) else { continue };
                    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                    let snes = ["sfc", "smc"].iter().any(|e| ext.eq_ignore_ascii_case(e));
                    let header = if snes { copier_header(rom.len()) } else { 0 };
                    let id = trial::digest(trial::DIGEST, &rom[header..]);
                    if !played.contains(&id) {
                        continue;
                    }
                    let image = on_pc(&rom, snes, frames);
                    if let Ok(mut out) = out.lock() {
                        out.insert(id, image);
                    }
                }
            });
        }
    });
    out.into_inner().unwrap_or_default()
}

/// A porta da placa: a pedida ou, sem pedir, a que tem o VID e o PID do firmware.
pub fn find_port(asked: Option<&str>) -> Result<String, String> {
    if let Some(p) = asked {
        return Ok(p.into());
    }
    let ports = serialport::available_ports().map_err(|e| e.to_string())?;
    let ours = ports
        .into_iter()
        .find(|p| matches!(&p.port_type, SerialPortType::UsbPort(u) if (u.vid, u.pid) == USB_ID));
    Ok(ours
        .ok_or("a placa não apareceu como porta serial (está ligada e com o firmware rodando?)")?
        .port_name)
}

/// As linhas do log, uma a uma, enquanto a placa falar.
pub struct Lines {
    pub port: Box<dyn SerialPort>,
    buf: Vec<u8>,
}

impl Lines {
    pub fn next(&mut self, wait: Duration) -> Option<String> {
        let start = Instant::now();
        loop {
            if let Some(k) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=k).collect();
                return Some(String::from_utf8_lossy(&line).trim_end().to_string());
            }
            if start.elapsed() > wait {
                return None;
            }
            let mut chunk = [0u8; 1024];
            if let Ok(n) = self.port.read(&mut chunk) {
                self.buf.extend_from_slice(&chunk[..n]);
            }
        }
    }
}

/// O valor de `key=` numa linha do autoteste.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let at = line.find(&format!(" {key}="))? + key.len() + 2;
    let rest = &line[at..];
    Some(if key == "nome" {
        rest
    } else {
        rest.split(' ').next().unwrap_or(rest)
    })
}

/// O resultado de um jogo.
struct Row {
    name: String,
    mean: u32,
    worst: u32,
    over: u32,
    misses: u32,
    /// linhas de vídeo que o segundo núcleo não deixou prontas a tempo
    late: u32,
    /// graus que o chip esquentou desde o boot
    warming: i32,
    /// a soma do arquivo e a da imagem de todos os quadros
    rom: u32,
    image: u32,
}

fn parse(line: &str) -> Option<Row> {
    let num = |k| field(line, k).and_then(|v| v.parse::<u32>().ok());
    let hex = |k| field(line, k).and_then(|v| u32::from_str_radix(v, 16).ok());
    Some(Row {
        name: field(line, "nome")?.into(),
        mean: num("media")?,
        worst: num("pior")?,
        over: num("acima")?,
        misses: num("faltas")?,
        late: num("tarde")?,
        warming: field(line, "aqueceu")?.parse().ok()?,
        rom: hex("rom")?,
        image: hex("imagem")?,
    })
}

/// `3,17-20,50-` -> os jogos 3, 17 a 20 e do 50 em diante.
fn ranges(list: &str) -> Option<Vec<Range<u16>>> {
    /// o maior número que cabe no pedido
    const LAST: u16 = 0x3FFF;
    list.split(',')
        .map(|part| {
            let (from, to) = match part.split_once('-') {
                None => (part, part),
                Some((from, to)) => (from, to),
            };
            let from = from.parse().ok()?;
            let to = if to.is_empty() {
                LAST
            } else {
                to.parse::<u16>().ok()?.checked_add(1)?
            };
            (from < to && to <= LAST).then_some(from..to)
        })
        .collect()
}

/// Abre a porta da placa. Ela responde repetindo o log guardado.
pub fn open(name: &str) -> Result<Lines, String> {
    let mut port = serialport::new(name, 115_200)
        .timeout(Duration::from_millis(200))
        .dtr_on_open(false)
        .open()
        .map_err(|e| format!("{name}: {e}"))?;
    std::thread::sleep(Duration::from_millis(300));
    port.write_data_terminal_ready(true)
        .map_err(|e| e.to_string())?;
    Ok(Lines {
        port,
        buf: Vec::new(),
    })
}

/// Reinicia a placa no degrau de relógio `step` (`board/src/clock.rs`, `MODES`), com a tensão
/// dele ou com outra, espera a porta voltar e mostra o log da partida. Vale até a placa reiniciar.
fn restart_in(asked: Option<&str>, step: u8, millivolts: u16) -> Result<(), String> {
    let name = find_port(asked)?;
    let mut lines = open(&name)?;
    let volts = u8::try_from(millivolts / 50).unwrap_or(0) & 0x7F;
    lines
        .port
        .write_all(&[0xFD, step & 0x7F, volts])
        .map_err(|e| e.to_string())?;
    // o pedido só é lido no menu, e a ROM leva meio segundo para reiniciar: espera a porta sumir
    let start = Instant::now();
    while find_port(None).is_ok() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(lines);
    while find_port(None).is_err() {
        if start.elapsed() > Duration::from_secs(30) {
            return Err("a placa não voltou depois de trocar o relógio".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    // até ela ler o cartão e chegar ao menu
    std::thread::sleep(Duration::from_secs(4));
    let mut lines = open(&find_port(asked)?)?;
    while let Some(line) = lines.next(Duration::from_millis(1500)) {
        println!("{line}");
    }
    Ok(())
}

/// `cargo xtask board [--port COM5] [--clock 1 [--millivolts 1250]] [--games 3,17-20]
/// [--minutes 2] [--roms pasta]`: sem `--games`, a coleção inteira; com `--clock`, num outro degrau de relógio;
/// com `--minutes`, cada jogo segue por tantos minutos depois do roteiro, com botões sorteados.
/// Os jogos do PC são os de `roms/` e os da pasta de `--roms`.
pub fn board(args: &[String]) -> Result<bool, String> {
    let option = |name: &str| {
        let at = args.iter().position(|a| a == name)?;
        args.get(at + 1).map(String::as_str)
    };
    let asked = ranges(option("--games").unwrap_or("0-"))
        .ok_or("--games pede números de jogo, como 3,17-20")?;
    let number = |name: &str| {
        option(name)
            .map(|v| {
                v.parse::<u16>()
                    .map_err(|_| format!("{name} pede um número"))
            })
            .transpose()
    };
    let minutes = number("--minutes")?.unwrap_or(0);
    if minutes > 15 {
        return Err("--minutes vai de 0 a 15".into());
    }
    if let Some(step) = number("--clock")? {
        let millivolts = number("--millivolts")?.unwrap_or(0);
        restart_in(option("--port"), step as u8, millivolts)?;
    }
    let mut lines = open(&find_port(option("--port"))?)?;
    // o log repetido: passa
    while lines.next(Duration::from_millis(1500)).is_some() {}

    let (mut rows, mut refused) = (Vec::new(), Vec::new());
    for Range { start, end } in asked {
        let seven = |v: u16, shift: u16| (v >> shift & 0x7F) as u8;
        let packet = [
            0xFE,
            seven(start, 0),
            seven(start, 7),
            seven(end, 0),
            seven(end, 7),
            minutes as u8,
        ];
        lines.port.write_all(&packet).map_err(|e| e.to_string())?;
        let mut current = String::from("(antes do primeiro jogo)");
        loop {
            let Some(line) = lines.next(SILENCE * (1 + u32::from(minutes))) else {
                return Err(format!("a placa parou de responder em: {current}"));
            };
            println!("{line}");
            if line == "autoteste: fim" {
                break;
            }
            if let Some(row) = parse(&line) {
                rows.push(row);
            } else if line.contains(" erro=") {
                refused.push(line);
            } else if line.contains(" abrindo ") {
                current = line;
            }
        }
    }

    eprintln!("jogando os mesmos jogos no PC...");
    let frames = trial::FRAMES + u32::from(minutes) * trial::MINUTE;
    let pc = expected(
        &rows.iter().map(|r| r.rom).collect(),
        frames,
        option("--roms"),
    );
    // `None`: o arquivo do cartão não está em `roms/` nem na pasta pedida
    let same = |r: &Row| pc.get(&r.rom).map(|image| *image == Some(r.image));
    rows.sort_by_key(|r| std::cmp::Reverse(r.worst));
    println!(
        "\n  média   pior  acima  faltas  imagem  jogo (tempos em ms, do mais pesado ao mais leve)"
    );
    for r in &rows {
        let image = match same(r) {
            Some(true) => "igual",
            Some(false) => "OUTRA",
            None => "?",
        };
        println!(
            "{:7.2}{:7.2}{:7}{:8}  {image:6}  {}",
            f64::from(r.mean) / 1000.0,
            f64::from(r.worst) / 1000.0,
            r.over,
            r.misses,
            r.name
        );
    }
    let slow = rows.iter().filter(|r| r.worst > FRAME_US).count();
    let wrong = rows.iter().filter(|r| same(r) == Some(false)).count();
    let late: u32 = rows.iter().map(|r| r.late).sum();
    let warming = rows.iter().map(|r| r.warming).max().unwrap_or(0);
    println!(
        "\n{} jogos: {} com todo quadro dentro de {:.2} ms, {slow} com algum acima; {wrong} com imagem diferente da do PC; {} não abriram",
        rows.len() + refused.len(),
        rows.len() - slow,
        f64::from(FRAME_US) / 1000.0,
        refused.len()
    );
    println!("{late} linhas de vídeo atrasadas; o chip esquentou até {warming} graus");
    for line in &refused {
        println!("{line}");
    }
    Ok(slow == 0 && wrong == 0 && late == 0 && refused.is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn game_ranges() {
        assert_eq!(
            super::ranges("3,17-20,50-"),
            Some(vec![3..4, 17..21, 50..0x3FFF])
        );
        assert_eq!(super::ranges("20-17"), None);
        assert_eq!(super::ranges("tudo"), None);
    }
}
