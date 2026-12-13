//! Autoteste da placa: pede pela porta serial que o firmware jogue todos os jogos do cartão com o
//! roteiro de `nes_core::trial`, sem esperar o vídeo, e confere cada um com o mesmo jogo rodando
//! no PC. A imagem tem que ser igual em todos os quadros, e o pior quadro tem que caber no tempo
//! de um quadro de tela.

use crate::roms;
use nes_core::{Nes, trial};
use serialport::{SerialPort, SerialPortType};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// VID e PID da porta serial do firmware (`board/src/serial.rs`)
const USB_ID: (u16, u16) = (0x16C0, 0x27DD);
/// tempo de um quadro de tela, em microssegundos
const FRAME_US: u32 = 16_667;
/// a placa sem dizer nada por este tempo travou (um jogo pesado leva uns 30 s)
const SILENCE: Duration = Duration::from_secs(90);

/// O jogo no PC: a soma da imagem de todos os quadros do roteiro (`None` se o núcleo não abre).
fn on_pc(rom: &[u8]) -> Option<u32> {
    let mut nes = Box::new(Nes::<false>::new(rom).ok()?);
    Some((0..trial::FRAMES).fold(trial::DIGEST, |h, f| {
        nes.bus.pad = [trial::buttons(f), 0];
        nes.run_frame();
        trial::digest_frame(h, &nes.bus.ppu.fb)
    }))
}

/// A soma da imagem de cada jogo de `roms/`, pela soma do arquivo.
fn expected() -> HashMap<u32, Option<u32>> {
    let games = roms::games();
    let (next, out) = (AtomicUsize::new(0), Mutex::new(HashMap::new()));
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(p) = games.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Ok(rom) = std::fs::read(p) else { continue };
                    let entry = (trial::digest(trial::DIGEST, &rom), on_pc(&rom));
                    if let Ok(mut out) = out.lock() {
                        out.insert(entry.0, entry.1);
                    }
                }
            });
        }
    });
    out.into_inner().unwrap_or_default()
}

/// A porta da placa: a pedida ou, sem pedir, a que tem o VID e o PID do firmware.
fn find_port(asked: Option<&str>) -> Result<String, String> {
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
struct Lines {
    port: Box<dyn SerialPort>,
    buf: Vec<u8>,
}

impl Lines {
    fn next(&mut self, wait: Duration) -> Option<String> {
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
    /// a imagem é a do PC (`None`: o arquivo do cartão não está em `roms/`)
    same: Option<bool>,
}

fn parse(line: &str, pc: &HashMap<u32, Option<u32>>) -> Option<Row> {
    let num = |k| field(line, k).and_then(|v| v.parse::<u32>().ok());
    let hex = |k| field(line, k).and_then(|v| u32::from_str_radix(v, 16).ok());
    Some(Row {
        name: field(line, "nome")?.into(),
        mean: num("media")?,
        worst: num("pior")?,
        over: num("acima")?,
        misses: num("faltas")?,
        same: pc.get(&hex("rom")?).map(|img| *img == hex("imagem")),
    })
}

/// `cargo xtask board [--port COM5] [--from jogo]`
pub fn board(args: &[String]) -> Result<bool, String> {
    let option = |name: &str| {
        let at = args.iter().position(|a| a == name)?;
        args.get(at + 1).map(String::as_str)
    };
    let from: u16 = match option("--from") {
        Some(n) => n.parse().map_err(|_| "--from pede um número")?,
        None => 0,
    };
    let name = find_port(option("--port"))?;
    eprintln!("jogando a coleção no PC...");
    let pc = expected();
    let mut port = serialport::new(&name, 115_200)
        .timeout(Duration::from_millis(200))
        .dtr_on_open(false)
        .open()
        .map_err(|e| format!("{name}: {e}"))?;
    std::thread::sleep(Duration::from_millis(300));
    port.write_data_terminal_ready(true)
        .map_err(|e| e.to_string())?;
    let mut lines = Lines {
        port,
        buf: Vec::new(),
    };
    // ao abrir a porta a placa repete o log guardado: passa
    while lines.next(Duration::from_millis(1500)).is_some() {}
    lines
        .port
        .write_all(&[0xFE, (from & 0x7F) as u8, (from >> 7) as u8])
        .map_err(|e| e.to_string())?;

    let (mut rows, mut refused) = (Vec::new(), Vec::new());
    let mut current = String::from("(antes do primeiro jogo)");
    loop {
        let Some(line) = lines.next(SILENCE) else {
            return Err(format!("a placa parou de responder em: {current}"));
        };
        println!("{line}");
        if line == "autoteste: fim" {
            break;
        }
        if let Some(row) = parse(&line, &pc) {
            rows.push(row);
        } else if line.contains(" erro=") {
            refused.push(line);
        } else if line.contains(" abrindo ") {
            current = line;
        }
    }

    rows.sort_by_key(|r| std::cmp::Reverse(r.worst));
    println!(
        "\n  média   pior  acima  faltas  imagem  jogo (tempos em ms, do mais pesado ao mais leve)"
    );
    for r in &rows {
        let image = match r.same {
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
    let wrong = rows.iter().filter(|r| r.same == Some(false)).count();
    println!(
        "\n{} jogos: {} com todo quadro dentro de {:.2} ms, {slow} com algum acima; {wrong} com imagem diferente da do PC; {} não abriram",
        rows.len() + refused.len(),
        rows.len() - slow,
        f64::from(FRAME_US) / 1000.0,
        refused.len()
    );
    for line in &refused {
        println!("{line}");
    }
    Ok(slow == 0 && wrong == 0 && refused.is_empty())
}
