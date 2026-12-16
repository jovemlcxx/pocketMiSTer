//! A fila de linhas da imagem, para dois núcleos desenharem enquanto um deles emula.
//!
//! A cada linha o console guarda aqui os registradores do vídeo ([`Queue::post`]) e segue. Cada
//! núcleo que desenha tem um [`Painter`] e pega a próxima linha da fila ([`Queue::paint`]). O que
//! as linhas leem da memória de vídeo e dos sprites não pode mudar enquanto há linha na fila: quem
//! vai mudar espera antes ([`crate::ppu::Ppu::settle`]). As cores mudam no meio da imagem em muito
//! jogo (os degradês), e esperar a cada linha tiraria um núcleo do serviço. Por isso as mudanças
//! delas vão numa lista, e cada pintor as aplica na cópia dele até a posição que a linha pede.

use crate::line::{self, Screen, Source, Target};
use crate::ppu::{Objects, Regs};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering};

/// linhas que esperam na fila
const LEN: usize = 32;
/// mudanças de cor desde a última vez que a fila esvaziou
const CHANGES: usize = 256;

#[derive(Clone, Copy)]
struct Line {
    regs: Regs,
    /// o sprite que vem primeiro
    first: u8,
    /// quantas mudanças de cor valem para ela
    changes: u16,
}

/// O que um núcleo precisa para desenhar: o rascunho da linha e a cópia dele das cores.
pub struct Painter {
    target: Target,
    cgram: [u16; 256],
    /// de qual lista de mudanças veio a cópia, e quantas dela já entraram
    list: u32,
    applied: usize,
}

impl Painter {
    pub const NEW: Painter = Painter {
        target: Target::NEW,
        cgram: [0; 256],
        list: 0,
        applied: 0,
    };

    /// Desenha uma linha na hora, sem fila.
    pub fn draw(&mut self, r: &Regs, s: &Source, v: usize, screen: &mut Screen) -> u8 {
        line::draw(r, s, v, &mut self.target, &mut screen.px[v - 1])
    }
}

pub struct Queue {
    lines: [UnsafeCell<Line>; LEN],
    /// o número da linha em cada lugar (a primeira da imagem é a 1)
    rows: [AtomicU16; LEN],
    /// o lugar tem uma linha que ainda não ficou pronta
    waiting: [AtomicBool; LEN],
    /// linhas postas, pegas e prontas desde o começo (as contas dão a volta)
    posted: AtomicU32,
    taken: AtomicU32,
    done: AtomicU32,
    /// as cores no começo da lista, e as mudanças: lugar e cor
    start: UnsafeCell<[u16; 256]>,
    changes: UnsafeCell<[(u8, u16); CHANGES]>,
    /// o número da lista de agora
    list: AtomicU32,
    /// quantas mudanças ela tem (só quem põe usa)
    n: usize,
    /// as cores mudaram com a fila vazia: a próxima linha começa uma lista nova
    fresh: bool,
    /// outro núcleo também desenha; sem ele o console desenha na hora, sem passar pela fila
    pub shared: bool,
    /// se a linha da imagem (a partir da 0) já pode ser desenhada. A placa desenha na própria
    /// memória que está saindo no monitor, e só por cima do que já saiu.
    pub gate: fn(usize) -> bool,
    /// os bits de $213E juntados pelas linhas prontas
    overflow: AtomicU8,
}

