//! O desenho de uma linha inteira do SNES.
//!
//! Cada camada deixa os pontos dela numa linha de rascunho de 16 bits por ponto, que leva junto a
//! prioridade:
//!
//!   15-12 prioridade    11 entra na conta de cores    10-8 camada    7-0 cor da paleta
//!
//! Prioridade 0 é transparente (na tela principal, o fundo liso).
//!
//! Com a prioridade nos bits de cima, juntar uma camada é ficar com o maior dos dois números, na
//! ordem que for. O Cortex-M33 faz isso de dois em dois pontos com duas instruções ([`max2`]), e
//! oito pontos de um bloco saem dos bytes dele por consulta a tabela ([`SPREAD`], [`PAIR4`]).
//!
//! No fim, a tela principal vira cores, com a conta de cores, as janelas e o brilho.

use crate::ppu::{Objects, Regs};

pub const W: usize = 256;
pub const H: usize = 239;

/// A imagem, em cores de 15 bits do console (vermelho nos bits de baixo).
pub struct Screen {
    pub px: [[u16; W]; H],
}

impl Screen {
    pub const BLACK: Screen = Screen { px: [[0; W]; H] };
}

/// Soma de verificação da imagem, para comparar a da placa com a do PC.
pub fn digest(h: u32, screen: &Screen) -> u32 {
    let mix = |h: u32, c: &u16| (h ^ u32::from(*c)).wrapping_mul(16_777_619);
    screen.px.as_flattened().iter().fold(h, mix)
}

/// De onde a linha sai.
pub struct Source<'a> {
    pub vram: &'a [u16; 0x8000],
    pub cgram: &'a [u16; 256],
    pub objects: &'a Objects,
    /// o sprite que vem primeiro
    pub first: usize,
}

/// folga dos dois lados da linha: os blocos da ponta passam dela
const PAD: usize = 8;
type Row = [u16; W + 2 * PAD];

/// Uma linha com o mesmo número em todos os pontos.
#[inline(never)]
fn fill(row: &mut Row, v: u16) {
    // a rotina da biblioteca custava 5% do quadro; aqui são quatro escritas por volta
    let v = u32::from(v) * 0x1_0001;
    for block in row.as_chunks_mut::<8>().0 {
        // SAFETY: um bloco são 8 números de 16 bits, o tamanho de 4 palavras.
        unsafe {
            block
                .as_mut_ptr()
                .cast::<[u32; 4]>()
                .write_unaligned([v; 4])
        };
    }
}

/// o ponto entra na conta de cores
const MATH: u16 = 0x800;
/// as camadas, como ficam nos bits 8 a 10 de um ponto; o fundo liso é 0, e os BG são 1 a 4
const OBJ: u16 = 5;
/// sprites das paletas 0 a 3, que não entram na conta de cores
const OBJ_PLAIN: u16 = 6;
/// prioridade de cada nível de sprite
const OBJ_Z: [u16; 4] = [3, 6, 9, 12];

/// Cada bit de um byte num grupo de 4 bits, o mais alto (o ponto da esquerda) no primeiro.
static SPREAD: [u32; 256] = {
    let mut t = [0; 256];
    let mut v = 0;
    while v < 256 {
        let mut b = 0;
        while b < 8 {
            if v & 0x80 >> b != 0 {
                t[v] |= 1 << (4 * b);
            }
            b += 1;
        }
        v += 1;
    }
    t
};

/// Dois pontos de 4 bits abertos em dois de 16, com os bits de cima todos em 1 se o ponto não é
/// transparente: um `and` com a paleta e a prioridade acaba o serviço.
static PAIR4: [u32; 256] = pairs(0xFFF0);
/// O mesmo para pontos de 2 bits (os índices só vão até 0x33).
static PAIR2: [u32; 52] = {
    let all = pairs(0xFFFC);
    let mut t = [0; 52];
    let mut v = 0;
    while v < 52 {
        t[v] = all[v];
        v += 1;
    }
    t
};

const fn pairs(opaque: u32) -> [u32; 256] {
    let mut t = [0; 256];
    let mut v = 0;
    while v < 256 {
        let (a, b) = (v as u32 & 15, v as u32 >> 4);
        if a != 0 {
            t[v] |= opaque | a;
        }
        if b != 0 {
            t[v] |= (opaque | b) << 16;
        }
        v += 1;
    }
    t
}

/// O maior de cada par de números de 16 bits.
#[inline(always)]
fn max2(old: u32, new: u32) -> u32 {
    #[cfg(target_arch = "arm")]
    {
        let out;
        // SAFETY: duas instruções de conta, sem memória nem pilha; os indicadores GE que a
        // primeira muda são lidos pela segunda e por mais ninguém.
        unsafe {
            core::arch::asm!(
                "usub16 {out}, {new}, {old}",
                "sel {out}, {new}, {old}",
                out = out(reg) out, new = in(reg) new, old = in(reg) old,
                options(pure, nomem, nostack),
            )
        };
        out
    }
    #[cfg(not(target_arch = "arm"))]
    {
        (old & 0xFFFF).max(new & 0xFFFF) | (old >> 16).max(new >> 16) << 16
    }
}

