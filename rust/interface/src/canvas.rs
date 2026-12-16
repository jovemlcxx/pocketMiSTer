//! Framebuffer do frontend (320x240, um índice da paleta de 256 cores por pixel) e as primitivas
//! de desenho: retângulo, texto na fonte 8x8 (também na vertical), escurecer e a imagem do NES.

use crate::theme;
use font8x8::legacy::BASIC_LEGACY;

pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 240;
/// colunas de texto na fonte 8x8
pub const COLS: usize = WIDTH / 8;

pub struct Canvas {
    pub px: [[u8; WIDTH]; HEIGHT],
    /// cor RGB de cada índice (0-63 NES, 64-95 tema, 96-255 papel de parede)
    pub palette: [[u8; 3]; 256],
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas {
            px: [[theme::BLACK; WIDTH]; HEIGHT],
            palette: theme::default_palette(),
        }
    }
}

/// Glifo 8x8 de um caractere. Acentos do português viram a letra sem acento (a fonte é ASCII);
/// o resto fora do ASCII vira '?'.
fn glyph(c: char) -> &'static [u8; 8] {
    let base = match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'A',
        'é' | 'ê' | 'è' => 'e',
        'É' | 'Ê' | 'È' => 'E',
        'í' | 'ì' | 'î' => 'i',
        'Í' | 'Ì' | 'Î' => 'I',
        'ó' | 'ô' | 'õ' | 'ò' | 'ö' => 'o',
        'Ó' | 'Ô' | 'Õ' | 'Ò' | 'Ö' => 'O',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
        'ç' => 'c',
        'Ç' => 'C',
        c if c.is_ascii() => c,
        _ => '?',
    };
    &BASIC_LEGACY[base as usize]
}

/// Escreve `s` num quadro do NES (`cor` é uma das 64 do console), para o que vai por cima do
/// jogo pelo caminho dele.
pub fn game_text<P: Copy>(fb: &mut [[P; 256]], x: usize, y: usize, s: &str, color: P) {
    for (i, c) in s.chars().enumerate() {
        let x = x + 8 * i;
        if x + 8 > 256 {
            break;
        }
        for (row, bits) in fb.iter_mut().skip(y).zip(glyph(c)) {
            for (dx, p) in row[x..x + 8].iter_mut().enumerate() {
                if bits & (1 << dx) != 0 {
                    *p = color;
                }
            }
        }
    }
}

/// Botões do controle desenhados na legenda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    A,
    B,
    X,
    Y,
    L,
    R,
    Select,
    Start,
    /// direcional (cruz)
    Dpad,
}

/// Altura dos botões desenhados (o texto da legenda fica alinhado no meio).
pub const BUTTON_SIZE: usize = 11;

/// Fonte 3x5 para escrever dentro das pílulas de Select e Start (só as letras usadas).
fn mini_glyph(c: char) -> [u8; 5] {
    match c {
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'S' => [0b011, 0b100, 0b010, 0b001, 0b110],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        _ => [0; 5],
    }
}

/// Largura em pixels de um botão desenhado.
pub fn button_width(b: Button) -> usize {
    match b {
        Button::A | Button::B | Button::X | Button::Y => BUTTON_SIZE,
        Button::L | Button::R => 15,
        Button::Select | Button::Start => 15,
        Button::Dpad => BUTTON_SIZE,
    }
}

impl Canvas {
    pub fn clear(&mut self, color: u8) {
        for l in self.px.iter_mut() {
            l.fill(color);
        }
    }

