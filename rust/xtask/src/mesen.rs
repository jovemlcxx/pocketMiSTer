//! Comparação com o Mesen2, a referência do projeto (ADR-010): o mesmo jogo, com os mesmos botões,
//! roda no Mesen (sem janela, no modo `--testRunner`) e no nes-core, e a imagem é comparada linha
//! a linha em cada quadro, desde o primeiro.
//!
//! O Mesen roda de uma cópia em `rust/target/mesen/`, com configuração própria: nada é lido nem
//! gravado nas pastas do Mesen de quem usa. A paleta dessa cópia é a identidade (cor n = n), para
//! a imagem sair em índices de cor, como a do nes-core.
//!
//! A RAM é comparada sem a pilha, que guarda o endereço em que a NMI interrompeu o jogo.
//!
//! Quadros com até [`NEAR`] linhas diferentes contam como "quase iguais", e o quadro que bate com
//! o vizinho do Mesen conta à parte. Os dois são diferenças de verdade, só que pequenas: quase
//! sempre um detalhe de tempo que falta na PPU deste projeto. Foi assim com o "chão uma linha fora" do
//! Super Mario Bros. 3, que parecia alinhamento de CPU e PPU ao ligar e era o atraso do $2006.

use crate::roms;
use nes_core::nes::pad;
use nes_core::{Nes, trial};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const LUA: &str = include_str!("mesen.lua");
/// até quantas linhas diferentes um quadro conta como "quase igual"
const NEAR: usize = 8;
/// quadros do começo que podem ficar de fora, se o jogo sai da partida em tempos diferentes
const BOOT: usize = 30;

/// hash da RAM (sem a pilha) e de cada linha da imagem de um quadro
type Frame = Vec<u32>;

/// A configuração da cópia: console NTSC (o `nes-core` só faz esse; no automático ele tira a
/// região do nome do arquivo), controle nas duas portas como no `nes-core` (uma porta vazia
/// responde outra coisa depois do oitavo bit), tela inteira, RAM zerada, a paleta identidade (512
/// entradas, com as ênfases) e o script podendo gravar arquivo.
///
/// Duas diferenças ficam, as duas de desligar a tela no meio do desenho: o 2C02 copia 8 bytes da
/// memória de sprites por cima de outros 8, ou para a contagem dos sprites da linha no meio e deixa
/// o endereço de $2003 ali. O Mesen imita as duas, e o `nes-core` não: um pedaço de sprite sai
/// diferente por um quadro.
fn settings() -> String {
    let palette: Vec<String> = (0..512u32).map(|n| (0xFF00_0000 | n).to_string()).collect();
    let zero = r#"{"Left":0,"Right":0,"Top":0,"Bottom":0}"#;
    format!(
        r#"{{"Nes":{{"Region":"Ntsc","UserPalette":[{}],"NtscOverscan":{zero},"PalOverscan":{zero},"RamPowerOnState":"AllZeros","Port1":{{"Type":"NesController"}},"Port2":{{"Type":"NesController"}}}},"Debug":{{"ScriptWindow":{{"AllowIoOsAccess":true,"AllowNetworkAccess":false,"ScriptTimeout":10}}}}}}"#,
        palette.join(",")
    )
}

fn button(mask: u8) -> &'static str {
    match mask {
        pad::A => "a",
        pad::B => "b",
        pad::SELECT => "select",
        pad::START => "start",
        pad::UP => "up",
        pad::DOWN => "down",
        pad::LEFT => "left",
        _ => "right",
    }
}

/// Os quadros de um resultado do Mesen, se ele está completo.
fn parse(text: &str, frames: u32) -> Option<Vec<Frame>> {
    let v: Vec<Frame> = text
        .lines()
        .map(|l| {
            l.split(' ')
                .filter_map(|h| u32::from_str_radix(h, 16).ok())
                .collect()
        })
        .collect();
    (v.len() == frames as usize && v.iter().all(|f| f.len() == 1 + nes_core::ppu::H)).then_some(v)
}

