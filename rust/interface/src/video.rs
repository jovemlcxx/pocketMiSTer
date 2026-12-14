//! Modos de saída de vídeo e o enquadramento do aplicativo neles.
//!
//! O aplicativo (frontend e jogo) é sempre uma imagem 4:3 de 320x240. Em qualquer modo ele fica
//! cravado no centro, ampliado pela maior escala inteira que cabe, e o resto da tela é preto: em
//! telas mais largas que 4:3 sobram bordas nas laterais; quando a escala inteira não enche a
//! altura (800x600), sobra uma moldura em volta.
//!
//! O vídeo sai pelo PIO a 10 bits TMDS por pixel, com um bit por ciclo: o relógio do sistema é 10
//! vezes o pixel clock. Isso limita os modos ao que a RP2350 aguenta (até uns 400 MHz); 720p
//! (742,5 MHz) fica de fora nesta placa, que liga o HDMI em pinos que o HSTX não alcança.

use crate::canvas::{HEIGHT, WIDTH};

/// Tempos de um modo (pontos e linhas ativos, bordas e sincronismo), como nas tabelas VESA/CEA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub name: &'static str,
    /// proporção da tela, para mostrar no menu
    pub aspect: &'static str,
    pub h_active: u16,
    pub h_front: u16,
    pub h_sync: u16,
    pub h_back: u16,
    pub v_active: u16,
    pub v_front: u16,
    pub v_sync: u16,
    pub v_back: u16,
    /// pixel clock em kHz
    pub pixel_khz: u32,
    /// sincronismos em nível baixo (polaridade negativa)
    pub negative_sync: bool,
}

impl Mode {
    pub fn h_total(&self) -> u32 {
        u32::from(self.h_active + self.h_front + self.h_sync + self.h_back)
    }
    pub fn v_total(&self) -> u32 {
        u32::from(self.v_active + self.v_front + self.v_sync + self.v_back)
    }
    /// relógio do sistema necessário (10 x pixel clock), em MHz
    pub fn clock_mhz(&self) -> u32 {
        self.pixel_khz * 10 / 1000
    }
    /// quadros por segundo resultantes (x100, para mostrar "60.00")
    pub fn hz_x100(&self) -> u32 {
        (u64::from(self.pixel_khz) * 100_000
            / (u64::from(self.h_total()) * u64::from(self.v_total()))) as u32
    }
}

/// Modos de saída, do mais seguro ao mais exigente para a placa.
pub const MODES: [Mode; 4] = [
    // VESA 640x480@60: o padrão que qualquer TV e monitor aceita
    Mode {
        name: "640x480",
        aspect: "4:3",
        h_active: 640,
        h_front: 16,
        h_sync: 96,
        h_back: 48,
        v_active: 480,
        v_front: 10,
        v_sync: 2,
        v_back: 33,
        pixel_khz: 25_200,
        negative_sync: true,
    },
    // 800x480@60: as telinhas de 5 e 7 polegadas (5:3)
    Mode {
        name: "800x480",
        aspect: "5:3",
        h_active: 800,
        h_front: 40,
        h_sync: 48,
        h_back: 88,
        v_active: 480,
        v_front: 13,
        v_sync: 3,
        v_back: 32,
        pixel_khz: 30_900,
        negative_sync: true,
    },
    // 848x480@60 (VESA CVT): 16:9 com 480 linhas, para TVs widescreen
    Mode {
        name: "848x480",
        aspect: "16:9",
        h_active: 848,
        h_front: 16,
        h_sync: 112,
        h_back: 112,
        v_active: 480,
        v_front: 6,
        v_sync: 8,
        v_back: 23,
        pixel_khz: 33_750,
        negative_sync: false,
    },
    // VESA 800x600@60: 4:3 maior, para monitores (precisa de 400 MHz)
    Mode {
        name: "800x600",
        aspect: "4:3",
        h_active: 800,
        h_front: 40,
        h_sync: 128,
        h_back: 88,
        v_active: 600,
        v_front: 1,
        v_sync: 4,
        v_back: 23,
        pixel_khz: 40_000,
        negative_sync: false,
    },
];

