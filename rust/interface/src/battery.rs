//! Quando gravar a RAM com bateria de um cartucho. Ela é conferida em pedaços, um por quadro: somar
//! os 256 KB de um cartucho com SA-1 de uma vez não cabe num quadro. Cada pedaço só vai para o
//! cartão quando mudou e parou: os jogos usam o resto dessa RAM como memória de trabalho, e ela
//! muda o tempo todo.

/// bytes de um pedaço
pub const PART: usize = 4096;
/// pedaços da maior RAM de cartucho, de 256 KB. Cada um é conferido uma vez a cada tantos quadros
pub const PARTS: usize = 64;

/// As somas de verificação de cada pedaço.
pub struct Parts {
    /// a do que está no cartão
    saved: [u32; PARTS],
    /// a da última conferida
    seen: [u32; PARTS],
}

impl Parts {
    /// `sum` soma o pedaço `k`; o que está na RAM é o que está no cartão.
    pub fn new(sum: impl Fn(usize) -> u32) -> Self {
        let saved = core::array::from_fn(sum);
        Parts { saved, seen: saved }
    }

    /// O pedaço `k` mudou e já ficou igual de uma conferida para a outra: é hora de gravar.
    pub fn settled(&mut self, k: usize, now: u32) -> bool {
        let steady = core::mem::replace(&mut self.seen[k], now) == now;
        steady && now != self.saved[k]
    }

    pub fn changed(&self, k: usize, now: u32) -> bool {
        self.saved[k] != now
    }

    /// O pedaço `k` foi gravado.
    pub fn wrote(&mut self, k: usize, now: u32) {
        self.saved[k] = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_only_what_changed_and_stopped() {
        let mut p = Parts::new(|_| 7);
        assert!(!p.settled(3, 7));
        // mudando a cada conferida, como a memória de trabalho
        assert!(!p.settled(3, 8) && !p.settled(3, 9));
        assert!(p.changed(3, 9));
        assert!(p.settled(3, 9));
        p.wrote(3, 9);
        assert!(!p.settled(3, 9) && !p.changed(3, 9));
        // a gravação falhou: tenta de novo na próxima
        assert!(!p.settled(4, 1) && p.settled(4, 1) && p.settled(4, 1));
    }
}