/// O jogo `rom` (de conteúdo `data`) no Mesen. O resultado só depende do jogo, dos botões, da
/// configuração e do script, e fica guardado em `cache/`: rodar de novo depois de mexer no
/// nes-core não espera o Mesen outra vez.
fn reference(
    exe: &Path,
    rom: &Path,
    data: &[u8],
    frames: u32,
    k: usize,
) -> Result<Vec<Frame>, String> {
    let dir = exe.parent().unwrap_or(Path::new("."));
    let (lua, out) = (dir.join(format!("{k}.lua")), dir.join(format!("{k}.txt")));
    let mut holds: Vec<(u8, u32, u32)> = trial::SCRIPT
        .iter()
        .map(|&(b, from, dur)| (b, from, from + dur))
        .collect();
    // depois do roteiro os botões são sorteados: cada trecho em que um deles fica apertado
    for f in trial::FRAMES..frames {
        for b in (0..8)
            .map(|k| 1 << k)
            .filter(|b| trial::buttons(f) & b != 0)
        {
            match holds.iter_mut().rev().find(|h| h.0 == b) {
                Some(h) if h.2 == f => h.2 += 1,
                _ => holds.push((b, f, f + 1)),
            }
        }
    }
    let press: Vec<String> = holds
        .iter()
        .map(|&(b, from, to)| format!("{{\"{}\",{from},{to}}}", button(b)))
        .collect();
    let press = press.join(",");
    let run = roms::fnv(format!("{frames}{press}{}{LUA}", settings()).as_bytes());
    let kept = dir.join("cache").join(format!(
        "{:08x}-{}-{run:08x}.txt",
        roms::fnv(data),
        data.len()
    ));
    if let Some(v) = std::fs::read_to_string(&kept)
        .ok()
        .and_then(|t| parse(&t, frames))
    {
        return Ok(v);
    }
    let head = format!(
        "OUT = [[{}]]\nFRAMES = {frames}\nPRESS = {{{press}}}\n",
        out.display()
    );
    std::fs::write(&lua, head + LUA).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&out);
    Command::new(exe)
        .arg("--testRunner")
        // em segundos; sem isto ele desiste em 100, pouco para uma partida longa
        .arg("--timeout=900")
        .arg(&lua)
        .arg(rom)
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    let text = std::fs::read_to_string(&out).map_err(|_| "o Mesen não deixou resultado")?;
    let v = parse(&text, frames).ok_or_else(|| {
        format!(
            "resultado do Mesen incompleto ({})",
            text.lines().last().unwrap_or("vazio")
        )
    })?;
    // sem a cópia guardada só se perde tempo na próxima vez
    let _ = std::fs::create_dir_all(dir.join("cache")).and_then(|()| std::fs::copy(&out, &kept));
    Ok(v)
}

fn ours(rom: &[u8], frames: u32) -> Result<Vec<Frame>, String> {
    let mut nes =
        Box::new(Nes::<false>::new(rom).map_err(|e| format!("não abre no nes-core ({e:?})"))?);
    let mut late = false;
    Ok((0..frames)
        .map(|f| {
            nes.bus.pad = [trial::buttons(f), 0];
            if late {
                nes.bus.pad_shift = nes.bus.pad;
            }
            nes.bus.ppu.frame_done = false;
            let mut fell = None;
            while !nes.bus.ppu.frame_done {
                let high = nes.bus.pad_strobe;
                nes.step();
                if high && !nes.bus.pad_strobe {
                    fell = Some(nes.cpu.cycles);
                }
            }
            // O Mesen troca os botões na linha 241, ponto 0, e a escrita que baixa o sinal do
            // controle só chega a ele um ou dois ciclos depois. Se ela chegou depois da troca, o
            // jogo lê os botões novos; aqui eles só trocam no fim da instrução.
            let b = &nes.bus;
            let swap = (b.ppu.dot as u32 * 4 + b.master.wrapping_sub(b.ppu_master)) / 12;
            late = fell.is_some_and(|c| nes.cpu.cycles - c <= swap + 2 - (c & 1));
            let ram = [&nes.bus.ram[..0x100], &nes.bus.ram[0x200..]].concat();
            let mut v = vec![roms::fnv(&ram)];
            v.extend(nes.bus.ppu.fb.iter().map(|row| roms::fnv(row)));
            v
        })
        .collect())
}

/// Quadros seguidos com diferença (um quadro sim, um não, é o mesmo trecho).
struct Span {
    first: usize,
    last: usize,
    frames: usize,
    /// quantas linhas diferem no pior quadro, e a faixa da tela em que todas caem
    rows: usize,
    top: usize,
    bottom: usize,
}

#[derive(Default)]
struct Spans(Vec<Span>);

impl Spans {
    /// O quadro `f` difere nas linhas `rows`.
    fn add(&mut self, f: usize, rows: &[usize]) {
        let (top, bottom) = (rows[0], rows[rows.len() - 1]);
        match self.0.last_mut() {
            Some(s) if f - s.last <= 2 => {
                s.last = f;
                s.frames += 1;
                s.rows = s.rows.max(rows.len());
                s.top = s.top.min(top);
                s.bottom = s.bottom.max(bottom);
            }
            _ => self.0.push(Span {
                first: f,
                last: f,
                frames: 1,
                rows: rows.len(),
                top,
                bottom,
            }),
        }
    }
    fn count(&self) -> usize {
        self.0.iter().map(|s| s.frames).sum()
    }
    /// Os primeiros trechos, para saber que quadros e que parte da tela olhar.
    fn list(&self) -> String {
        let text: Vec<String> = self
            .0
            .iter()
            .take(8)
            .map(|s| {
                format!(
                    "{}-{} ({} quadros, até {} linhas entre {} e {})",
                    s.first, s.last, s.frames, s.rows, s.top, s.bottom
                )
            })
            .collect();
        text.join(", ")
    }
}

