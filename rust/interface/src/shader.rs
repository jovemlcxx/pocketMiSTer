//! Os shaders da placa, com os nomes dos do OSSC: as scanlines, ou uma das máscaras de
//! sombra dele. As tabelas das máscaras são as do firmware do OSSC (GPL-3,
//! `software/sys_controller/src/shmask_arrays.c` em github.com/marqs85/ossc, que as tirou do
//! ShadowMasks_MiSTer). Uma célula por ponto da saída, em ladrilho: `0xCHL`, onde C diz quais de
//! R, G e B (bits 2, 1 e 0) estão acesos; um canal aceso é multiplicado por (16 + H) / 16 e um
//! apagado por L / 16.

/// As células de uma máscara, linha por linha; vazia = sem máscara.
pub type Mask = &'static [&'static [u16]];

/// O nome no menu e a máscara. O primeiro é "nenhum"; o segundo, sem máscara, é o das scanlines.
pub const SHADERS: [(&str, Mask); 10] = [
    ("", &[]),
    ("OSSC", &[]),
    ("OSSC A-Grille", &[&[0x44c, 0x24c, 0x14c, 0x04c]]),
    (
        "OSSC TV",
        &[&[0x708, 0x44c, 0x24c, 0x14c], &[0x44c, 0x24c, 0x14c, 0x708]],
    ),
    (
        "OSSC PVM",
        &[
            &[0x42a, 0x72a, 0x72a],
            &[0x42a, 0x22a, 0x72a],
            &[0x72a, 0x22a, 0x12a],
            &[0x42a, 0x72a, 0x12a],
        ],
    ),
    (
        "OSSC PVM-2530",
        &[
            &[0x44c, 0x00e, 0x00e],
            &[0x42a, 0x20c, 0x00e],
            &[0x44c, 0x22a, 0x10c],
            &[0x00e, 0x20c, 0x12a],
        ],
    ),
    (
        "OSSC XC-3315C",
        &[
            &[0x428, 0x228, 0x12a, 0x72a, 0x72a, 0x72a],
            &[0x72a, 0x72a, 0x72a, 0x428, 0x228, 0x12a],
            &[0x42a, 0x22a, 0x128, 0x72a, 0x72a, 0x72a],
            &[0x72a, 0x72a, 0x72a, 0x42a, 0x22a, 0x128],
        ],
    ),
    (
        "OSSC C-1084",
        &[
            &[0x44c, 0x24c, 0x14c, 0x41f, 0x21f, 0x11f],
            &[0x41f, 0x21f, 0x11f, 0x44c, 0x24c, 0x14c],
            &[0x44c, 0x24c, 0x14c, 0x44c, 0x24c, 0x14c],
        ],
    ),
    (
        "OSSC JVC",
        &[
            &[0x43d, 0x23d, 0x13d, 0x03d, 0x03d, 0x03d],
            &[0x43d, 0x23d, 0x13d, 0x03d, 0x03d, 0x03d],
            &[0x43d, 0x23d, 0x13d, 0x43d, 0x23d, 0x13d],
            &[0x43d, 0x23d, 0x13d, 0x43d, 0x23d, 0x13d],
            &[0x03d, 0x03d, 0x03d, 0x43d, 0x23d, 0x13d],
            &[0x03d, 0x03d, 0x03d, 0x43d, 0x23d, 0x13d],
        ],
    ),
    (
        "OSSC VGA",
        &[
            &[0x42a, 0x42a, 0x22a, 0x22a, 0x12a, 0x12a],
            &[0x42a, 0x42a, 0x22a, 0x22a, 0x12a, 0x12a],
            &[0x22a, 0x12a, 0x12a, 0x42a, 0x42a, 0x22a],
            &[0x22a, 0x12a, 0x12a, 0x42a, 0x42a, 0x22a],
        ],
    ),
];

/// no máximo: células diferentes numa máscara, linhas dela e palavras (2 pontos) até repetir
pub const CELLS: usize = 7;
pub const ROWS: usize = 6;
pub const PERIOD: usize = 3;

/// Uma máscara arrumada para o driver de vídeo, que escreve dois pontos por palavra: as células
/// diferentes e, por linha e por palavra, o número da célula de cada ponto.
#[derive(Clone, Copy, Debug)]
pub struct Tile {
    pub cells: [u16; CELLS],
    pub used: usize,
    pub rows: usize,
    pub period: usize,
    pub pattern: [[[u8; 2]; PERIOD]; ROWS],
}

