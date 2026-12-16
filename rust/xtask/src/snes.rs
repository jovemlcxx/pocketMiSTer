//! O `snes-core` contra o Mesen2 (ADR-010): o mesmo jogo, com os mesmos botões, nos dois, e a
//! imagem comparada linha a linha em cada quadro.
//!
//! O `snes-core` é por instrução e por linha, e não por ciclo: um jogo pode carregar uma fase um
//! quadro antes ou depois do Mesen. Por isso cada quadro é comparado com os vizinhos dele, e a
//! diferença de tempo aparece à parte. As duas imagens, lado a lado, ficam em
//! `target/mesen/snes/`, para olhar o que os números não dizem.

use crate::roms;
use nes_core::nes::pad;
use nes_core::trial;
use snes_core::bus::PAGES;
use snes_core::line::{H, Screen, W};
use snes_core::ppu::Objects;
use snes_core::queue::Painter;
use snes_core::{Memory, Snes, cart};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

const LUA: &str = include_str!("snes.lua");
/// de quantos em quantos quadros a imagem inteira é guardada
const SHOT: usize = 100;
/// até quantos quadros de distância um jogo pode estar do Mesen
const DRIFT: usize = 30;

/// o botão do roteiro, o bit dele no controle do SNES e o nome no Mesen
const BUTTONS: [(u8, u16, &str); 7] = [
    (pad::A, 0x8000, "b"),
    (pad::B, 0x4000, "y"),
    (pad::START, 0x1000, "start"),
    (pad::UP, 0x0800, "up"),
    (pad::DOWN, 0x0400, "down"),
    (pad::LEFT, 0x0200, "left"),
    (pad::RIGHT, 0x0100, "right"),
];
/// o A, que muitos menus pedem, junto com o Start
const CONFIRM: u16 = 0x0080;

type Image = Vec<[u16; W]>;

struct Run {
    /// o hash de cada linha, quadro a quadro
    rows: Vec<Vec<u32>>,
    shots: Vec<Image>,
}

fn hash(row: &[u16; W]) -> u32 {
    row.iter().fold(2_166_136_261u32, |h, &c| {
        (h ^ u32::from(c)).wrapping_mul(16_777_619)
    })
}

/// Um pedaço de memória que começa em múltiplo de 8 KB.
pub fn aligned(size: usize) -> (Vec<u8>, usize) {
    let v = vec![0u8; size + 0x2000];
    let skip = v.as_ptr().align_offset(0x2000);
    (v, skip)
}

/// Monta o console com `data` (um arquivo `.sfc` ou `.smc`) e entrega a `play`.
pub fn with_console<T>(data: &[u8], play: impl FnOnce(&mut Snes) -> T) -> Result<T, String> {
    let data = &data[cart::copier_header(data.len())..];
    let (mut rom, r) = aligned(data.len());
    rom[r..r + data.len()].copy_from_slice(data);
    let (mut wram, w) = aligned(0x2_0000);
    let (mut sram, s) = aligned(0x2_0000);
    let (mut vram, mut aram) = (Box::new([0; 0x8000]), Box::new([0; 0x1_0000]));
    let (mut map, mut objects) = (Box::new([0; PAGES]), Box::new(Objects::EMPTY));
    let mut screen = Box::new(Screen::BLACK);
    let wram = (&mut wram[w..w + 0x2_0000]).try_into();
    let mut snes = Snes::new(Memory {
        rom: &rom[r..r + data.len()],
        wram: wram.map_err(|_| "memória")?,
        vram: &mut vram,
        aram: &mut aram,
        sram: &mut sram[s..s + 0x2_0000],
        map: &mut map,
        objects: &mut objects,
        screen: &mut screen,
    })
    .map_err(|e| format!("não abre no snes-core ({e:?})"))?;
    Ok(play(&mut snes))
}

fn buttons(f: u32) -> u16 {
    let held = trial::buttons(f);
    BUTTONS.iter().filter(|b| held & b.0 != 0).fold(0, |m, b| {
        m | b.1 | if b.0 == pad::START { CONFIRM } else { 0 }
    })
}

fn ours(data: &[u8], frames: usize) -> Result<Run, String> {
    with_console(data, |snes| play(snes, frames))
}

/// O mesmo com uma segunda linha de execução desenhando, como o núcleo 1 da placa.
fn ours_shared(data: &[u8], frames: usize) -> Result<Run, String> {
    struct Shared(*const snes_core::ppu::Ppu<'static>);
    // SAFETY: `help_other` é feita para outro núcleo.
    unsafe impl Sync for Shared {}
    with_console(data, |snes| {
        snes.bus.ppu.queue.shared = true;
        let ppu = Shared((&raw const snes.bus.ppu).cast());
        let over = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                let (ppu, mut painter) = (&ppu, Painter::NEW);
                while !over.load(Ordering::Relaxed) {
                    // SAFETY: o console vive até o fim do `scope`, e só a outra linha o usa.
                    unsafe { snes_core::ppu::Ppu::help_other(ppu.0, &mut painter) };
                }
            });
            let run = play(snes, frames);
            over.store(true, Ordering::Relaxed);
            run
        })
    })
}

