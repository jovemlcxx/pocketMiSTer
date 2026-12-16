//! `cargo xtask <comando>` (rodar dentro de `rust/`). Substitui os scripts `.sh` e as
//! ferramentas em Python e C (ADR-001).
//!
//!   nestest [rom log]       CPU instrução por instrução contra o nestest.log
//!   blargg [pasta]          placar das ROMs de teste do blargg (padrão: ../referencias/nes-test-roms)
//!   identity [quadros]      console rápido contra a referência, quadro a quadro (imagem, RAM, som, ciclos)
//!   mesen Mesen.exe [roms]  nes-core contra o Mesen2, linha a linha da imagem em cada quadro
//!   snes [--frames N] roms  snes-core contra o Mesen2, com as imagens lado a lado
//!   board                   autoteste da placa: todo jogo do cartão, com o tempo e a imagem conferidos
//!                           (--games 3,17-20 escolhe os jogos; --clock 1 roda no overclock;
//!                           --minutes 2 joga cada um por mais 2 minutos, com botões sorteados)
//!   signal [saida.png]      o sinal de vídeo nos pinos da placa, conferido e gravado como imagem
//!   clip rom saida INICIO   vídeo de 60 quadros 4:3 (precisa do ffmpeg)
//!   schematic [pasta]       os dois SVGs do manual (hardware/)
//!   pack saida.bin roms     jogos para gravar na flash da placa (picotool load -o 0x10800000)
//!   uf2 firmware.elf saida  firmware em UF2, para arrastar para a unidade da placa em BOOTSEL
//!   simulate [sd] [saida]   telas do frontend em PNG, em cada modo de vídeo
//!   background imagem saida.fnd  papel de parede do menu (pocketmister/background.fnd no cartão)

mod board;
mod checks;
mod clip;
mod mesen;
mod pack;
mod roms;
mod schematic;
mod signal;
mod simulate;
mod snes;
mod uf2;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or(&[]);
    let ok = match args.first().map(String::as_str) {
        Some("nestest") => checks::nestest(rest),
        Some("blargg") => checks::blargg(rest),
        Some("identity") => checks::identity(rest),
        Some("mesen") => mesen::mesen(rest),
        Some("snes") => snes::snes(rest),
        Some("board") => board::board(rest),
        Some("signal") => signal::signal(rest),
        Some("clip") => clip::clip(rest),
        Some("schematic") => schematic::schematic(rest),
        Some("pack") => pack::pack(rest),
        Some("simulate") => simulate::simulate(rest),
        Some("background") => simulate::convert_background(rest),
        Some("backgrounds") => simulate::backgrounds(rest),
        Some("uf2") => uf2::uf2(rest),
        _ => {
            eprintln!(
                "uso: cargo xtask <nestest|blargg|identity|mesen|snes|board|signal|clip|schematic|pack|simulate|background|backgrounds|uf2> [args]"
            );
            return ExitCode::from(2);
        }
    };
    match ok {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("erro: {e}");
            ExitCode::from(2)
        }
    }
}