/// O novo onde ele não é transparente, e o velho no resto.
#[inline(always)]
fn over2(old: u32, new: u32) -> u32 {
    #[cfg(target_arch = "arm")]
    {
        let out;
        // SAFETY: como em `max2`.
        unsafe {
            core::arch::asm!(
                "usub16 {out}, {new}, {one}",
                "sel {out}, {new}, {old}",
                out = out(reg) out, new = in(reg) new, old = in(reg) old,
                one = in(reg) 0x0001_0001u32,
                options(pure, nomem, nostack),
            )
        };
        out
    }
    #[cfg(not(target_arch = "arm"))]
    {
        let pick = |s: u32| {
            let n = new >> s & 0xFFFF;
            (if n != 0 { n } else { old >> s & 0xFFFF }) << s
        };
        pick(0) | pick(16)
    }
}

/// Junta dois pontos à linha, a partir da posição `x`.
#[inline(always)]
fn put2(row: &mut Row, x: usize, new: u32, join: fn(u32, u32) -> u32) {
    debug_assert!(x + 2 <= row.len());
    // SAFETY: quem chama desenha blocos que começam em `PAD - 7` ou depois e acabam até o fim da
    // folga da direita (conferido acima nos testes).
    unsafe {
        let p = row.as_mut_ptr().add(x).cast::<u32>();
        p.write_unaligned(join(p.read_unaligned(), new));
    }
}

/// Os 8 pontos de um bloco de 4 bits por ponto, um em cada grupo de 4 bits.
#[inline(always)]
fn chunk4(low: u16, high: u16) -> u32 {
    chunk2(low) | chunk2(high) << 2
}

#[inline(always)]
fn chunk2(w: u16) -> u32 {
    SPREAD[usize::from(w & 0xFF)] | SPREAD[usize::from(w >> 8)] << 1
}

/// Espelha uma palavra de desenho: a ordem dos bits de cada byte.
#[inline(always)]
fn mirror(w: u16) -> u16 {
    w.reverse_bits().swap_bytes()
}

/// Uma janela já resolvida numa linha: trechos seguidos, cada um dentro ou fora dela.
struct Cuts {
    n: usize,
    /// onde cada trecho acaba, e se ele está dentro
    ends: [(u16, bool); 5],
}

impl Cuts {
    /// `bits` são os 4 da camada em $2123-$2125, e `logic` os 2 de $212A/$212B.
    fn new(r: &Regs, bits: u8, logic: u8) -> Cuts {
        let (one, two) = (bits & 2 != 0, bits & 8 != 0);
        let mut cuts = Cuts {
            n: 1,
            ends: [(W as u16, false); 5],
        };
        if !one && !two {
            return cuts;
        }
        let [l1, r1, l2, r2] = r.edges.map(u16::from);
        // os pontos em que alguma das duas pode virar
        let mut at = [l1, r1 + 1, l2, r2 + 1, W as u16];
        if !one {
            (at[0], at[1]) = (0, 0);
        }
        if !two {
            (at[2], at[3]) = (0, 0);
        }
        // cinco números, quase em ordem
        for i in 1..5 {
            let mut k = i;
            while k > 0 && at[k] < at[k - 1] {
                at.swap(k, k - 1);
                k -= 1;
            }
        }
        cuts.n = 0;
        let mut start = 0;
        for end in at {
            if end <= start {
                continue;
            }
            let a = (l1..=r1).contains(&start) != (bits & 1 != 0);
            let b = (l2..=r2).contains(&start) != (bits & 4 != 0);
            let inside = match (one, two) {
                (true, false) => a,
                (false, true) => b,
                _ => match logic & 3 {
                    0 => a | b,
                    1 => a & b,
                    2 => a ^ b,
                    _ => a == b,
                },
            };
            cuts.ends[cuts.n] = (end, inside);
            cuts.n += 1;
            start = end;
        }
        cuts
    }

    /// A janela da camada `k`, se ela corta algum ponto desta linha.
    fn of_layer(r: &Regs, k: usize) -> Option<Cuts> {
        if (r.main & r.main_cut | r.sub & r.sub_cut) & 1 << k == 0 {
            return None;
        }
        let (bits, logic) = window_of(r, k);
        let cuts = Cuts::new(r, bits, logic);
        cuts.ends[..cuts.n].iter().any(|e| e.1).then_some(cuts)
    }

    /// Cada trecho: começo, fim e se está dentro.
    fn spans(&self) -> impl Iterator<Item = (usize, usize, bool)> + '_ {
        let mut start = 0;
        self.ends[..self.n].iter().map(move |&(end, inside)| {
            let s = (start, usize::from(end), inside);
            start = usize::from(end);
            s
        })
    }
}

/// Os 4 bits de janela da camada `k` (0 a 3 os BG, 4 os sprites, 5 a conta de cores) e os 2 de
/// como as janelas se juntam.
fn window_of(r: &Regs, k: usize) -> (u8, u8) {
    let bits = r.windows[k / 2] >> (4 * (k & 1)) & 15;
    let logic = if k < 4 {
        r.logic[0] >> (2 * k)
    } else {
        r.logic[1] >> (2 * (k - 4))
    };
    (bits, logic & 3)
}

/// O rascunho de uma linha: as duas telas em que as camadas entram e a camada da vez. Quem desenha
/// guarda um e o passa para todas as linhas.
pub struct Target {
    main: Row,
    sub: Row,
    row: Row,
    /// a tela secundária entra na conta de cores desta linha
    sub_on: bool,
}

