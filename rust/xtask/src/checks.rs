//! nestest, blargg e identidade, rodando o núcleo direto (sem binário externo).

use crate::roms;
use nes_core::{Nes, trial};
use std::path::{Path, PathBuf};

fn read_file(p: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))
}

fn field(line: &str, key: &str) -> Option<u32> {
    let s = &line[line.find(key)? + key.len()..];
    let end = s
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(s.len());
    if key == "CYC:" {
        s[..end].parse().ok()
    } else {
        u32::from_str_radix(&s[..end], 16).ok()
    }
}

/// nestest.nes em modo automático ($C000), instrução por instrução contra o nestest.log
/// (PC, A, X, Y, P, SP e ciclos), com o sistema inteiro.
pub fn nestest(args: &[String]) -> Result<bool, String> {
    let dir = roms::repo().join("rust/nes-core/tests/roms");
    let rom_path = args.first().map_or(dir.join("nestest.nes"), PathBuf::from);
    let log_path = args.get(1).map_or(dir.join("nestest.log"), PathBuf::from);
    let rom = read_file(&rom_path)?;
    let log = String::from_utf8(read_file(&log_path)?).map_err(|e| e.to_string())?;
    let mut nes =
        Box::new(Nes::<false>::new(&rom).map_err(|e| format!("ROM inválida ({})", e.code()))?);
    nes.cpu.pc = 0xC000;
    let mut n = 0;
    for line in log.lines() {
        let want = (|| {
            Some((
                u32::from_str_radix(line.get(..4)?, 16).ok()?,
                field(line, "A:")?,
                field(line, "X:")?,
                field(line, "Y:")?,
                field(line, "P:")?,
                field(line, "SP:")?,
                field(line, "CYC:")?,
            ))
        })()
        .ok_or(format!("linha {} do log não reconhecida", n + 1))?;
        let c = &nes.cpu;
        let got = (
            u32::from(c.pc),
            u32::from(c.a),
            u32::from(c.x),
            u32::from(c.y),
            u32::from(c.get_p(false)),
            u32::from(c.s),
            c.cycles,
        );
        if got != want {
            println!("DIFERENÇA na instrução {}\n  esperado: {line}", n + 1);
            println!(
                "  obtido:   PC:{:04X} A:{:02X} X:{:02X} Y:{:02X} P:{:02X} SP:{:02X} CYC:{}",
                got.0, got.1, got.2, got.3, got.4, got.5, got.6
            );
            return Ok(false);
        }
        nes.step();
        n += 1;
    }
    println!(
        "OK: {n} instruções idênticas ao nestest.log (resultado em $02/$03: {:02X} {:02X})",
        nes.bus.ram[2], nes.bus.ram[3]
    );
    Ok(nes.bus.ram[2] == 0 && nes.bus.ram[3] == 0)
}

/// O que o teste diz na tela, para os que não assinam $6000 (None = ainda não disse). Os de 2005
/// mostram só um código, `$01` para "passou"; dois do DMC mostram só um CRC, e a fonte deles lista
/// os que aparecem em consoles. Os dois do CPU listam 11 grupos, e uma linha a mais para cada
/// instrução errada.
fn screen_verdict(text: &str) -> Option<bool> {
    const SEEN_ON_CONSOLES: [&str; 6] = [
        "159A7A8F", "5E3DF9C4", // dma_2007_read
        "85CFD627", "F018C287", "440EF923", "E52F41A5", // double_2007_read
    ];
    let text = text.to_ascii_uppercase();
    let code = text.trim();
    if text.contains("ALL TESTS COMPLETE") {
        let lines = text.lines().filter(|l| !l.trim().is_empty()).count();
        return Some(lines == 11 + 4); // os grupos, o título, dois traços e o fim
    }
    if text.contains("PASSED") || code == "$01" || SEEN_ON_CONSOLES.iter().any(|c| text.contains(c))
    {
        Some(true)
    } else if text.contains("FAILED")
        || text.contains("ERROR")
        || code.len() == 3 && code.starts_with('$')
    {
        Some(false)
    } else {
        None
    }
}