/// As linhas da tela em que os dois quadros diferem.
fn diff(x: &Frame, y: &Frame) -> Vec<usize> {
    (0..nes_core::ppu::H)
        .filter(|&r| x[1 + r] != y[1 + r])
        .collect()
}

/// Uma linha de resultado; `true` quando nenhum quadro passou de [`NEAR`] linhas diferentes.
fn compare(a: &[Frame], b: &[Frame]) -> (bool, String) {
    let rows = |x: &Frame, y: &Frame| diff(x, y).len();
    // a partida: os quadros até o primeiro igual, e no máximo [`BOOT`] (um jogo que só fica
    // igual depois disso tem diferença para mostrar)
    let start = a
        .iter()
        .zip(b)
        .position(|(x, y)| rows(x, y) == 0)
        .unwrap_or(a.len())
        .min(BOOT.min(a.len()));
    let (mut equal, mut ram, mut shifted) = (0, 0, 0);
    let (mut near, mut far) = (Spans::default(), Spans::default());
    for (f, (x, y)) in a.iter().zip(b).enumerate().skip(start) {
        ram += usize::from(x[0] == y[0]);
        // o jogo um quadro adiantado ou atrasado: a imagem é a do quadro vizinho do Mesen
        let neighbor = |k: usize| b.get(k).is_some_and(|y| rows(x, y) <= NEAR);
        let d = diff(x, y);
        match d.len() {
            0 => equal += 1,
            n if n <= NEAR => near.add(f, &d),
            _ if neighbor(f + 1) || neighbor(f.wrapping_sub(1)) => shifted += 1,
            _ => far.add(f, &d),
        }
    }
    let n = a.len() - start;
    let mut text = format!("{equal} quadros iguais de {n}, RAM igual em {ram}");
    if shifted > 0 {
        text += &format!("; {shifted} com um quadro de diferença");
    }
    for (what, spans) in [("diferentes", &far), ("quase iguais", &near)] {
        if spans.count() > 0 {
            text += &format!("; {} {what}: {}", spans.count(), spans.list());
        }
    }
    (n > 0 && far.count() == 0, text)
}

/// `cargo xtask mesen <Mesen.exe> [--frames N] [rom...]` (sem nenhuma, todos os jogos de `roms/`)
pub fn mesen(args: &[String]) -> Result<bool, String> {
    let mut frames = 1800;
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--frames" {
            frames = it
                .next()
                .and_then(|n| n.parse().ok())
                .ok_or("--frames pede um número")?;
        } else {
            paths.push(a.into());
        }
    }
    if paths.len() == 1 {
        paths.extend(roms::games());
    }
    if paths.len() < 2 {
        return Err(
            "uso: cargo xtask mesen <Mesen.exe> [--frames N] [rom...] (sem rom, os de roms/)"
                .into(),
        );
    }
    // caminhos completos: o Mesen roda de dentro da pasta da cópia
    let full = |p: &Path| std::path::absolute(p).map_err(|e| format!("{}: {e}", p.display()));
    let paths: Vec<PathBuf> = paths.iter().map(|p| full(p)).collect::<Result<_, _>>()?;
    let (src, paths) = (&paths[0], &paths[1..]);
    let dir = full(&roms::repo().join("rust/target/mesen"))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe = dir.join(
        src.file_name()
            .ok_or("caminho do Mesen sem nome de arquivo")?,
    );
    if !exe.exists() {
        std::fs::copy(src, &exe).map_err(|e| format!("{}: {e}", src.display()))?;
    }
    std::fs::write(dir.join("settings.json"), settings()).map_err(|e| e.to_string())?;
    // os jogos salvos por uma rodada anterior mudariam esta
    let _ = std::fs::remove_dir_all(dir.join("Saves"));

    let mut all = true;
    for (n, group) in paths.chunks(6).enumerate() {
        let res: Vec<Result<(bool, String), String>> = std::thread::scope(|s| {
            let h: Vec<_> = group
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let exe = &exe;
                    s.spawn(move || {
                        let rom = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
                        let a = ours(&rom, frames)?;
                        Ok(compare(&a, &reference(exe, p, &rom, frames, n * 6 + k)?))
                    })
                })
                .collect();
            h.into_iter()
                .map(|h| h.join().unwrap_or(Err("pânico".into())))
                .collect()
        });
        for (p, r) in group.iter().zip(res) {
            let name = p.file_stem().unwrap_or_default().to_string_lossy();
            match r {
                Ok((true, text)) => println!("ok     {name}: {text}"),
                Ok((false, text)) => {
                    all = false;
                    println!("DIFERE {name}: {text}");
                }
                Err(e) => {
                    all = false;
                    println!("FALHA  {name}: {e}");
                }
            }
        }
    }
    Ok(all)
}