impl Target {
    pub const NEW: Target = Target {
        main: [0; W + 2 * PAD],
        sub: [0; W + 2 * PAD],
        row: [0; W + 2 * PAD],
        sub_on: false,
    };

    /// Junta a linha pronta da camada `k` às telas em que ela aparece, sem o que a janela corta.
    fn merge(&mut self, r: &Regs, k: usize, cuts: &Option<Cuts>) {
        let bit = 1 << k;
        let screens = [
            (&mut self.main, r.main & bit != 0, r.main_cut & bit != 0),
            (
                &mut self.sub,
                self.sub_on && r.sub & bit != 0,
                r.sub_cut & bit != 0,
            ),
        ];
        for (screen, on, cut) in screens {
            if !on {
                continue;
            }
            match cuts {
                Some(cuts) if cut => {
                    for (a, b, inside) in cuts.spans() {
                        if !inside {
                            join(screen, &self.row, a, b);
                        }
                    }
                }
                _ => join(screen, &self.row, 0, W),
            }
        }
    }
}

/// Dois pontos vizinhos numa palavra só, o da esquerda embaixo.
#[inline(always)]
fn word(p: &[u16; 2]) -> u32 {
    u32::from(p[0]) | u32::from(p[1]) << 16
}

#[inline(always)]
fn halves(w: u32) -> [u16; 2] {
    [w as u16, (w >> 16) as u16]
}

/// Junta os pontos de `a` até `b` de uma linha à outra.
#[inline(never)]
fn join(screen: &mut Row, row: &Row, a: usize, b: usize) {
    let to = &mut screen[PAD + a..PAD + b];
    let from = &row[PAD + a..PAD + b];
    let (to2, to1) = to.as_chunks_mut::<2>();
    let (from2, from1) = from.as_chunks::<2>();
    for (t, f) in to2.iter_mut().zip(from2) {
        let f = word(f);
        if f != 0 {
            *t = halves(max2(word(t), f));
        }
    }
    for (t, &f) in to1.iter_mut().zip(from1) {
        *t = (*t).max(f);
    }
}

/// O desenho de um fundo: bits por ponto e as prioridades dos dois níveis.
type Plane = (u8, [u16; 2]);

const fn planes(mode: u8, bg3_front: bool) -> [Plane; 4] {
    const NONE: Plane = (0, [0; 2]);
    match mode {
        0 => [(2, [8, 11]), (2, [7, 10]), (2, [2, 5]), (2, [1, 4])],
        1 => [
            (4, [8, 11]),
            (4, [7, 10]),
            (2, [2, if bg3_front { 13 } else { 5 }]),
            NONE,
        ],
        2 => [(4, [5, 11]), (4, [2, 8]), NONE, NONE],
        3 => [(8, [5, 11]), (4, [2, 8]), NONE, NONE],
        4 => [(8, [5, 11]), (2, [2, 8]), NONE, NONE],
        5 => [(4, [5, 11]), (2, [2, 8]), NONE, NONE],
        6 => [(4, [5, 11]), NONE, NONE, NONE],
        _ => [(7, [4, 4]), (7, [2, 7]), NONE, NONE],
    }
}

/// Desenha a linha `v` do console (a primeira da imagem é a 1) em `out`. Devolve os bits de $213E
/// que dizem se houve sprites ou pedaços demais.
pub fn draw(r: &Regs, s: &Source, v: usize, t: &mut Target, out: &mut [u16; W]) -> u8 {
    if r.display & 0x80 != 0 || r.display & 0x0F == 0 {
        out.fill(0);
        return 0;
    }
    fill(&mut t.main, math_of(r, 5));
    // a secundária só aparece somada, e só onde alguma camada pede a conta
    t.sub_on = r.math & 2 != 0 && r.math_on & 0x3F != 0 && r.math & 0x30 != 0x30;
    if t.sub_on {
        fill(&mut t.sub, 0);
    }
    let planes = planes(r.mode & 7, r.mode & 8 != 0);
    for (n, &(bpp, z)) in planes.iter().enumerate() {
        let bit = 1u8 << n;
        let on = (r.main & bit != 0, t.sub_on && r.sub & bit != 0);
        if bpp == 0 || on == (false, false) || bpp == 7 && n == 1 && !r.ext_bg() {
            continue;
        }
        let mosaic = if r.mosaic & bit != 0 {
            usize::from(r.mosaic >> 4) + 1
        } else {
            1
        };
        let cuts = Cuts::of_layer(r, n);
        let line = v - (v - 1) % mosaic;
        if mosaic == 1 && cuts.is_none() && on.0 != on.1 {
            // o caso comum: direto na tela
            let screen = if on.0 { &mut t.main } else { &mut t.sub };
            background(r, s, n, bpp, z, line, screen);
            continue;
        }
        fill(&mut t.row, 0);
        background(r, s, n, bpp, z, line, &mut t.row);
        if mosaic > 1 {
            for block in t.row[PAD..PAD + W].chunks_mut(mosaic) {
                block.fill(block[0]);
            }
        }
        t.merge(r, n, &cuts);
    }
    let mut overflow = 0;
    if r.main & 16 != 0 || t.sub_on && r.sub & 16 != 0 {
        let drawn;
        (drawn, overflow) = sprites(r, s, v - 1, &mut t.row);
        if drawn {
            t.merge(r, 4, &Cuts::of_layer(r, 4));
        }
    }
    finish(r, s, t, out);
    overflow
}