/// `None` para uma máscara vazia.
pub fn tile(mask: Mask) -> Option<Tile> {
    let width = mask.first()?.len();
    let mut t = Tile {
        cells: [0; CELLS],
        used: 0,
        rows: mask.len(),
        period: if width % 2 == 0 { width / 2 } else { width },
        pattern: [[[0; 2]; PERIOD]; ROWS],
    };
    for (row, out) in mask.iter().zip(&mut t.pattern) {
        for (word, pair) in out.iter_mut().take(t.period).enumerate() {
            for (k, at) in pair.iter_mut().enumerate() {
                let cell = row[(2 * word + k) % width];
                let known = t.cells[..t.used].iter().position(|&c| c == cell);
                *at = known.unwrap_or_else(|| {
                    t.cells[t.used] = cell;
                    t.used += 1;
                    t.used - 1
                }) as u8;
            }
        }
    }
    Some(t)
}

/// O ganho de cada canal (R, G, B) de uma célula, em dezesseis avos.
pub fn gains(cell: u16) -> [u16; 3] {
    [10, 9, 8].map(|bit| {
        if cell >> bit & 1 == 1 {
            16 + (cell >> 4 & 15)
        } else {
            cell & 15
        }
    })
}

/// Quantos níveis de intensidade a máscara tem; o último é o ganho cheio, o do OSSC.
pub const STRENGTHS: [&str; 101] = [
    "0%", "1%", "2%", "3%", "4%", "5%", "6%", "7%", "8%", "9%", "10%", "11%", "12%", "13%", "14%",
    "15%", "16%", "17%", "18%", "19%", "20%", "21%", "22%", "23%", "24%", "25%", "26%", "27%",
    "28%", "29%", "30%", "31%", "32%", "33%", "34%", "35%", "36%", "37%", "38%", "39%", "40%",
    "41%", "42%", "43%", "44%", "45%", "46%", "47%", "48%", "49%", "50%", "51%", "52%", "53%",
    "54%", "55%", "56%", "57%", "58%", "59%", "60%", "61%", "62%", "63%", "64%", "65%", "66%",
    "67%", "68%", "69%", "70%", "71%", "72%", "73%", "74%", "75%", "76%", "77%", "78%", "79%",
    "80%", "81%", "82%", "83%", "84%", "85%", "86%", "87%", "88%", "89%", "90%", "91%", "92%",
    "93%", "94%", "95%", "96%", "97%", "98%", "99%", "100%",
];

/// A cor `v` com a máscara por cima na transparência do nível de [`STRENGTHS`]: em 0 é a própria
/// `v`, no último é [`shade`], e no meio anda um nível de cor por vez.
pub fn blend(v: u8, gain: u16, level: usize) -> u8 {
    let v = i32::from(v);
    let full = i32::from(shade(v as u8, gain));
    (v + (full - v) * level as i32 / (STRENGTHS.len() as i32 - 1)) as u8
}

/// O nível `v` com o ganho aplicado; o que passa do branco fica branco, como no OSSC.
pub fn shade(v: u8, gain: u16) -> u8 {
    (u16::from(v) * gain / 16).min(255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_lights_one_channel_and_dims_the_others() {
        // 0x44c: só o vermelho aceso, a 20/16; os outros a 12/16
        assert_eq!(gains(0x44c), [20, 12, 12]);
        assert_eq!((shade(160, 20), shade(160, 12)), (200, 120));
        assert_eq!(shade(250, 20), 255);
    }

    #[test]
    fn fading_pulls_the_gain_towards_one() {
        // 100 com ganho 20/16 vai a 125, e com 12/16 a 75
        assert_eq!(
            [blend(100, 20, 0), blend(100, 20, 4), blend(100, 20, 100)],
            [100, 101, 125]
        );
        assert_eq!(
            [blend(100, 12, 1), blend(100, 12, 50), blend(100, 12, 100)],
            [100, 88, 75]
        );
    }

    #[test]
    fn every_mask_fits_and_tiles_like_the_table() {
        for (name, mask) in SHADERS {
            let Some(t) = tile(mask) else { continue };
            assert!(t.rows <= ROWS && t.period <= PERIOD, "{name}");
            for (y, row) in mask.iter().enumerate() {
                assert_eq!(row.len(), mask[0].len(), "{name}");
                for x in 0..24 {
                    let cell = t.pattern[y][x / 2 % t.period][x % 2];
                    assert_eq!(t.cells[usize::from(cell)], row[x % row.len()], "{name} {x}");
                }
            }
        }
    }
}
