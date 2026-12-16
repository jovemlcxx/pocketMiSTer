//! Quando gravar a RAM com bateria de um cartucho. Ela é conferida em pedaços, um por quadro: somar
//! os 256 KB de um cartucho com SA-1 de uma vez não cabe num quadro. Cada pedaço só vai para o
//! cartão quando mudou e ficou parado por alguns segundos, e quem já foi gravado espera mais da
//! próxima vez: os jogos usam o resto dessa RAM como memória de trabalho, e cada gravação custa um
//! ou dois quadros do jogo.

/// bytes de um pedaço
pub const PART: usize = 4096;
/// pedaços da maior RAM de cartucho, de 256 KB. Cada um é conferido uma vez a cada tantos quadros
pub const PARTS: usize = 64;

/// conferidas iguais, de cerca de um segundo, até a primeira gravação de um pedaço, e o máximo
const WAIT: u8 = 3;
const MAX_WAIT: u8 = 24;

/// As somas de verificação de cada pedaço.
pub struct Parts {
    /// a do que está no cartão
    saved: [u32; PARTS],
    /// a da última conferida
    seen: [u32; PARTS],
    /// há quantas conferidas ele está igual, e quantas ele precisa
    steady: [u8; PARTS],
    wait: [u8; PARTS],
}

impl Parts {
    /// `sum` soma o pedaço `k`; o que está na RAM é o que está no cartão.
    pub fn new(sum: impl Fn(usize) -> u32) -> Self {
        let saved = core::array::from_fn(sum);
        Parts {
            saved,
            seen: saved,
            steady: [0; PARTS],
            wait: [WAIT; PARTS],
        }
    }

    /// O pedaço `k` mudou e já parou há tempo bastante: é hora de gravar.
    pub fn settled(&mut self, k: usize, now: u32) -> bool {
        let same = core::mem::replace(&mut self.seen[k], now) == now;
        self.steady[k] = if same {
            self.steady[k].saturating_add(1)
        } else {
            0
        };
        now != self.saved[k] && self.steady[k] >= self.wait[k]
    }

    pub fn changed(&self, k: usize, now: u32) -> bool {
        self.saved[k] != now
    }

    /// O pedaço `k` foi gravado.
    pub fn wrote(&mut self, k: usize, now: u32) {
        if self.saved[k] != now {
            self.wait[k] = (self.wait[k] * 2).min(MAX_WAIT);
        }
        self.saved[k] = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// conferidas com o mesmo valor até a hora de gravar
    fn until_settled(p: &mut Parts, k: usize, now: u32) -> usize {
        (1..100).find(|_| p.settled(k, now)).unwrap_or(0)
    }

    #[test]
    fn saves_only_what_changed_and_stopped() {
        let mut p = Parts::new(|_| 7);
        assert_eq!(until_settled(&mut p, 3, 7), 0);
        // mudando a cada conferida, como a memória de trabalho
        assert!((0..50).all(|v| !p.settled(3, v)));
        assert!(p.changed(3, 49));
        // a conferida que vê a mudança não conta
        assert_eq!(until_settled(&mut p, 3, 9), 4);
        // a gravação falhou: tenta de novo na próxima
        assert!(p.settled(3, 9));
        p.wrote(3, 9);
        assert!(!p.settled(3, 9) && !p.changed(3, 9));
        // a próxima espera o dobro, até o máximo
        assert_eq!(until_settled(&mut p, 3, 10), 7);
        for v in 11..20 {
            p.wrote(3, v);
        }
        assert_eq!(until_settled(&mut p, 3, 30), 25);
    }
}