fn background(r: &Regs, s: &Source, n: usize, bpp: u8, z: [u16; 2], v: usize, row: &mut Row) {
    // o caso comum: blocos de 8x8, sem rolagem por coluna nem 512 pontos
    let plain = matches!(r.mode & 7, 0 | 1 | 3) && r.mode >> (4 + n) & 1 == 0;
    match (bpp, plain) {
        (2, true) => tiles::<2, true>(r, s, n, z, v, row),
        (2, false) => tiles::<2, false>(r, s, n, z, v, row),
        (4, true) => tiles::<4, true>(r, s, n, z, v, row),
        (4, false) => tiles::<4, false>(r, s, n, z, v, row),
        (8, _) => tiles::<8, false>(r, s, n, z, v, row),
        _ => mode7(r, s, n, z, v, row),
    }
}

/// O bit 11 dos pontos da camada `bit` de $2131.
fn math_of(r: &Regs, bit: usize) -> u16 {
    if r.math_on >> bit & 1 != 0 { MATH } else { 0 }
}

/// Um fundo de blocos, com `BPP` bits por ponto. `PLAIN` é o caso comum (veja [`background`]).
#[inline(never)]
fn tiles<const BPP: usize, const PLAIN: bool>(
    r: &Regs,
    s: &Source,
    n: usize,
    z: [u16; 2],
    v: usize,
    row: &mut Row,
) {
    let mode = r.mode & 7;
    let hires = !PLAIN && mode >= 5;
    let big = !PLAIN && r.mode >> (4 + n) & 1 != 0;
    let tall_shift = if big { 4 } else { 3 };
    // nos modos de 512 pontos um bloco tem sempre 16 de largura, que aqui são 8
    let wide_shift = if big && !hires { 4 } else { 3 };
    let (x0, y0) = (usize::from(r.h_scroll[n]), v + usize::from(r.v_scroll[n]));
    let map = usize::from(r.map[n] & 0xFC) << 8;
    let (wide, tall) = (r.map[n] & 1 != 0, r.map[n] & 2 != 0);
    let base = [0, 1].map(|p: usize| {
        let zero = if mode == 0 { n as u32 * 32 } else { 0 };
        let top = u32::from(z[p] << 12 | math_of(r, n)) | (n as u32 + 1) << 8 | zero;
        top | if BPP == 2 { 3 } else { 15 }
    });
    let by_column = !PLAIN && matches!(mode, 2 | 4 | 6);
    // o começo da linha do mapa em que `y` cai
    let map_row = |y: usize| {
        let ty = y >> tall_shift;
        let lower = match (tall && ty & 32 != 0, wide) {
            (false, _) => 0,
            (true, false) => 0x400,
            (true, true) => 0x800,
        };
        map + lower + (ty & 31) * 32
    };
    let (mut y, mut line) = (y0, map_row(y0));
    let mut out = PAD - x0 % 8;
    // o último bloco desenhado: os fundos repetem muito o mesmo
    let (mut last, mut pixels, mut paint) = (None, 0, 0);
    for column in 0..33 {
        let mut x = x0 + 8 * column;
        if by_column && column > 0 {
            let (h, w) = column_scroll(r, s, n, column);
            if let Some(h) = h {
                x = (h & 0x3F8) + 8 * column + x0 % 8;
            }
            y = w.map_or(y0, |w| v + w);
            line = map_row(y);
        }
        let tx = x >> wide_shift;
        let at = line + (tx & 31) + if wide && tx & 32 != 0 { 0x400 } else { 0 };
        let e = s.vram[at & 0x7FFF];
        if PLAIN && last == Some(e) {
            if pixels != 0 {
                open8::<BPP>(row, out, pixels, paint);
            }
            out += 8;
            continue;
        }
        last = Some(e);
        let mut tile = usize::from(e & 0x3FF);
        let (h_flip, v_flip) = (e & 0x4000 != 0, e & 0x8000 != 0);
        if big {
            if !hires && (x & 8 != 0) != h_flip {
                tile += 1;
            }
            if (y & 8 != 0) != v_flip {
                tile += 16;
            }
        }
        let fine = if v_flip { 7 - y % 8 } else { y % 8 };
        let data = usize::from(r.tiles[n]) + (tile & 0x3FF) * 4 * BPP + fine;
        let word = |k: usize| {
            let w = s.vram[data + 8 * k & 0x7FFF];
            if h_flip { mirror(w) } else { w }
        };
        pixels = if BPP == 2 {
            chunk2(word(0))
        } else {
            chunk4(word(0), word(1))
        };
        if hires {
            // o segundo bloco do par, e metade dos pontos de cada um
            let next = usize::from(r.tiles[n]) + (tile + 1 & 0x3FF) * 4 * BPP + fine;
            let word = |k: usize| {
                let w = s.vram[next + 8 * k & 0x7FFF];
                if h_flip { mirror(w) } else { w }
            };
            let other = if BPP == 2 {
                chunk2(word(0))
            } else {
                chunk4(word(0), word(1))
            };
            let (a, b) = if h_flip {
                (other, pixels)
            } else {
                (pixels, other)
            };
            pixels = halve(a) | halve(b) << 16;
        }
        let palette = u32::from(e >> 10 & 7);
        let base = base[usize::from(e >> 13 & 1)];
        if BPP == 8 {
            let high = chunk4(word(2), word(3));
            if pixels | high != 0 {
                let top = base & 0xFF00;
                for k in 0..4 {
                    let pair = |c: u32| {
                        let b = c >> (8 * k) & 0xFF;
                        b & 15 | (b & 0xF0) << 12
                    };
                    let c = pair(pixels) | pair(high) << 4;
                    let mut new = 0;
                    if c & 0xFFFF != 0 {
                        new |= top;
                    }
                    if c >> 16 != 0 {
                        new |= top << 16;
                    }
                    put2(row, out + 2 * k, new | c, max2);
                }
            }
        } else if pixels != 0 {
            let base = base | palette << if BPP == 2 { 2 } else { 4 };
            paint = base | base << 16;
            open8::<BPP>(row, out, pixels, paint);
        }
        out += 8;
    }
}