/// A primeira tabela de nomes como texto: nestes testes o tile é o código ASCII.
fn screen_text(nes: &Nes<false>) -> String {
    let start = usize::from(nes.bus.ppu.nt[0]);
    let tiles = &nes.bus.ppu.vram[start..start + 30 * 32];
    let ascii = |&t: &u8| if t.is_ascii_graphic() { t as char } else { ' ' };
    let lines = tiles
        .chunks(32)
        .map(|l| l.iter().map(ascii).collect::<String>());
    lines.collect::<Vec<_>>().join("\n")
}

/// Roda uma ROM de teste até ela dar o veredito, em $6000 ou na tela, no máximo `frames` quadros.
fn blargg_one(rom: &[u8], frames: u32) -> Result<bool, String> {
    let mut nes =
        Box::new(Nes::<false>::new(rom).map_err(|e| format!("não carregou ({})", e.code()))?);
    let mut reset_in: Option<u32> = None;
    let mut waiting = false;
    for f in 0..frames {
        nes.run_frame();
        if nes.cpu.jammed {
            return Ok(false);
        }
        let m = &nes.bus.prg_ram;
        let signed = m[1] == 0xDE && m[2] == 0xB0 && m[3] == 0x61;
        if signed && m[0] < 0x80 {
            return Ok(m[0] == 0);
        }
        if !signed
            && f % 60 == 59
            && let Some(passed) = screen_verdict(&screen_text(&nes))
        {
            return Ok(passed);
        }
        // $81: o teste pede o botão reset depois de pelo menos 100 ms (6 quadros)
        if signed && m[0] == 0x81 && !waiting {
            reset_in = Some(6);
            waiting = true;
        } else if m[0] != 0x81 {
            waiting = false;
        }
        if let Some(n) = reset_in {
            if n == 0 {
                reset_in = None;
                nes.reset();
            } else {
                reset_in = Some(n - 1);
            }
        }
    }
    Ok(false)
}

/// Placar das ROMs de teste, todas em paralelo.
pub fn blargg(args: &[String]) -> Result<bool, String> {
    let dir = args.first().map_or(
        roms::repo().join("referencias/nes-test-roms"),
        PathBuf::from,
    );
    let list = roms::blargg(&dir);
    if list.is_empty() {
        return Err(format!(
            "nenhuma ROM em {} (clone https://github.com/christopherpow/nes-test-roms)",
            dir.display()
        ));
    }
    let res: Vec<Result<bool, String>> = std::thread::scope(|s| {
        let h: Vec<_> = list
            .iter()
            .map(|p| s.spawn(move || blargg_one(&read_file(p)?, 3000)))
            .collect();
        h.into_iter()
            .map(|h| h.join().unwrap_or(Err("pânico".into())))
            .collect()
    });
    let (mut pass, mut fail) = (0, 0);
    for (p, r) in list.iter().zip(res) {
        let name = p.strip_prefix(&dir).unwrap_or(p).display();
        if matches!(r, Ok(true)) {
            pass += 1;
            println!("ok    {name}");
        } else {
            fail += 1;
            println!("FALHA {name}");
        }
    }
    println!("passaram {pass}, falharam {fail}");
    Ok(fail == 0)
}

/// Hashes (imagem, RAM e som) e ciclos de cada quadro, com o roteiro de botões.
fn hashes<const R: bool>(rom: &[u8], frames: u32) -> Result<Vec<[u32; 4]>, String> {
    let mut nes = Box::new(Nes::<R>::new(rom).map_err(|e| format!("não carregou ({})", e.code()))?);
    let mut v = Vec::with_capacity(frames as usize);
    let mut sound = [0i16; 2048];
    for f in 0..frames {
        nes.bus.pad = [trial::buttons(f), 0];
        nes.run_frame();
        let n = nes.take_samples(&mut sound);
        let bytes: Vec<u8> = sound[..n].iter().flat_map(|s| s.to_le_bytes()).collect();
        v.push([
            roms::fnv(nes.bus.ppu.fb.as_flattened()),
            roms::fnv(&nes.bus.ram),
            roms::fnv(&bytes),
            nes.cpu.cycles,
        ]);
        if nes.cpu.jammed {
            break;
        }
    }
    Ok(v)
}

