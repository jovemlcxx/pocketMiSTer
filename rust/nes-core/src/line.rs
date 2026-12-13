//! O desenho de uma linha inteira da tela, à parte do resto da PPU.
//!
//! Quase toda linha sai sem o CPU mexer em nada no meio dela. Essas a PPU não desenha: anota o que
//! o desenho precisa saber ([`Line`]), põe numa fila ([`Queue`]) e segue. Quem desenha é o segundo
//! núcleo da placa ou, sem ele, a própria PPU, no último momento em que dá no mesmo
//! ([`crate::Ppu::settle`]): antes de alguém escrever nas tabelas de nomes, na CHR-RAM ou na
//! paleta, ou de ler a imagem.

use crate::ppu::{H, NAMES, W};
use core::sync::atomic::{AtomicU32, Ordering};

/// tamanho da memória de vídeo ([`crate::Ppu::vram`])
pub const VRAM: usize = NAMES as usize + 0x1000;
/// a cor final de 4 pixels de fundo de uma vez, por atributo ([`crate::Ppu::bg_lut`])
pub type Lut = [[u32; 256]; 4];

/// quantas linhas cabem na fila
const LEN: usize = 32;

pub(crate) static NO_CHR: [u8; 0x400] = [0; 0x400];

/// Uma linha de um tile do fundo: os dois planos do padrão e o atributo (0-3).
#[derive(Clone, Copy, Default)]
pub(crate) struct Tile {
    pub lo: u8,
    pub hi: u8,
    pub att: u8,
}

/// Os sprites da linha, como a PPU os deixou nas buscas da linha anterior.
#[derive(Clone, Copy, Default)]
pub(crate) struct Sprites {
    pub count: u8,
    pub x: [u8; 8],
    pub attr: [u8; 8],
    pub lo: [u8; 8],
    pub hi: [u8; 8],
}