/// Junta à linha os 8 pontos de um bloco de 2 ou 4 bits. `paint` é a prioridade, a camada e a
/// paleta, com os bits da cor em 1, para dois pontos.
#[inline(always)]
fn open8<const BPP: usize>(row: &mut Row, out: usize, pixels: u32, paint: u32) {
    for k in 0..4 {
        let pair = (pixels >> (8 * k) & 0xFF) as usize;
        let open = if BPP == 2 { PAIR2[pair] } else { PAIR4[pair] };
        put2(row, out + 2 * k, open & paint, max2);
    }
}

/// Metade dos 8 pontos de um bloco: os ímpares, que são os da tela principal.
fn halve(c: u32) -> u32 {
    c >> 4 & 0xF | c >> 8 & 0xF0 | c >> 12 & 0xF00 | c >> 16 & 0xF000
}

/// A rolagem própria de uma coluna, que os modos 2, 4 e 6 tiram do mapa do BG3.
#[inline(never)]
fn column_scroll(r: &Regs, s: &Source, n: usize, column: usize) -> (Option<usize>, Option<usize>) {
    let entry = |down: usize| {
        let x = 8 * (column - 1) + usize::from(r.h_scroll[2] & !7);
        let y = usize::from(r.v_scroll[2]) + down;
        let shift = if r.mode & 0x40 != 0 { 4 } else { 3 };
        let (tx, ty) = (x >> shift, y >> shift);
        let mut at = (usize::from(r.map[2] & 0xFC) << 8) + (ty & 31) * 32 + (tx & 31);
        let (wide, tall) = (r.map[2] & 1 != 0, r.map[2] & 2 != 0);
        if wide && tx & 32 != 0 {
            at += 0x400;
        }
        if tall && ty & 32 != 0 {
            at += if wide { 0x800 } else { 0x400 };
        }
        s.vram[at & 0x7FFF]
    };
    let on = |e: u16| (e & 0x2000 << n != 0).then_some(usize::from(e & 0x3FF));
    if r.mode & 7 == 4 {
        let e = entry(0);
        return if e & 0x8000 != 0 {
            (None, on(e))
        } else {
            (on(e), None)
        };
    }
    (on(entry(0)), on(entry(8)))
}

/// O fundo que gira e aumenta.
#[inline(never)]
fn mode7(r: &Regs, s: &Source, n: usize, z: [u16; 2], v: usize, row: &mut Row) {
    let [a, b, c, d, cx, cy, h, w] = r.m7.map(i32::from);
    // a distância até o centro tem 10 bits com sinal
    let clip = |v: i32| {
        if v & 0x2000 != 0 {
            v | !0x3FF
        } else {
            v & 0x3FF
        }
    };
    let y = if r.m7_flags & 2 != 0 { 255 - v } else { v } as i32;
    let (dx, dy) = (clip(h - cx), clip(w - cy));
    let start = |p: i32, q: i32, center: i32| {
        (p * dx & !63) + (q * dy & !63) + (q * y & !63) + (center << 8)
    };
    let (mut px, mut py) = (start(a, b, cx), start(c, d, cy));
    let (mut sx, mut sy) = (a, c);
    if r.m7_flags & 1 != 0 {
        (px, py) = (px + 255 * a, py + 255 * c);
        (sx, sy) = (-a, -c);
    }
    let outside = r.m7_flags >> 6;
    let layer = (n as u16 + 1) << 8 | math_of(r, n);
    for out in &mut row[PAD..PAD + W] {
        let (x, y) = (px >> 8, py >> 8);
        (px, py) = (px + sx, py + sy);
        let mut tile = usize::from(s.vram[((y >> 3 & 127) << 7 | x >> 3 & 127) as usize] & 0xFF);
        if outside >= 2 && (x | y) & !0x3FF != 0 {
            if outside == 2 {
                continue;
            }
            tile = 0;
        }
        let color = s.vram[tile << 6 | ((y & 7) << 3 | x & 7) as usize] >> 8;
        if n == 1 {
            // o modo 7 com prioridade: o bit 7 da cor escolhe o nível
            if color & 0x7F != 0 {
                *out = z[usize::from(color >> 7)] << 12 | layer | color & 0x7F;
            }
        } else if color != 0 {
            *out = z[0] << 12 | layer | color;
        }
    }
}