/// Onde o aplicativo 4:3 entra na saída: escala inteira e canto de cima à esquerda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub scale: u16,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

/// Maior escala inteira em que o aplicativo cabe, centrado.
pub fn frame(m: &Mode) -> Frame {
    let scale = (m.h_active / WIDTH as u16)
        .min(m.v_active / HEIGHT as u16)
        .max(1);
    let (width, height) = (WIDTH as u16 * scale, HEIGHT as u16 * scale);
    Frame {
        scale,
        x: (m.h_active - width) / 2,
        y: (m.v_active - height) / 2,
        width,
        height,
    }
}

/// Formato do monitor que recebe o 640x480. Muitos monitores largos esticam essa imagem para a
/// largura toda; para o aplicativo continuar 4:3 na tela, ele sai apertado na horizontal, no meio
/// da linha e com faixas pretas dos lados, e o monitor o estica de volta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Monitor {
    /// 4:3, ou um monitor que já mantém o 4:3: o aplicativo ocupa a linha inteira
    Standard,
    /// 16:9
    Wide,
    /// 21:9 (ultrawide)
    Ultrawide,
}

impl Monitor {
    pub const ALL: [Monitor; 3] = [Monitor::Standard, Monitor::Wide, Monitor::Ultrawide];

    pub fn name(self) -> &'static str {
        match self {
            Monitor::Standard => "4:3",
            Monitor::Wide => "16:9",
            Monitor::Ultrawide => "21:9",
        }
    }

    /// Pontos de uma linha de `h_active` que o aplicativo ocupa: a largura 4:3 dividida pela
    /// proporção do monitor (16:9 dá 3/4 da linha; 21:9, que é 64:27, dá 9/16).
    pub fn width(self, h_active: usize) -> usize {
        match self {
            Monitor::Standard => h_active,
            Monitor::Wide => h_active * 3 / 4,
            Monitor::Ultrawide => h_active * 9 / 16,
        }
    }
}

/// Colunas da imagem do NES.
pub const NES_W: usize = 256;

/// Pontos de imagem por linha que a placa manda: os 640 do padrão e, no overclock, 960, porque
/// com mais relógio cabem mais pontos no mesmo tempo de linha. O monitor estica os dois para a
/// mesma largura, e com 960 cada coluna do jogo ganha mais pontos do sinal.
pub const fn h_active(overclock: bool) -> usize {
    if overclock { 960 } else { 640 }
}

/// A largura do jogo com pixel perfeito: o múltiplo de 256 mais perto do 4:3 de `m`, se a imagem
/// não ficar mais que 20% estreita nem 7% larga. `None`: não há (21:9 com 640 pontos).
pub fn pixel_width(m: Monitor, h_active: usize) -> Option<usize> {
    let width = m.width(h_active);
    let exact = ((width + NES_W / 2) / NES_W).min(h_active / NES_W) * NES_W;
    (5 * exact >= 4 * width && 100 * exact <= 107 * width).then_some(exact)
}

/// Largura, em pontos de uma linha de `h_active`, da imagem do jogo: a mesma dos menus ou, com
/// pixel perfeito e havendo uma, a de [`pixel_width`], em que toda coluna sai igual.
pub fn game_width(m: Monitor, pixel_perfect: bool, h_active: usize) -> usize {
    pixel_width(m, h_active)
        .filter(|_| pixel_perfect)
        .unwrap_or(m.width(h_active))
}

/// De `view` colunas espalhadas por `width` pontos da linha, a que o ponto `x` mostra.
pub fn column(x: usize, width: usize, view: usize) -> usize {
    x * view / width
}