fn play(snes: &mut Snes, frames: usize) -> Run {
    let mut run = Run {
        rows: Vec::new(),
        shots: Vec::new(),
    };
    for f in 0..frames {
        snes.bus.pads[0] = buttons(f as u32);
        snes.run_frame();
        snes.bus.ppu.settle();
        snes.bus.spc.dsp.n = 0;
        let px = &snes.bus.ppu.screen.px;
        run.rows.push(px.iter().map(hash).collect());
        if f % SHOT == 0 {
            run.shots.push(px.to_vec());
        }
    }
    run
}

/// Sem o `DisableFrameSkipping` o Mesen só desenha um quadro a cada três ou quatro, quando roda o
/// mais rápido que pode, e repete a imagem nos outros.
fn settings() -> &'static str {
    r#"{"Snes":{"Region":"Ntsc","DisableFrameSkipping":true,"RamPowerOnState":"AllZeros","Overscan":{"Left":0,"Right":0,"Top":0,"Bottom":0},"BlendHighResolutionModes":false,"Port1":{"Type":"SnesController"},"Port2":{"Type":"SnesController"}},"Debug":{"ScriptWindow":{"AllowIoOsAccess":true,"AllowNetworkAccess":false,"ScriptTimeout":10}}}"#
}

/// O resultado do Mesen. A imagem dele tem 239 linhas, com a de 224 no meio: as de cima, que não
/// são do jogo, saem.
fn parse(text: &str, shots: &[u8], frames: usize) -> Option<Run> {
    let rows: Vec<Vec<u32>> = text
        .lines()
        .map(|l| {
            l.split(' ')
                .filter_map(|h| u32::from_str_radix(h, 16).ok())
                .collect()
        })
        .collect();
    let shots = shots
        .as_chunks::<{ 2 * W }>()
        .0
        .iter()
        .map(|r| core::array::from_fn(|x| u16::from_le_bytes([r[2 * x], r[2 * x + 1]])))
        .collect::<Image>();
    let full = rows.len() == frames && shots.len() == frames.div_ceil(SHOT) * H;
    (full && rows.iter().all(|r| r.len() == H)).then(|| Run {
        rows,
        shots: shots.chunks(H).map(<[_]>::to_vec).collect(),
    })
}

fn reference(dir: &Path, rom: &Path, data: &[u8], frames: usize, k: usize) -> Result<Run, String> {
    let mut holds: Vec<(&str, usize, usize)> = Vec::new();
    for f in 0..frames {
        let held = buttons(f as u32);
        let names = BUTTONS.iter().map(|b| (b.1, b.2)).chain([(CONFIRM, "a")]);
        for (_, name) in names.filter(|b| held & b.0 != 0) {
            match holds.iter_mut().rev().find(|h| h.0 == name) {
                Some(h) if h.2 == f => h.2 += 1,
                _ => holds.push((name, f, f + 1)),
            }
        }
    }
    let press: Vec<String> = holds
        .iter()
        .map(|(b, from, to)| format!("{{\"{b}\",{from},{to}}}"))
        .collect();
    let press = press.join(",");
    let run = roms::fnv(format!("{frames}{press}{}{LUA}", settings()).as_bytes());
    let kept = dir
        .join("cache")
        .join(format!("{:08x}-{}-{run:08x}", roms::fnv(data), data.len()));
    let load = |base: &Path| {
        let text = std::fs::read_to_string(base.with_extension("txt")).ok()?;
        parse(
            &text,
            &std::fs::read(base.with_extension("bin")).ok()?,
            frames,
        )
    };
    if let Some(v) = load(&kept) {
        return Ok(v);
    }
    let base = dir.join(format!("snes{k}"));
    let lua = base.with_extension("lua");
    let head = format!(
        "OUT = [[{}]]\nSHOTS = [[{}]]\nFRAMES = {frames}\nSHOT = {SHOT}\nPRESS = {{{press}}}\n",
        base.with_extension("txt").display(),
        base.with_extension("bin").display()
    );
    std::fs::write(&lua, head + LUA).map_err(|e| e.to_string())?;
    for x in ["txt", "bin"] {
        let _ = std::fs::remove_file(base.with_extension(x));
    }
    Command::new(dir.join("Mesen.exe"))
        .args(["--testRunner", "--timeout=900"])
        .arg(&lua)
        .arg(rom)
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("Mesen: {e}"))?;
    let v = load(&base).ok_or("resultado do Mesen incompleto")?;
    let _ = std::fs::create_dir_all(dir.join("cache"));
    for x in ["txt", "bin"] {
        let _ = std::fs::rename(base.with_extension(x), kept.with_extension(x));
    }
    Ok(v)
}