// SAFETY: um núcleo só põe, e cada linha é de quem a pegou (`taken` só anda com troca atômica)
// até ele marcar o lugar como livre. `start` e `changes` só são refeitos com a fila vazia, e uma
// mudança nova entra depois das que as linhas da fila leem.
unsafe impl Sync for Queue {}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    pub const fn new() -> Self {
        const EMPTY: Line = Line {
            regs: Regs::OFF,
            first: 0,
            changes: 0,
        };
        Queue {
            lines: [const { UnsafeCell::new(EMPTY) }; LEN],
            rows: [const { AtomicU16::new(0) }; LEN],
            waiting: [const { AtomicBool::new(false) }; LEN],
            posted: AtomicU32::new(0),
            taken: AtomicU32::new(0),
            done: AtomicU32::new(0),
            start: UnsafeCell::new([0; 256]),
            changes: UnsafeCell::new([(0, 0); CHANGES]),
            list: AtomicU32::new(0),
            n: 0,
            fresh: true,
            shared: false,
            gate: |_| true,
            overflow: AtomicU8::new(0),
        }
    }

    /// Há linha esperando ou sendo desenhada.
    #[inline(always)]
    pub fn busy(&self) -> bool {
        self.done.load(Ordering::Acquire) != self.posted.load(Ordering::Relaxed)
    }

    /// O lugar da próxima linha ainda está ocupado.
    pub fn full(&self) -> bool {
        let at = self.posted.load(Ordering::Relaxed) as usize % LEN;
        self.waiting[at].load(Ordering::Acquire)
    }

    /// Anota a cor nova `c` no lugar `at`. `false`: a lista encheu, e quem chama tem que esvaziar
    /// a fila e tentar de novo.
    pub fn set_color(&mut self, at: usize, c: u16) -> bool {
        if !self.busy() {
            self.fresh = true;
        } else if self.n < CHANGES {
            self.changes.get_mut()[self.n] = (at as u8, c);
            self.n += 1;
        } else {
            return false;
        }
        true
    }

    /// Põe a linha `v` na fila, que não pode estar cheia. `cgram` são as cores de agora.
    pub fn post(&mut self, regs: &Regs, v: usize, first: usize, cgram: &[u16; 256]) {
        debug_assert!(!self.full());
        if self.fresh {
            // a fila esvaziou depois da última linha: ninguém está lendo a lista
            self.fresh = false;
            self.n = 0;
            *self.start.get_mut() = *cgram;
            self.list.fetch_add(1, Ordering::Release);
        }
        let posted = self.posted.load(Ordering::Relaxed);
        let at = posted as usize % LEN;
        *self.lines[at].get_mut() = Line {
            regs: *regs,
            first: first as u8,
            changes: self.n as u16,
        };
        self.rows[at].store(v as u16, Ordering::Relaxed);
        self.waiting[at].store(true, Ordering::Relaxed);
        self.posted.store(posted.wrapping_add(1), Ordering::Release);
    }

    /// Pega a próxima linha, se há uma e se ela já pode ser desenhada.
    fn take(&self) -> Option<usize> {
        loop {
            let taken = self.taken.load(Ordering::Relaxed);
            if taken == self.posted.load(Ordering::Acquire) {
                return None;
            }
            let at = taken as usize % LEN;
            let row = usize::from(self.rows[at].load(Ordering::Relaxed)) - 1;
            if !(self.gate)(row) {
                return None;
            }
            let next = taken.wrapping_add(1);
            let won =
                self.taken
                    .compare_exchange(taken, next, Ordering::Acquire, Ordering::Relaxed);
            if won.is_ok() {
                return Some(at);
            }
        }
    }

    /// Desenha a próxima linha da fila em `screen`. `false`: não havia o que desenhar.
    ///
    /// # Safety
    /// Os três ponteiros valem, e enquanto há linha na fila ninguém muda `vram` nem `objects`, nem
    /// toca nas linhas de `screen` que estão nela. Cada núcleo usa o pintor dele.
    pub unsafe fn paint(
        &self,
        painter: &mut Painter,
        vram: *const [u16; 0x8000],
        objects: *const Objects,
        screen: *mut Screen,
    ) -> bool {
        let Some(at) = self.take() else {
            return false;
        };
        let v = usize::from(self.rows[at].load(Ordering::Relaxed));
        // SAFETY: o lugar é deste núcleo desde `take`; `start` e as mudanças até `changes` não
        // mudam enquanto a linha não fica pronta; o resto é de quem chama.
        unsafe {
            let line = &*self.lines[at].get();
            let list = self.list.load(Ordering::Acquire);
            if painter.list != list {
                (painter.list, painter.applied) = (list, 0);
                painter.cgram = *self.start.get();
            }
            let until = usize::from(line.changes);
            let changes = self.changes.get().cast::<(u8, u16)>();
            while painter.applied < until {
                let (at, c) = *changes.add(painter.applied);
                painter.cgram[usize::from(at)] = c;
                painter.applied += 1;
            }
            let source = Source {
                vram: &*vram,
                cgram: &painter.cgram,
                objects: &*objects,
                first: usize::from(line.first),
            };
            let out = &mut (*screen).px[v - 1];
            let overflow = line::draw(&line.regs, &source, v, &mut painter.target, out);
            if overflow != 0 {
                self.overflow.fetch_or(overflow, Ordering::Relaxed);
            }
        }
        self.waiting[at].store(false, Ordering::Release);
        self.done.fetch_add(1, Ordering::Release);
        true
    }

    /// Os bits de $213E das linhas prontas até aqui, e zera.
    pub fn take_overflow(&self) -> u8 {
        self.overflow.swap(0, Ordering::Relaxed)
    }
}