/// Tudo o que falta para desenhar uma linha, fora as memórias que o desenho só lê.
#[derive(Clone, Copy)]
pub struct Line<'a> {
    /// as quatro páginas de 1 KB da tabela de padrões do fundo, na CHR-ROM
    pub(crate) pages: [&'a [u8; 0x400]; 4],
    /// com CHR-RAM: onde cada uma está em `vram`
    pub(crate) ram: Option<[u16; 4]>,
    /// MMC2 e MMC4: os bancos que os tiles $FD e $FE põem à vista no meio da linha
    pub(crate) latch: Option<[&'a [u8; 0x1000]; 2]>,
    /// onde começam, em `vram`, os 32 nomes e os 8 atributos da linha: na tabela em que ela
    /// começa e na vizinha
    pub(crate) names: [u16; 2],
    pub(crate) attrs: [u16; 2],
    pub(crate) row: u8,
    /// $2001
    pub(crate) mask: u8,
    pub(crate) fine_x: u8,
    /// linha do tile
    pub(crate) fine_y: u8,
    /// os dois tiles buscados no fim da linha anterior, e a coluna do terceiro
    pub(crate) first: [Tile; 2],
    pub(crate) col: u8,
    /// 4 se os atributos são os da metade de baixo do bloco de 32 x 32
    pub(crate) quad: u8,
    pub(crate) sprites: Sprites,
}

/// Deslocamento em `vram` -> fatia de tamanho fixo. A máscara só tira a checagem de limite: quem
/// monta a linha só gera deslocamentos que existem.
#[inline(always)]
fn at<const N: usize>(vram: &[u8; VRAM], offset: u16) -> &[u8; N] {
    let o = usize::from(offset).min(VRAM - N);
    // INFALLIBLE: a fatia tem N bytes
    vram[o..o + N].try_into().expect("fatia de tamanho fixo")
}

impl Line<'_> {
    const BLANK: Line<'static> = Line {
        pages: [&NO_CHR; 4],
        ram: None,
        latch: None,
        names: [NAMES; 2],
        attrs: [NAMES; 2],
        row: 0,
        mask: 0,
        fine_x: 0,
        fine_y: 0,
        first: [Tile {
            lo: 0,
            hi: 0,
            att: 0,
        }; 2],
        col: 0,
        quad: 0,
        sprites: Sprites {
            count: 0,
            x: [0; 8],
            attr: [0; 8],
            lo: [0; 8],
            hi: [0; 8],
        },
    };

    /// a linha da tela (0-239)
    pub fn row(&self) -> usize {
        usize::from(self.row) % H
    }

    /// Desenha a linha em `out`. `vram`, `lut` e `palette` são os da PPU.
    pub fn draw(&self, vram: &[u8; VRAM], lut: &Lut, palette: &[u8; 32], out: &mut [u8; W]) {
        let grey = if self.mask & 0x01 != 0 { 0x30 } else { 0x3F };
        let backdrop = palette[0] & grey;
        // por tile, um bit para cada pixel que não é transparente (o bit 7 é o da esquerda)
        let mut solid = [0u8; 34];
        if self.mask & 0x08 == 0 {
            out.fill(backdrop);
        } else {
            if self.latch.is_some() {
                self.background::<true>(vram, lut, &mut solid, out);
            } else {
                self.background::<false>(vram, lut, &mut solid, out);
            }
            if self.mask & 0x02 == 0 {
                // fundo cortado nos 8 pixels da esquerda
                out[..8].fill(backdrop);
                solid[0] = 0;
                solid[1] &= 0xFF >> (self.fine_x & 7);
            }
        }
        if self.mask & 0x10 != 0 && self.sprites.count != 0 {
            self.sprites(palette, grey, &solid, out);
        }
    }

    /// As buscas dos tiles da linha, uma por chamada, do terceiro em diante (os dois primeiros
    /// são os de `first`).
    #[inline(always)]
    fn tiles<'l, const LATCH: bool>(&'l self, vram: &'l [u8; VRAM]) -> impl FnMut() -> Tile + 'l {
        let mut pages = match self.ram {
            None => self.pages,
            Some(offsets) => offsets.map(|o| at(vram, o)),
        };
        let mut names: &[u8; 32] = at(vram, self.names[0]);
        let mut attrs: &[u8; 8] = at(vram, self.attrs[0]);
        let (fine_y, quad) = (usize::from(self.fine_y & 7), self.quad & 4);
        let mut col = usize::from(self.col);
        move || {
            if col == 32 {
                col = 0;
                names = at(vram, self.names[1]);
                attrs = at(vram, self.attrs[1]);
            }
            let name = names[col & 31];
            let att = attrs[(col >> 2) & 7] >> (quad | (col as u8 & 2));
            col += 1;
            let page = pages[usize::from(name >> 6)];
            let row = usize::from(name & 0x3F) << 4 | fine_y;
            let (lo, hi) = (page[row], page[row | 8]);
            if LATCH
                && (name == 0xFD || name == 0xFE)
                && let Some(banks) = self.latch
            {
                // vale para as buscas seguintes
                let bank = banks[usize::from(name == 0xFE)].as_chunks::<0x400>().0;
                pages = [&bank[0], &bank[1], &bank[2], &bank[3]];
            }
            Tile { lo, hi, att }
        }
    }

    /// O sprite 0 encosta no fundo nesta linha? É o que a flag de $2002 diz ao jogo, e por isso
    /// quem pergunta é a PPU, ao anotar a linha.
    pub(crate) fn sprite0_hits(&self, vram: &[u8; VRAM]) -> bool {
        let x = usize::from(self.sprites.x[0]);
        let mut bits = self.sprites.lo[0] | self.sprites.hi[0];
        if x < 8 && self.mask & 0x06 != 0x06 {
            bits &= (0xFFu32 >> (8 - x)) as u8; // um dos dois cortado na borda da esquerda
        } else if x > 247 {
            bits &= (0xFFu32 << (x - 247)) as u8; // a última coluna não conta
        }
        if bits == 0 {
            return false;
        }
        let x = x + usize::from(self.fine_x & 7);
        // os dois tiles embaixo do sprite
        let mut next = self.tiles::<true>(vram);
        let [mut a, mut b] = self.first;
        for _ in 0..x >> 3 {
            a = b;
            b = next();
        }
        let solid = u32::from(a.lo | a.hi) << 8 | u32::from(b.lo | b.hi);
        u32::from(bits) & ((solid << (x & 7)) >> 8) != 0
    }

    /// Os 33 tiles que aparecem na linha, 4 pixels por consulta à tabela. O primeiro perde
    /// `fine_x` pixels na borda da esquerda, e o último só mostra esses.
    #[inline(always)]
    fn background<const LATCH: bool>(
        &self,
        vram: &[u8; VRAM],
        lut: &Lut,
        solid: &mut [u8; 34],
        out: &mut [u8; W],
    ) {
        let mut next = self.tiles::<LATCH>(vram);
        let colors = |t: Tile| {
            let lut = &lut[usize::from(t.att & 3)];
            let left = (t.hi & 0xF0) | (t.lo >> 4);
            let right = (t.hi << 4) | (t.lo & 0x0F);
            (lut[usize::from(left)], lut[usize::from(right)])
        };
        let put = |out: &mut [u8; 8], (left, right): (u32, u32)| {
            out[..4].copy_from_slice(&left.to_le_bytes());
            out[4..].copy_from_slice(&right.to_le_bytes());
        };

        let fx = usize::from(self.fine_x & 7);
        let [t0, t1] = self.first;
        // os 8 bytes cabem inteiros: o tile seguinte cobre os que sobram
        let (left, right) = colors(t0);
        let cut = (u64::from(right) << 32 | u64::from(left)) >> (8 * fx);
        out[..8].copy_from_slice(&cut.to_le_bytes());
        solid[0] = t0.lo | t0.hi;
        solid[1] = t1.lo | t1.hi;
        let chunks = out[8 - fx..].as_chunks_mut::<8>().0;
        if let Some((second, rest)) = chunks.split_first_mut() {
            put(second, colors(t1));
            for (chunk, s) in rest.iter_mut().zip(&mut solid[2..]) {
                let t = next();
                *s = t.lo | t.hi;
                put(chunk, colors(t));
            }
        }
        if fx != 0 {
            let t = next();
            solid[32] = t.lo | t.hi;
            let mut px = [0; 8];
            put(&mut px, colors(t));
            for (o, c) in out[W - fx..].iter_mut().zip(px) {
                *o = c;
            }
        }
    }

    /// Os sprites por cima do fundo. Em cada pixel ganha o de menor índice que tem cor ali, e é
    /// ele que diz se fica atrás do fundo.
    #[inline(always)]
    fn sprites(&self, palette: &[u8; 32], grey: u8, solid: &[u8; 34], out: &mut [u8; W]) {
        // 8 bits a partir do bit `x` de uma fileira de bytes
        let bits_at = |row: &[u8; 34], x: usize| {
            let c = (x >> 3).min(32); // com a rolagem fina, passa um tile da borda
            let pair = u32::from(row[c]) << 8 | u32::from(row[c + 1]);
            ((pair << (x & 7)) >> 8) as u8
        };
        let s = &self.sprites;
        // um bit por pixel da tela que um sprite de índice menor já tem
        let mut taken = [0u8; 34];
        for i in 0..usize::from(s.count).min(8) {
            let (lo, hi, attr) = (s.lo[i], s.hi[i], s.attr[i]);
            let x = usize::from(s.x[i]);
            let mut bits = lo | hi;
            if x < 8 && self.mask & 0x04 == 0 {
                bits &= (0xFFu32 >> (8 - x)) as u8; // cortados na borda da esquerda
            } else if x > 248 {
                bits &= (0xFFu32 << (x - 248)) as u8; // o que passa da borda da direita
            }
            if bits == 0 {
                continue;
            }
            let mut show = bits & !bits_at(&taken, x);
            let c = (x >> 3) & 31;
            let pair = (u32::from(bits) << 8) >> (x & 7);
            taken[c] |= (pair >> 8) as u8;
            taken[c + 1] |= pair as u8;
            if attr & 0x20 != 0 {
                show &= !bits_at(solid, x + usize::from(self.fine_x & 7));
            }
            // com cor, o índice nunca cai nos espelhos $3F10/14/18/1C
            let base = 0x10 | (attr & 3) << 2;
            while show != 0 {
                let k = show.leading_zeros() as usize;
                show &= !(0x80 >> k);
                let color = (hi >> (7 - k) & 1) << 1 | (lo >> (7 - k) & 1);
                out[(x + k) & 0xFF] = palette[usize::from((base | color) & 0x1F)] & grey;
            }
        }
    }
}

