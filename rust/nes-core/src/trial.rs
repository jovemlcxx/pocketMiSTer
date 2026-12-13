//! O roteiro de teste dos jogos: os mesmos botões, nos mesmos quadros, no PC (`cargo xtask`), no
//! Mesen e no autoteste da placa, e a soma de verificação que compara as imagens dos dois últimos.

use crate::nes::pad;
use crate::ppu::{H, W};

/// quantos quadros de cada jogo os testes rodam (30 segundos)
pub const FRAMES: u32 = 1800;

/// Botão, quadro em que é apertado e por quantos: Start várias vezes para passar das telas de
/// título, depois andar, pular e atirar.
pub const SCRIPT: &[(u8, u32, u32)] = &[
    (pad::START, 240, 5),
    (pad::START, 420, 5),
    (pad::START, 600, 5),
    (pad::START, 800, 5),
    (pad::START, 1000, 5),
    (pad::RIGHT, 900, 600),
    (pad::A, 1100, 10),
    (pad::B, 1200, 30),
];

/// Controle 1 no quadro `f` segundo o roteiro.
pub fn buttons(f: u32) -> u8 {
    SCRIPT
        .iter()
        .filter(|(_, from, dur)| f >= *from && f < from + dur)
        .fold(0, |m, (b, _, _)| m | b)
}

/// Soma de verificação (FNV, de 4 em 4 bytes) de `bytes`, a partir de `h`: passar a soma de um
/// quadro para o seguinte cobre o jogo inteiro num número só. Começa em [`DIGEST`].
pub fn digest(h: u32, bytes: &[u8]) -> u32 {
    let mix = |h: u32, w: u32| (h ^ w).wrapping_mul(16_777_619);
    let (words, rest) = bytes.as_chunks::<4>();
    let h = words.iter().fold(h, |h, w| mix(h, u32::from_le_bytes(*w)));
    rest.iter().fold(h, |h, &b| mix(h, u32::from(b)))
}

/// valor inicial de [`digest`]
pub const DIGEST: u32 = 2_166_136_261;

/// [`digest`] de um quadro.
pub fn digest_frame(h: u32, fb: &[[u8; W]; H]) -> u32 {
    digest(h, fb.as_flattened())
}