/// Os níveis das scanlines: quanto a linha ímpar escurece. Em 0% elas não existem, em 100% a
/// linha é preta.
pub const SCANLINES: [&str; 101] = [
    "0%", "1%", "2%", "3%", "4%", "5%", "6%", "7%", "8%", "9%", "10%", "11%", "12%", "13%", "14%",
    "15%", "16%", "17%", "18%", "19%", "20%", "21%", "22%", "23%", "24%", "25%", "26%", "27%",
    "28%", "29%", "30%", "31%", "32%", "33%", "34%", "35%", "36%", "37%", "38%", "39%", "40%",
    "41%", "42%", "43%", "44%", "45%", "46%", "47%", "48%", "49%", "50%", "51%", "52%", "53%",
    "54%", "55%", "56%", "57%", "58%", "59%", "60%", "61%", "62%", "63%", "64%", "65%", "66%",
    "67%", "68%", "69%", "70%", "71%", "72%", "73%", "74%", "75%", "76%", "77%", "78%", "79%",
    "80%", "81%", "82%", "83%", "84%", "85%", "86%", "87%", "88%", "89%", "90%", "91%", "92%",
    "93%", "94%", "95%", "96%", "97%", "98%", "99%", "100%",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// pixel perfeito: todas as colunas do jogo com a mesma largura. Em 4:3 elas diferem em um
    /// ponto no máximo, e a imagem ocupa o mesmo que os menus
    #[test]
    fn game_columns() {
        // a largura da coluna mais estreita e a da mais larga
        let widths = |width: usize| {
            let mut n = [0usize; NES_W];
            for x in 0..width {
                n[column(x, width, NES_W)] += 1;
            }
            (n.iter().min().copied(), n.iter().max().copied())
        };
        assert_eq!(game_width(Monitor::Standard, false, 640), 640);
        assert_eq!(widths(640), (Some(2), Some(3)));
        // com pixel perfeito toda coluna tem a mesma largura, em pontos inteiros
        for (overclock, m, exact) in [
            (false, Monitor::Standard, Some(512)),
            (false, Monitor::Wide, Some(512)),
            (false, Monitor::Ultrawide, None),
            (true, Monitor::Standard, Some(768)),
            (true, Monitor::Wide, Some(768)),
            (true, Monitor::Ultrawide, Some(512)),
        ] {
            let h = h_active(overclock);
            assert_eq!(pixel_width(m, h), exact, "{} {h}", m.name());
            assert_eq!(game_width(m, false, h), m.width(h));
            let width = game_width(m, true, h);
            assert_eq!(width, exact.unwrap_or(m.width(h)));
            if exact.is_some() {
                let (lo, hi) = widths(width);
                assert_eq!((lo, hi), (Some(width / NES_W), Some(width / NES_W)));
            }
        }
    }

    #[test]
    fn stretched_back_to_4x3() {
        // largura / 640 x proporção do monitor = 4/3
        for (m, num, den) in [
            (Monitor::Standard, 4, 3),
            (Monitor::Wide, 16, 9),
            (Monitor::Ultrawide, 64, 27),
        ] {
            assert_eq!(m.width(640) * num * 3, 640 * den * 4, "{}", m.name());
        }
    }

    #[test]
    fn sixty_hz_and_clock() {
        for m in &MODES {
            let hz = m.hz_x100();
            assert!((5950..=6050).contains(&hz), "{}: {hz}", m.name);
            assert!(m.clock_mhz() <= 400, "{}", m.name);
        }
        assert_eq!(MODES[0].clock_mhz(), 252);
    }

    #[test]
    fn always_4x3_centered() {
        for m in &MODES {
            let f = frame(m);
            // 4:3 exato
            assert_eq!(
                u32::from(f.width) * 3,
                u32::from(f.height) * 4,
                "{}",
                m.name
            );
            // centrado: as bordas dos dois lados são iguais
            assert_eq!(f.x * 2 + f.width, m.h_active, "{}", m.name);
            assert_eq!(f.y * 2 + f.height, m.v_active, "{}", m.name);
        }
        // 16:9 com 480 linhas: 640x480 no meio e 104 pixels pretos de cada lado
        assert_eq!(
            frame(&MODES[2]),
            Frame {
                scale: 2,
                x: 104,
                y: 0,
                width: 640,
                height: 480
            }
        );
    }
}