    /// Retângulo cheio, cortado nas bordas da tela.
    pub fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, color: u8) {
        for l in self.px.iter_mut().skip(y).take(h) {
            for p in l.iter_mut().skip(x).take(w) {
                *p = color;
            }
        }
    }

    /// Texto a partir do pixel (x, y), sem fundo; para na borda direita. Devolve a largura em pixels.
    pub fn text(&mut self, x: usize, y: usize, s: &str, color: u8) -> usize {
        let mut cx = x;
        for c in s.chars() {
            if cx + 8 > WIDTH {
                break;
            }
            for (dy, bits) in glyph(c).iter().enumerate() {
                if let Some(row) = self.px.get_mut(y + dy) {
                    for dx in 0..8 {
                        if bits & (1 << dx) != 0 {
                            row[cx + dx] = color;
                        }
                    }
                }
            }
            cx += 8;
        }
        cx - x
    }

    /// Texto na vertical, de baixo para cima (girado 270 graus), começando em (x, y_base) e subindo.
    pub fn text_vertical(&mut self, x: usize, y_base: usize, s: &str, color: u8) {
        let mut base = y_base;
        for c in s.chars() {
            if base < 8 {
                break;
            }
            for (dy, bits) in glyph(c).iter().enumerate() {
                for dx in 0..8 {
                    if bits & (1 << dx) != 0
                        && let Some(row) = self.px.get_mut(base - dx)
                        && let Some(p) = row.get_mut(x + dy)
                    {
                        *p = color;
                    }
                }
            }
            base -= 8;
        }
    }

    /// Texto alinhado à direita terminando em `x_fim`.
    pub fn text_right(&mut self, x_end: usize, y: usize, s: &str, color: u8) {
        let w = s.chars().count() * 8;
        self.text(x_end.saturating_sub(w), y, s, color);
    }

    /// Texto que cabe em `max` caracteres: corta e põe "..." no fim.
    pub fn text_clipped(&mut self, x: usize, y: usize, s: &str, max: usize, color: u8) {
        if s.chars().count() <= max {
            self.text(x, y, s, color);
        } else {
            let end = s
                .char_indices()
                .nth(max.saturating_sub(3))
                .map_or(s.len(), |(i, _)| i);
            let w = self.text(x, y, &s[..end], color);
            self.text(x + w, y, "...", color);
        }
    }

    /// Desenha um botão do controle com o canto de cima à esquerda em (x, y): `cor` no corpo e
    /// `letra` na marcação. Devolve a largura.
    pub fn button(&mut self, x: usize, y: usize, b: Button, color: u8, letter: u8) -> usize {
        let w = button_width(b);
        match b {
            Button::A | Button::B | Button::X | Button::Y => {
                // círculo de 11 pixels
                for dy in 0..BUTTON_SIZE {
                    for dx in 0..BUTTON_SIZE {
                        let (cx, cy) = (dx as i32 * 2 - 10, dy as i32 * 2 - 10);
                        if cx * cx + cy * cy <= 121 {
                            self.pixel(x + dx, y + dy, color);
                        }
                    }
                }
                let c = match b {
                    Button::A => "A",
                    Button::B => "B",
                    Button::X => "X",
                    _ => "Y",
                };
                self.text(x + 2, y + 2, c, letter);
            }
            Button::L | Button::R => {
                // botão de ombro: retângulo com os cantos de cima arredondados
                let h = 9;
                let top = y + 1;
                self.rect(x + 2, top, w - 4, 1, color);
                self.rect(x + 1, top + 1, w - 2, 1, color);
                self.rect(x, top + 2, w, h - 2, color);
                self.text(
                    x + 4,
                    top + 1,
                    if b == Button::L { "L" } else { "R" },
                    letter,
                );
            }
            Button::Dpad => {
                // cruz de 11 pixels com o miolo marcado
                self.rect(x, y + 4, BUTTON_SIZE, 3, color);
                self.rect(x + 4, y, 3, BUTTON_SIZE, color);
                self.pixel(x + 5, y + 5, letter);
            }
            Button::Select | Button::Start => {
                // pílula com "SEL"/"STA" na fonte 3x5
                let top = y + 2;
                self.rect(x + 1, top, w - 2, 7, color);
                self.rect(x, top + 1, w, 5, color);
                let txt = if b == Button::Select { "SEL" } else { "STA" };
                for (i, c) in txt.chars().enumerate() {
                    for (dy, bits) in mini_glyph(c).iter().enumerate() {
                        for dx in 0..3 {
                            if bits & (0b100 >> dx) != 0 {
                                self.pixel(x + 2 + i * 4 + dx, top + 1 + dy, letter);
                            }
                        }
                    }
                }
            }
        }
        w
    }

    fn pixel(&mut self, x: usize, y: usize, color: u8) {
        if let Some(p) = self.px.get_mut(y).and_then(|l| l.get_mut(x)) {
            *p = color;
        }
    }

    /// Escurece uma região em xadrez (o fundo continua visível atrás do menu).
    pub fn darken(&mut self, x: usize, y: usize, w: usize, h: usize) {
        for (j, l) in self.px.iter_mut().enumerate().skip(y).take(h) {
            for (i, p) in l.iter_mut().enumerate().skip(x).take(w) {
                if (i + j) % 2 == 0 {
                    *p = theme::BLACK;
                }
            }
        }
    }

    /// O quadro do SNES (15 bits por ponto) na tela 4:3 toda, com as 64 cores do NES trocadas por
    /// 4 níveis de cada componente: é o fundo escurecido do menu do jogo.
    pub fn snes_image(&mut self, px: &[[u16; 256]]) {
        for (k, c) in self.palette[..64].iter_mut().enumerate() {
            *c = [k, k >> 2, k >> 4].map(|v| (v & 3) as u8 * 85);
        }
        let top = (HEIGHT - px.len().min(HEIGHT)) / 2;
        self.px[..top].fill([0; WIDTH]);
        self.px[top + px.len()..].fill([0; WIDTH]);
        for (l, src) in self.px[top..].iter_mut().zip(px) {
            for (x, d) in l.iter_mut().enumerate() {
                let c = src[x * 256 / WIDTH];
                *d = (c >> 3 & 3 | c >> 6 & 0xC | c >> 9 & 0x30) as u8;
            }
        }
    }

    /// A imagem do NES (256x240, índices 0-63) na tela inteira, que é 4:3.
    pub fn nes_image(&mut self, fb: &[[u8; 256]; 240]) {
        for (l, src) in self.px.iter_mut().zip(fb.iter()) {
            for (x, d) in l.iter_mut().enumerate() {
                *d = src[x * 256 / WIDTH] & 0x3F;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snes_image_fills_the_4x3_screen() {
        let mut t = Canvas::default();
        let mut px = [[0u16; 256]; 224];
        px[0][0] = 31;
        px[223][255] = 31 << 10;
        t.snes_image(&px);
        let color = |y: usize, x: usize| t.palette[usize::from(t.px[y][x])];
        assert_eq!(color(8, 0), [255, 0, 0]);
        assert_eq!(color(231, 319), [0, 0, 255]);
        assert_eq!((color(0, 0), color(239, 319)), ([0; 3], [0; 3]));
    }

    #[test]
    fn nes_image_fills_the_4x3_screen() {
        let fb = [core::array::from_fn(|x| (x / 4) as u8); 240];
        let mut t = Canvas::default();
        t.nes_image(&fb);
        let line = &t.px[0];
        assert_eq!((line[0], line[WIDTH - 1]), (0, 63));
        // todas as cores, em ordem
        assert!(line.windows(2).all(|w| w[1] - w[0] <= 1));
    }

    #[test]
    fn vertical_text_goes_up() {
        let mut t = Canvas::default();
        t.text_vertical(10, 100, "I", theme::BAR);
        // o "I" deitado ocupa colunas 10-17 e linhas 93-100
        let pintados = (0..HEIGHT)
            .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
            .filter(|&(x, y)| t.px[y][x] == theme::BAR);
        for (x, y) in pintados {
            assert!(
                (10..18).contains(&x) && (93..=100).contains(&y),
                "({x},{y})"
            );
        }
    }
}