/// Os sprites da linha `y` da imagem (a primeira é a 0). Devolve se algum apareceu, e os bits de
/// $213E.
#[inline(never)]
fn sprites(r: &Regs, s: &Source, y: usize, row: &mut Row) -> (bool, u8) {
    let words = &s.objects.rows[y];
    if *words == [0; 4] {
        return (false, 0);
    }
    fill(row, 0);
    let mut overflow = 0;
    // os 32 primeiros da linha, pela ordem da memória a partir de `first`
    let mut found = [0u8; 32];
    let mut n = 0;
    let (word, bit) = (s.first / 32, s.first % 32);
    'all: for k in 0..5 {
        let w = (word + k) % 4;
        let mut bits = words[w];
        match k {
            0 => bits &= u32::MAX << bit,
            4 => bits &= !(u32::MAX << bit),
            _ => {}
        }
        while bits != 0 {
            if n == found.len() {
                overflow |= 0x40;
                break 'all;
            }
            found[n] = (32 * w) as u8 + bits.trailing_zeros() as u8;
            n += 1;
            bits &= bits - 1;
        }
    }
    // O console busca os pedaços do último para o primeiro, e para nos 34: quem falta são os da
    // frente. Nessa ordem, cada um cobre os que vieram antes.
    let base = usize::from(r.obj & 7) << 13;
    let gap = (usize::from(r.obj >> 3 & 3) + 1) << 12;
    let mut left = 34;
    for &k in found[..n].iter().rev() {
        let o = &s.objects.list[usize::from(k)];
        let (width, height) = (usize::from(o.width), 8 * usize::from(o.height));
        let mut line = (y as u8).wrapping_sub(o.y) as usize;
        if o.flags & 0x80 != 0 {
            line = height - 1 - line;
        }
        let palette = u16::from(o.flags >> 1 & 7);
        let layer = if palette >= 4 {
            OBJ | math_of(r, 4) >> 8
        } else {
            OBJ_PLAIN
        };
        let color = u32::from(
            OBJ_Z[usize::from(o.flags >> 4 & 3)] << 12 | layer << 8 | 0x80 | palette << 4 | 15,
        );
        let color = color | color << 16;
        let table = base + if o.flags & 1 != 0 { gap } else { 0 };
        let first = usize::from(o.tile);
        let down = (first & 0xF0) + 16 * (line / 8) & 0xF0;
        for c in 0..width {
            let x = i32::from(o.x) + 8 * c as i32;
            if x <= -8 || x >= W as i32 {
                continue;
            }
            if left == 0 {
                return (true, overflow | 0x80);
            }
            left -= 1;
            let flip = o.flags & 0x40 != 0;
            let column = if flip { width - 1 - c } else { c };
            let tile = down | first + column & 15;
            let at = table + 16 * tile + line % 8;
            let (mut low, mut high) = (s.vram[at & 0x7FFF], s.vram[at + 8 & 0x7FFF]);
            if flip {
                (low, high) = (mirror(low), mirror(high));
            }
            let pixels = chunk4(low, high);
            if pixels == 0 {
                continue;
            }
            let out = (x + PAD as i32) as usize;
            for k in 0..4 {
                let pair = (pixels >> (8 * k) & 0xFF) as usize;
                put2(row, out + 2 * k, PAIR4[pair] & color, over2);
            }
        }
    }
    (true, overflow)
}

// ---- cores

/// As quatro contas de cores: o bit 0 divide o resultado por dois e o bit 1 subtrai.
const HALF: u8 = 1;
const SUBTRACT: u8 = 2;

/// Soma ou subtrai cores de 15 bits, cada componente preso entre 0 e 31. São duas contas por vez,
/// uma em cada metade da palavra.
#[inline(always)]
fn blend<const OP: u8>(a: u32, b: u32) -> u32 {
    /// o bit de folga acima de cada componente, e o de baixo de cada um dos que têm vizinho
    const OVER: u32 = 0x8420_8420;
    const LOW: u32 = 0x0421_0421;
    if OP & SUBTRACT != 0 {
        let d = a.wrapping_add(OVER).wrapping_sub(b);
        let fits = d.wrapping_sub((a ^ b) & OVER) & OVER;
        let d = d.wrapping_sub(fits) & fits - (fits >> 5);
        if OP & HALF != 0 {
            d >> 1 & 0x3DEF_3DEF
        } else {
            d
        }
    } else if OP & HALF != 0 {
        // a média: o que os dois têm em comum mais a metade do que é de um só
        (a & b) + ((a ^ b) >> 1 & 0x3DEF_3DEF)
    } else {
        let sum = a + b;
        let over = sum - ((a ^ b) & LOW) & OVER;
        sum - over | over - (over >> 5)
    }
}

/// A cor direta dos modos 3, 4 e 7, sem passar pela paleta.
fn direct(index: u16) -> u32 {
    let c = u32::from(index);
    (c & 7) << 2 | (c >> 3 & 7) << 7 | (c >> 6 & 3) << 13
}