/// linhas do Mesen antes da primeira do jogo, com 224 linhas (com 239, nenhuma)
const TOP: usize = 7;

fn different(a: &[u32], b: &[u32]) -> usize {
    let at = |top: usize| (0..224).filter(|&y| a[y] != b[y + top]).count();
    at(TOP).min(at(0))
}

fn compare(a: &Run, b: &Run) -> String {
    let n = a.rows.len();
    let (mut equal, mut near, mut far) = (0, 0, Vec::new());
    // o atraso em relação ao Mesen só muda quando outro serve melhor
    let mut drift = 0isize;
    let mut drifts = vec![(0, 0)];
    for (f, row) in a.rows[..n].iter().enumerate() {
        let at = |d: isize| {
            let k = f.checked_add_signed(d).filter(|&k| k < n)?;
            Some(different(row, &b.rows[k]))
        };
        let mut best = at(drift).unwrap_or(224);
        if best > 8 {
            for d in (1..=DRIFT as isize).flat_map(|d| [d, -d]) {
                if let Some(v) = at(d).filter(|&v| v + 8 < best) {
                    (best, drift) = (v, d);
                }
            }
            if drifts.last().is_none_or(|l| l.1 != drift) {
                drifts.push((f, drift));
            }
        }
        match best {
            0 => equal += 1,
            1..=8 => near += 1,
            _ => far.push(f),
        }
    }
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for &f in &far {
        match spans.last_mut() {
            Some(s) if f - s.1 <= 4 => s.1 = f,
            _ => spans.push((f, f)),
        }
    }
    format!(
        "{equal} iguais, {near} quase, {} diferentes de {n}; atraso {:?}; diferentes em {:?}",
        far.len(),
        &drifts[drifts.len().saturating_sub(5)..],
        &spans[..spans.len().min(12)]
    )
}

/// As imagens guardadas, as nossas em cima das do Mesen.
fn sheet(a: &Run, b: &Run, path: &Path) -> Result<(), String> {
    let columns = 6;
    let n = a.shots.len();
    let mut img = image::RgbImage::new((columns * W) as u32, (n.div_ceil(columns) * 2 * H) as u32);
    for k in 0..n {
        for (low, shot, top) in [(0, &a.shots[k], 0), (H, &b.shots[k], TOP)] {
            for (y, row) in shot.iter().skip(top).enumerate() {
                for (x, &c) in row.iter().enumerate() {
                    let v = |at: u16| ((c >> at & 31) << 3 | (c >> at & 31) >> 2) as u8;
                    let (x, y) = (k % columns * W + x, k / columns * 2 * H + low + y);
                    img.put_pixel(x as u32, y as u32, image::Rgb([v(0), v(5), v(10)]));
                }
            }
        }
    }
    img.save(path).map_err(|e| e.to_string())
}

/// `cargo xtask snes [--frames N] rom...`, depois de um `cargo xtask mesen`, que deixa a cópia do
/// Mesen pronta
pub fn snes(args: &[String]) -> Result<bool, String> {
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
            paths.push(std::path::absolute(a).map_err(|e| format!("{a}: {e}"))?);
        }
    }
    if paths.is_empty() {
        return Err("uso: cargo xtask snes [--frames N] rom...".into());
    }
    let dir =
        std::path::absolute(roms::repo().join("rust/target/mesen")).map_err(|e| e.to_string())?;
    if !dir.join("Mesen.exe").exists() {
        return Err("falta a cópia do Mesen: rode antes `cargo xtask mesen <Mesen.exe>`".into());
    }
    std::fs::create_dir_all(dir.join("snes")).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("settings.json"), settings()).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(dir.join("Saves"));
    let mut all = true;
    for group in paths.chunks(6) {
        let results: Vec<Result<String, String>> = std::thread::scope(|s| {
            let h: Vec<_> = group
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let dir = &dir;
                    s.spawn(move || {
                        let data = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
                        let a = ours(&data, frames)?;
                        if ours_shared(&data, frames)?.rows != a.rows {
                            return Err("a imagem muda com dois núcleos desenhando".into());
                        }
                        let b = reference(dir, p, &data, frames, k)?;
                        let name = p.file_stem().unwrap_or_default().to_string_lossy();
                        sheet(&a, &b, &dir.join("snes").join(format!("{name}.png")))?;
                        Ok(compare(&a, &b))
                    })
                })
                .collect();
            h.into_iter()
                .map(|h| h.join().unwrap_or(Err("pânico".into())))
                .collect()
        });
        for (p, r) in group.iter().zip(results) {
            let name = p.file_stem().unwrap_or_default().to_string_lossy();
            match r {
                Ok(text) => println!("{name}: {text}"),
                Err(e) => {
                    all = false;
                    println!("FALHA {name}: {e}");
                }
            }
        }
    }
    Ok(all)
}