/// As linhas à espera de quem desenha. Um lado só põe (a PPU) e um lado só tira.
pub struct Queue<'a> {
    lines: [Line<'a>; LEN],
    /// linhas postas e linhas prontas desde que o console ligou (a conta dá a volta)
    posted: AtomicU32,
    done: AtomicU32,
    /// outro núcleo desenha, com [`Queue::next`] e [`Queue::finish`]; sem ele, a própria PPU
    pub shared: bool,
}

impl<'a> Queue<'a> {
    pub(crate) const fn new() -> Self {
        Queue {
            lines: [Line::BLANK; LEN],
            posted: AtomicU32::new(0),
            done: AtomicU32::new(0),
            shared: false,
        }
    }

    /// A próxima linha a desenhar. Ela fica na fila até [`Queue::finish`].
    pub fn next(&self) -> Option<&Line<'a>> {
        let done = self.done.load(Ordering::Relaxed);
        (self.posted.load(Ordering::Acquire) != done).then(|| &self.lines[done as usize % LEN])
    }

    /// A linha de [`Queue::next`] está pronta na imagem.
    pub fn finish(&self) {
        let done = self.done.load(Ordering::Relaxed);
        self.done.store(done.wrapping_add(1), Ordering::Release);
    }

    /// Ainda há linha esperando ou sendo desenhada.
    #[inline(always)]
    pub(crate) fn busy(&self) -> bool {
        self.posted.load(Ordering::Relaxed) != self.done.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub(crate) fn full(&self) -> bool {
        let posted = self.posted.load(Ordering::Relaxed);
        posted.wrapping_sub(self.done.load(Ordering::Acquire)) as usize >= LEN
    }

    /// Põe uma linha; a fila não pode estar cheia ([`Queue::full`]).
    #[inline(always)]
    pub(crate) fn push(&mut self, line: Line<'a>) {
        let posted = self.posted.load(Ordering::Relaxed);
        self.lines[posted as usize % LEN] = line;
        self.posted.store(posted.wrapping_add(1), Ordering::Release);
    }

    /// Solta as referências à CHR-ROM que as linhas já desenhadas guardam.
    pub(crate) fn eject(&mut self) {
        self.lines.fill(Line::BLANK);
    }
}