/// Da tela principal (e da secundária) para as cores.
#[inline(never)]
fn finish(r: &Regs, s: &Source, t: &Target, out: &mut [u16; W]) {
    let (bits, logic) = window_of(r, 5);
    let cuts = Cuts::new(r, bits, logic);
    let applies = |rule: u8, inside: bool| match rule & 3 {
        0 => false,
        1 => !inside,
        2 => inside,
        _ => true,
    };
    for (a, b, inside) in cuts.spans() {
        let black = applies(r.math >> 6, inside);
        let plain = applies(r.math >> 4, inside) || r.math_on & 0x3F == 0;
        if plain && black {
            out[a..b].fill(0);
            continue;
        }
        let colors = Colors {
            cgram: s.cgram,
            direct: r.math & 1 != 0 && matches!(r.mode & 7, 3 | 4 | 7),
            black,
            fixed: u32::from(r.fixed) * 0x1_0001,
        };
        let mix = match (plain, t.sub_on, r.math_on >> 6) {
            (true, ..) => each2::<PLAIN>,
            // sem a cor da principal a conta não é dividida
            (_, false, 0) => each2::<0>,
            (_, false, 1) if black => each2::<0>,
            (_, false, 1) => each2::<HALF>,
            (_, false, 3) if !black => each2::<{ SUBTRACT | HALF }>,
            (_, false, _) => each2::<SUBTRACT>,
            (_, true, 0) => each2::<SUB>,
            (_, true, 1) if black => each2::<SUB>,
            (_, true, 1) => each2::<{ SUB | HALF }>,
            (_, true, 3) if !black => each2::<{ SUB | SUBTRACT | HALF }>,
            (_, true, _) => each2::<{ SUB | SUBTRACT }>,
        };
        mix(&colors, out, (a, b), t);
    }
    let bright = u32::from(r.display & 15);
    if bright < 15 {
        for o in out.as_chunks_mut::<2>().0 {
            *o = halves(dim(word(o), bright));
        }
    }
}

/// O brilho de dois pontos: cada componente vezes `bright` sobre 15, sem o resto.
#[inline(always)]
fn dim(c: u32, bright: u32) -> u32 {
    const LOW: u32 = 0x001F_001F;
    // bright / 15 com 9 bits de fração, para cima
    let k = (bright * 512).div_ceil(15);
    (c & LOW) * k >> 9 & LOW
        | (c >> 5 & LOW) * k >> 4 & LOW << 5
        | (c >> 10 & LOW) * k << 1 & LOW << 10
}

/// O que a cor de um trecho da linha precisa saber.
struct Colors<'a> {
    cgram: &'a [u16; 256],
    /// o BG1 leva a cor no próprio ponto, sem passar pela paleta
    direct: bool,
    /// a principal entra na conta como preto
    black: bool,
    /// a cor fixa, duas vezes
    fixed: u32,
}

impl Colors<'_> {
    /// As cores de dois pontos.
    #[inline(always)]
    fn two(&self, p: u32) -> u32 {
        let one = |p: u32| u32::from(self.cgram[(p & 0xFF) as usize]);
        one(p) | one(p >> 16) << 16
    }

    /// As cores de dois pontos da tela principal.
    #[inline(always)]
    fn main(&self, p: u32) -> u32 {
        if self.direct {
            let one = |p: u32| {
                if p >> 8 & 7 == 1 {
                    direct(p as u16 & 0xFF)
                } else {
                    u32::from(self.cgram[(p & 0xFF) as usize])
                }
            };
            return one(p) | one(p >> 16) << 16;
        }
        self.two(p)
    }
}

/// junto com [`HALF`] e [`SUBTRACT`]: a conta é com a tela secundária
const SUB: u8 = 4;
/// nenhuma conta
const PLAIN: u8 = 8;

/// As cores do trecho de `a` até `b`, de dois em dois pontos, com a conta `OP`.
#[inline(never)]
fn each2<const OP: u8>(c: &Colors, out: &mut [u16; W], (a, b): (usize, usize), t: &Target) {
    let len = b - a;
    let main = t.main[PAD + a..=PAD + b].as_ptr().cast::<u32>();
    let sub = t.sub[PAD + a..=PAD + b].as_ptr().cast::<u32>();
    let mut last = [0u16; 2];
    let to = out[a..b].as_mut_ptr().cast::<u32>();
    // o último par de um trecho ímpar sai num canto à parte, e só metade dele vale
    let parts = [
        (to, 0..len / 2),
        (last.as_mut_ptr().cast::<u32>(), len / 2..len.div_ceil(2)),
    ];
    for (to, pairs) in parts {
        let first = pairs.start;
        for k in pairs {
            // SAFETY: os pares de `main` e `sub` acabam no máximo um ponto depois de `b`, e o
            // recorte acima conferiu que ele existe. Na saída, a primeira parte fica em `len / 2`
            // pares de `out[a..b]`, e a segunda tem um par só, em `last`.
            unsafe {
                let p = main.add(k).read_unaligned();
                let q = sub.add(k).read_unaligned();
                to.add(k - first).write_unaligned(color2::<OP>(c, p, q));
            }
        }
    }
    if len & 1 != 0 {
        out[b - 1] = last[0];
    }
}