/// Teste de identidade: o console rápido tem que produzir, quadro a quadro, a mesma imagem, a mesma
/// RAM, o mesmo som e os mesmos ciclos que a referência ponto a ponto, sem atalhos. Os dois saem
/// do código atual a cada execução, então não há referência gravada para ficar velha.
/// `cargo xtask identity [quadros]`, 1500 se não disser.
pub fn identity(args: &[String]) -> Result<bool, String> {
    let frames: u32 = match args.first() {
        Some(n) => n
            .parse()
            .map_err(|_| "uso: cargo xtask identity [quadros]")?,
        None => 1500,
    };
    let r = roms::repo();
    let mut list = roms::games();
    list.push(r.join("referencias/nes-test-roms/mmc3_test_2/rom_singles/4-scanline_timing.nes"));
    list.push(r.join("referencias/nes-test-roms/ppu_vbl_nmi/rom_singles/10-even_odd_timing.nes"));
    list.retain(|p| p.exists());
    if list.is_empty() {
        return Err("nenhuma ROM em roms/ nem em referencias/".into());
    }
    let res: Vec<Result<Option<usize>, String>> = std::thread::scope(|s| {
        let h: Vec<_> = list
            .iter()
            .map(|p| {
                s.spawn(move || {
                    let rom = read_file(p)?;
                    let (a, b) = (
                        hashes::<false>(&rom, frames)?,
                        hashes::<true>(&rom, frames)?,
                    );
                    Ok(if a == b && !a.is_empty() {
                        None
                    } else {
                        Some(a.iter().zip(&b).take_while(|(x, y)| x == y).count())
                    })
                })
            })
            .collect();
        h.into_iter()
            .map(|h| h.join().unwrap_or(Err("pânico".into())))
            .collect()
    });
    let (mut ok, mut bad, mut skipped) = (0, 0, 0);
    for (p, r) in list.iter().zip(res) {
        let name = p.file_stem().unwrap_or_default().to_string_lossy();
        match r {
            Ok(None) => ok += 1,
            Ok(Some(f)) => {
                bad += 1;
                println!("DIFERE {name}: a partir do quadro {f}");
            }
            // um jogo que o núcleo não abre (mapper sem suporte) não tem o que comparar
            Err(e) if e.starts_with("não carregou") => {
                skipped += 1;
                println!("pulado {name}: {e}");
            }
            Err(e) => {
                bad += 1;
                println!("FALHA  {name}: {e}");
            }
        }
    }
    println!("idênticos {ok}, diferentes {bad}, pulados {skipped}");
    Ok(bad == 0)
}

#[cfg(test)]
mod tests {
    use super::screen_verdict;

    #[test]
    fn a_screen_says_passed_failed_or_nothing_yet() {
        let groups = "01-IMPLIED\n".repeat(11);
        let cpu =
            |extra: &str| format!("Running tests...\n---\n{groups}{extra}---\nAll tests complete");
        for passed in [
            "  PASSED ",
            "read\nPassed",
            " $01 ",
            "x F018C287 x",
            &cpu(""),
        ] {
            assert_eq!(screen_verdict(passed), Some(true), "{passed}");
        }
        for failed in ["FAILED: #3", "$02", &cpu("03 SLO (Z,X)\n")] {
            assert_eq!(screen_verdict(failed), Some(false), "{failed}");
        }
        for running in ["", "Running tests...", "D84F6815"] {
            assert_eq!(screen_verdict(running), None, "{running}");
        }
    }
}
