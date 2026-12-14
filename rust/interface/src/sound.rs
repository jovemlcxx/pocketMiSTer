//! Os sons do frontend: toques curtos de onda quadrada, gerados na hora, mono a 44,1 kHz.

use crate::menu::button::{A, B, DOWN, L, LEFT, R, RIGHT, SELECT, START, UP, Y};

/// O que o botão apertado pede para soar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cue {
    Move,
    Confirm,
    Back,
}

/// o volume no começo de um toque
const PEAK: i32 = 5000;

impl Cue {
    /// O som dos botões `pressed` (os que acabaram de descer e as repetições).
    pub fn of(pressed: u16) -> Option<Cue> {
        if pressed & (A | START) != 0 {
            Some(Cue::Confirm)
        } else if pressed & B != 0 {
            Some(Cue::Back)
        } else if pressed & (UP | DOWN | LEFT | RIGHT | L | R | SELECT | Y) != 0 {
            Some(Cue::Move)
        } else {
            None
        }
    }

    /// Quantas amostras o toque dura. Pelo menos 1100, que é o que a fila do vídeo pede para
    /// começar a tocar, e no máximo as 2048 que cabem nela.
    pub const fn samples(self) -> usize {
        match self {
            Cue::Move => 1152,
            Cue::Confirm | Cue::Back => 1920,
        }
    }

    /// A amostra `i`, com o volume caindo até o fim.
    pub fn sample(self, i: usize) -> i16 {
        let second = i >= self.samples() / 2;
        // meio período, em amostras: 22 é perto de 1 kHz e 33 de 660 Hz
        let half = match self {
            Cue::Move => 22,
            Cue::Confirm => [33, 22][usize::from(second)],
            Cue::Back => [22, 33][usize::from(second)],
        };
        let amp = PEAK * self.samples().saturating_sub(i) as i32 / self.samples() as i32;
        (if (i / half).is_multiple_of(2) {
            amp
        } else {
            -amp
        }) as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_fit_the_queue_and_fade_out() {
        for cue in [Cue::Move, Cue::Confirm, Cue::Back] {
            assert!((1100..=2048).contains(&cue.samples()));
            assert_eq!(i32::from(cue.sample(0)), PEAK);
            assert!(cue.sample(cue.samples() - 1).unsigned_abs() < 10);
        }
        assert_eq!(Cue::of(A | UP), Some(Cue::Confirm));
        assert_eq!(Cue::of(B), Some(Cue::Back));
        assert_eq!(Cue::of(DOWN), Some(Cue::Move));
        assert_eq!(Cue::of(0), None);
    }
}