/// A cor de dois pontos. Onde a secundária não tem nada vale a cor fixa, e aí a soma não é
/// dividida.
#[inline(always)]
fn color2<const OP: u8>(c: &Colors, p: u32, q: u32) -> u32 {
    const ALL: u32 = (MATH as u32) << 16 | MATH as u32;
    if OP == PLAIN {
        return c.main(p);
    }
    let color = if c.black { 0 } else { c.main(p) };
    let on = p & ALL;
    if on == 0 {
        return color;
    }
    let fixed = || {
        if OP & SUBTRACT != 0 && OP & (SUB | HALF) == HALF {
            blend::<{ SUBTRACT | HALF }>(color, c.fixed)
        } else if OP & SUBTRACT != 0 {
            blend::<SUBTRACT>(color, c.fixed)
        } else if OP & (SUB | HALF) == HALF {
            blend::<HALF>(color, c.fixed)
        } else {
            blend::<0>(color, c.fixed)
        }
    };
    let mixed = if OP & SUB == 0 || q == 0 {
        fixed()
    } else {
        let other = c.two(q);
        let mixed = match OP & (SUBTRACT | HALF) {
            0 => blend::<0>(color, other),
            HALF => blend::<HALF>(color, other),
            SUBTRACT => blend::<SUBTRACT>(color, other),
            _ => blend::<{ SUBTRACT | HALF }>(color, other),
        };
        let full = lanes(q);
        if full == u32::MAX {
            mixed
        } else {
            mixed & full | fixed() & !full
        }
    };
    // só os pontos marcados entram na conta
    if on == ALL {
        mixed
    } else {
        let mask = (on >> 11) * 0xFFFF;
        mixed & mask | color & !mask
    }
}

/// Todos os bits em 1 na metade que tem um ponto.
#[inline(always)]
fn lanes(q: u32) -> u32 {
    let low = if q & 0xFFFF != 0 { 0xFFFF } else { 0 };
    let high = if q >> 16 != 0 { 0xFFFF_0000 } else { 0 };
    low | high
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    /// a conta de cores componente a componente, para conferir a de uma vez só
    fn slow(a: u32, b: u32, subtract: bool, half: bool) -> u32 {
        [0, 5, 10].iter().fold(0, |c, &at| {
            let (x, y) = ((a >> at & 31) as i32, (b >> at & 31) as i32);
            let v = if subtract { (x - y).max(0) } else { x + y };
            let v = if half { v >> 1 } else { v };
            c | (v.min(31) as u32) << at
        })
    }

    #[test]
    fn blends_like_one_component_at_a_time() {
        let mut n = 1u32;
        for _ in 0..20_000 {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let (a, b) = (n >> 2 & 0x7FFF, n >> 17);
            let b = b & 0x7FFF;
            // a segunda conta tem os mesmos números ao contrário
            let (two, other) = (a | b << 16, b | a << 16);
            let got = [
                blend::<0>(two, other),
                blend::<HALF>(two, other),
                blend::<SUBTRACT>(two, other),
                blend::<{ SUBTRACT | HALF }>(two, other),
            ];
            for (op, got) in got.into_iter().enumerate() {
                let (subtract, half) = (op & 2 != 0, op & 1 != 0);
                let want = slow(a, b, subtract, half) | slow(b, a, subtract, half) << 16;
                assert_eq!(got, want, "{a:04x} {b:04x} {subtract} {half}");
            }
        }
    }

    #[test]
    fn dims_like_a_division() {
        for bright in 0..15 {
            for v in 0..32 {
                let w = v * bright / 15;
                let want = (w | w << 5 | w << 10) * 0x1_0001;
                assert_eq!(dim((v | v << 5 | v << 10) * 0x1_0001, bright), want);
            }
        }
    }

    #[test]
    fn windows_cut_where_the_console_cuts() {
        let mut r = Regs::OFF;
        let mut n = 7u32;
        let mut next = || {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (n >> 24) as u8
        };
        for _ in 0..2000 {
            r.edges = [next(), next(), next(), next()];
            let (bits, logic) = (next() & 15, next() & 3);
            let cuts = Cuts::new(&r, bits, logic);
            let mut got = [false; W];
            for (a, b, inside) in cuts.spans() {
                got[a..b].fill(inside);
            }
            for (x, &got) in got.iter().enumerate() {
                let x = x as u8;
                let a = (r.edges[0] <= x && x <= r.edges[1]) != (bits & 1 != 0);
                let b = (r.edges[2] <= x && x <= r.edges[3]) != (bits & 4 != 0);
                let want = match (bits & 2 != 0, bits & 8 != 0) {
                    (false, false) => false,
                    (true, false) => a,
                    (false, true) => b,
                    _ => [a | b, a & b, a ^ b, a == b][usize::from(logic)],
                };
                assert_eq!(got, want, "{:?} {bits:x} {logic} {x}", r.edges);
            }
        }
    }

    #[test]
    fn opens_tile_bytes_into_pixels() {
        // planos 0 e 1 na primeira palavra, 2 e 3 na segunda; o ponto da esquerda é o bit 7
        let c = chunk4(0x0180, 0x8001);
        assert_eq!(c & 15, 0b1001);
        assert_eq!(c >> 28, 0b0110);
        assert_eq!(chunk2(mirror(0x0180)), chunk2(0x8001));
        assert_eq!(max2(0x0005_0001, 0x0003_0002), 0x0005_0002);
        assert_eq!(over2(0x0005_0001, 0x0003_0000), 0x0003_0001);
    }
}
