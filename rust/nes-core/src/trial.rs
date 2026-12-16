//! O roteiro de teste dos jogos: os mesmos botões, nos mesmos quadros, no PC (`cargo xtask`), no
//! Mesen e no autoteste da placa, e a soma de verificação que compara as imagens dos dois últimos.

use crate::nes::pad;
use crate::ppu::{H, W};

/// quantos quadros de cada jogo os testes rodam (30 segundos)
pub const FRAMES: u32 = 1800;
/// quadros de um minuto a mais, para quem pede um teste mais longo
pub const MINUTE: u32 = 3600;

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

/// Controle 1 no quadro `f`: o roteiro e, depois dele, um jogador sorteado.
pub fn buttons(f: u32) -> u8 {
    if f >= FRAMES {
        return wander(f);
    }
    SCRIPT
        .iter()
        .filter(|(_, from, dur)| f >= *from && f < from + dur)
        .fold(0, |m, (b, _, _)| m | b)
}

/// Para um jogo de SNES: o botão do roteiro, o bit dele no registrador do console e o nome no Mesen.
pub const SNES_BUTTONS: [(u8, u16, &str); 7] = [
    (pad::A, 0x8000, "b"),
    (pad::B, 0x4000, "y"),
    (pad::START, 0x1000, "start"),
    (pad::UP, 0x0800, "up"),
    (pad::DOWN, 0x0400, "down"),
    (pad::LEFT, 0x0200, "left"),
    (pad::RIGHT, 0x0100, "right"),
];
/// o A, que muitos menus pedem, junto com o Start
pub const SNES_CONFIRM: u16 = 0x0080;

/// [`buttons`] para um jogo de SNES, no formato do registrador do console.
pub fn snes_buttons(f: u32) -> u16 {
    let held = buttons(f);
    let on = SNES_BUTTONS.iter().filter(|b| held & b.0 != 0);
    let confirm = if held & pad::START != 0 {
        SNES_CONFIRM
    } else {
        0
    };
    on.fold(confirm, |m, b| m | b.1)
}

/// Um jogador sorteado, mas sempre o mesmo: quase sempre anda para a direita, pula e atira. A cada
/// 20 segundos aperta Start duas vezes, que passa de um "aperte Start" e, no meio do jogo, pausa e
/// volta.
fn wander(f: u32) -> u8 {
    match f % 1200 {
        0..5 | 60..65 => return pad::START,
        5..70 => return 0,
        _ => {}
    }
    let dice = |n: u32| {
        let x = (n ^ n >> 16).wrapping_mul(0x045D_9F3B);
        let x = (x ^ x >> 16).wrapping_mul(0x045D_9F3B);
        x ^ x >> 16
    };
    // uma direção a cada 48 quadros, e os dois botões sorteados de novo a cada 8
    let go = match dice(f / 48) % 10 {
        0..4 => pad::RIGHT,
        4 => pad::RIGHT | pad::UP,
        5 => pad::RIGHT | pad::DOWN,
        6 => pad::LEFT,
        7 => pad::UP,
        8 => pad::DOWN,
        _ => 0,
    };
    let act = dice(!(f / 8));
    let jump = if act & 3 == 0 { pad::A } else { 0 };
    let fire = if act & 4 == 0 { pad::B } else { 0 };
    go | jump | fire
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wanders_after_the_script() {
        let held = |b: u8, f: core::ops::Range<u32>| f.filter(|&f| buttons(f) & b != 0).count();
        assert_eq!(held(pad::RIGHT, 0..FRAMES), 600);
        let long = FRAMES..FRAMES + 5 * MINUTE;
        assert!(held(pad::RIGHT, long.clone()) > 9000);
        for b in [pad::A, pad::B, pad::LEFT, pad::UP, pad::DOWN] {
            assert!(held(b, long.clone()) > 1000);
        }
        // Start duas vezes a cada 20 segundos, e sozinho
        assert_eq!(held(pad::START, long), 15 * 10);
        assert_eq!(buttons(2400), pad::START);
    }
}
