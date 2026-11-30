//! Menu de jogos: a lista do cartão SD ou do pacote gravado na flash, desenhada com fonte 8x8
//! numa imagem do mesmo formato da do NES (32 colunas x 30 linhas de texto). Cima/baixo escolhe,
//! A ou Start carrega. Por enquanto simples; o frontend no estilo do MiSTer é o item 12 do mapa.

use font8x8::legacy::BASIC_LEGACY;
use nes_core::ppu::{H, W};

/// cores (índices da paleta do NES)
const BG: u8 = 0x0F;
const TEXT: u8 = 0x30;
const TITLE: u8 = 0x2C;
const BAR: u8 = 0x12;
const DIM: u8 = 0x00;

pub const ROWS: usize = H / 8;
pub const COLS: usize = W / 8;
/// linhas de texto para a lista (fora título e rodapé)
pub const LIST_ROWS: usize = ROWS - 6;

pub fn clear(fb: &mut [[u8; W]; H]) {
    for row in fb.iter_mut() {
        row.fill(BG);
    }
}

/// Escreve `s` a partir da coluna `col` da linha de texto `row` (fora do ASCII vira '?').
pub fn text(fb: &mut [[u8; W]; H], col: usize, row: usize, s: &str, fg: u8, bg: u8) {
    for (i, ch) in s.chars().enumerate() {
        let c = col + i;
        if c >= COLS || row >= ROWS {
            break;
        }
        let glyph = BASIC_LEGACY[if ch.is_ascii() {
            ch as usize
        } else {
            b'?' as usize
        }];
        for (y, bits) in glyph.iter().enumerate() {
            for x in 0..8 {
                fb[row * 8 + y][c * 8 + x] = if bits & (1 << x) != 0 { fg } else { bg };
            }
        }
    }
}

/// Tela de aviso: o título e as linhas dadas, com uma linha em branco entre elas.
pub fn message(fb: &mut [[u8; W]; H], lines: &[&str]) {
    clear(fb);
    text(fb, 1, 1, "pocketMiSTer", TITLE, BG);
    for (k, line) in lines.iter().enumerate() {
        text(fb, 1, 3 + 2 * k, line, TEXT, BG);
    }
}

/// Uma linha de texto montada com `write!`, para os avisos que levam número. O que passa da
/// largura da tela é cortado.
pub struct Line {
    buf: [u8; COLS],
    len: usize,
}

impl Line {
    pub const fn new() -> Self {
        Line {
            buf: [0; COLS],
            len: 0,
        }
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl core::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &b in s.as_bytes() {
            if self.len < COLS && b.is_ascii() {
                self.buf[self.len] = b;
                self.len += 1;
            }
        }
        Ok(())
    }
}

/// Desenha a lista com o item `sel` marcado; `top` é o primeiro item visível. `source` diz de
/// onde os jogos vêm.
pub fn draw(fb: &mut [[u8; W]; H], source: &str, names: &[&str], sel: usize, top: usize) {
    clear(fb);
    text(fb, 1, 1, "pocketMiSTer", TITLE, BG);
    text(fb, 1, 2, source, DIM, BG);
    for (k, name) in names.iter().enumerate().skip(top).take(LIST_ROWS) {
        let row = 4 + k - top;
        let bg = if k == sel { BAR } else { BG };
        if k == sel {
            for line in &mut fb[row * 8..row * 8 + 8] {
                line.fill(BAR);
            }
        }
        let shown: &str = if name.len() > COLS - 2 {
            &name[..name.floor_char_boundary(COLS - 2)]
        } else {
            name
        };
        text(fb, 1, row, shown, TEXT, bg);
    }
    text(fb, 1, ROWS - 1, "A/START: jogar  SEL+START: menu", DIM, BG);
}
