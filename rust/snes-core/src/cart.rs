//! O cartucho: acha o cabeçalho da ROM, diz se ela tem chip extra e onde cada pedaço dela aparece.

/// Como a ROM aparece no mapa de memória.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    LoRom,
    HiRom,
    ExHiRom,
    /// com o chip SA-1, que monta o próprio mapa (`sa1.rs`)
    Sa1,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoadError {
    /// arquivo pequeno demais, ou sem um cabeçalho que faça sentido
    Invalid,
    /// o cartucho tem um processador a mais, que não é emulado
    Chip(&'static str),
    /// a memória dada não está alinhada em 8 KB
    Alignment,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header {
    pub layout: Layout,
    /// bytes de RAM no cartucho (0 = nenhuma)
    pub sram: usize,
    /// a RAM tem bateria
    pub battery: bool,
    /// jogo de 50 Hz
    pub pal: bool,
}

/// Bytes a pular no começo do arquivo: os `.smc` antigos têm 512 bytes do copiador na frente.
pub fn copier_header(len: usize) -> usize {
    if len % 1024 == 512 { 512 } else { 0 }
}

/// Quanto o cabeçalho em `at` parece um de verdade.
fn score(rom: &[u8], at: usize, layout: Layout) -> i32 {
    let Some(h) = rom.get(at..at + 0x40) else {
        return i32::MIN;
    };
    let word = |i: usize| u16::from_le_bytes([h[i], h[i + 1]]);
    let mut s = 0;
    if word(0x1C) ^ word(0x1E) == 0xFFFF {
        s += 8;
    }
    let mode = h[0x15] & 0x0F;
    let expected: &[u8] = match layout {
        Layout::LoRom | Layout::Sa1 => &[0, 2, 3],
        Layout::HiRom => &[1, 10],
        Layout::ExHiRom => &[5],
    };
    if h[0x15] & 0xE0 == 0x20 && expected.contains(&mode) {
        s += 4;
    }
    if h[0x00..0x15].iter().all(|&c| (0x20..0x7F).contains(&c)) {
        s += 2;
    }
    if h[0x18] <= 8 {
        s += 1;
    }
    // o vetor de reset aponta para a ROM, e a primeira instrução é uma das de sempre
    let reset = usize::from(word(0x3C));
    if reset < 0x8000 {
        return s - 16;
    }
    let first = match layout {
        Layout::LoRom | Layout::Sa1 => reset & 0x7FFF,
        Layout::HiRom => reset,
        Layout::ExHiRom => 0x40_0000 | reset,
    };
    match rom.get(first) {
        // sei, clc, sec, stz, jmp, jml, rep, sep, lda
        Some(0x78 | 0x18 | 0x38 | 0x9C | 0x4C | 0x5C | 0xC2 | 0xE2 | 0xA9) => s + 6,
        Some(0x00 | 0xFF | 0x02 | 0xDB | 0x42) => s - 6,
        _ => s,
    }
}

/// Lê o cabeçalho de `rom`, já sem os 512 bytes do copiador.
pub fn header(rom: &[u8]) -> Result<Header, LoadError> {
    if rom.len() < 0x8000 {
        return Err(LoadError::Invalid);
    }
    let candidates = [
        (0x7FC0, Layout::LoRom),
        (0xFFC0, Layout::HiRom),
        (0x40_FFC0, Layout::ExHiRom),
    ];
    let (points, at, layout) = candidates
        .into_iter()
        .map(|(at, l)| (score(rom, at, l), at, l))
        // no empate vale o primeiro
        .rev()
        .max_by_key(|c| c.0)
        .ok_or(LoadError::Invalid)?;
    if points < 4 {
        return Err(LoadError::Invalid);
    }
    let h = &rom[at..at + 0x40];
    let (mode, kind) = (h[0x15], h[0x16]);
    let sa1 = (kind >> 4, mode & 0x0F) == (3, 3);
    if kind & 0x0F >= 3 && !sa1 {
        return Err(LoadError::Chip(match (kind >> 4, mode & 0x0F) {
            (0, _) => "DSP",
            (1, _) => "SuperFX",
            (2, _) => "OBC1",
            (3, _) => "SA-1",
            (4, _) => "S-DD1",
            (_, 10) => "SPC7110",
            (15, _) if rom[at - 1] == 0x10 => "Cx4",
            (6, _) => "RP2040",
            _ => "?",
        }));
    }
    let sram = match h[0x18] {
        n @ 1..=8 if kind & 0x0F != 0 => 1024usize << n,
        _ => 0,
    };
    let layout = if sa1 { Layout::Sa1 } else { layout };
    Ok(Header {
        layout,
        sram,
        battery: sram > 0 && matches!(kind & 0x0F, 2 | 5),
        pal: matches!(h[0x19], 2..=12),
    })
}

/// O endereço `at` dentro de uma ROM de `size` bytes: as que não são potência de 2 repetem o
/// último pedaço, como no cartucho.
pub fn mirror(mut at: usize, size: usize) -> usize {
    let mut left = size;
    let mut base = 0;
    let mut bit = 1usize << 23;
    loop {
        if at < left {
            return base + at;
        }
        while bit > at {
            bit >>= 1;
        }
        at -= bit;
        if left > bit {
            left -= bit;
            base += bit;
        }
        bit >>= 1;
    }
}

/// Que byte da ROM aparece em `bank:page` (páginas de 8 KB), se for ROM.
pub fn rom_page(layout: Layout, bank: usize, page: usize, size: usize) -> Option<usize> {
    let upper = page >= 4;
    let at = match layout {
        Layout::LoRom | Layout::Sa1 => {
            if !upper && bank & 0x7F < 0x40 {
                return None;
            }
            (bank & 0x7F) << 15 | (page & 3) << 13
        }
        Layout::HiRom | Layout::ExHiRom => {
            if !upper && bank & 0x40 == 0 {
                return None;
            }
            let half = if layout == Layout::ExHiRom && bank & 0x80 == 0 {
                0x40_0000
            } else {
                0
            };
            half | (bank & 0x3F) << 16 | page << 13
        }
    };
    Some(mirror(at, size))
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn mirrors_odd_sizes() {
        const M: usize = 1 << 20;
        assert_eq!(mirror(5, M), 5);
        assert_eq!(mirror(M + 5, M), 5);
        // 3 MB: o quarto megabyte repete o terceiro
        assert_eq!(mirror(3 * M + 5, 3 * M), 2 * M + 5);
        // 1,5 MB: a segunda metade do segundo megabyte repete a primeira dela
        assert_eq!(mirror(M + M / 2 + 5, M + M / 2), M + 5);
    }

    #[test]
    fn finds_the_header() {
        let mut rom = std::vec![0u8; 0x10000];
        assert_eq!(header(&rom), Err(LoadError::Invalid));
        let h = &mut rom[0x7FC0..0x8000];
        h[..0x15].fill(b' ');
        h[0x15] = 0x20;
        h[0x16] = 2;
        h[0x18] = 3;
        h[0x1E..0x20].copy_from_slice(&[0xFF, 0xFF]);
        h[0x3C..0x3E].copy_from_slice(&[0x00, 0x80]);
        rom[0] = 0x78;
        let ok = header(&rom).unwrap();
        assert_eq!(
            (ok.layout, ok.sram, ok.battery),
            (Layout::LoRom, 8192, true)
        );
        rom[0x7FD6] = 0x15;
        assert_eq!(header(&rom), Err(LoadError::Chip("SuperFX")));
        // o Xeno Crisis tem um RP2040 no cartucho
        rom[0x7FD6] = 0x63;
        assert_eq!(header(&rom), Err(LoadError::Chip("RP2040")));
        (rom[0x7FD5], rom[0x7FD6], rom[0x7FD8]) = (0x23, 0x35, 8);
        let ok = header(&rom).unwrap();
        assert_eq!(
            (ok.layout, ok.sram, ok.battery),
            (Layout::Sa1, 0x4_0000, true)
        );
    }

    #[test]
    fn pages_of_each_layout() {
        let page = |l, b, p| rom_page(l, b, p, 4 << 20);
        assert_eq!(page(Layout::LoRom, 0x00, 4), Some(0));
        assert_eq!(page(Layout::LoRom, 0x81, 5), Some(0xA000));
        assert_eq!(page(Layout::LoRom, 0x00, 0), None);
        assert_eq!(page(Layout::HiRom, 0xC1, 1), Some(0x1_2000));
        assert_eq!(page(Layout::HiRom, 0x00, 7), Some(0xE000));
        assert_eq!(page(Layout::HiRom, 0x00, 3), None);
    }
}
