//! `cargo xtask uf2 firmware.elf saida.uf2`: converte o firmware da placa para UF2, o arquivo que
//! se arrasta para a unidade "RP2350" que aparece no computador com a placa em modo BOOTSEL.
//! Dispensa o picotool.
//!
//! O ELF é lido à mão (32 bits, little-endian): só interessam os segmentos carregáveis e o
//! endereço de cada um na flash.

use std::collections::BTreeMap;

/// a flash da placa no mapa de memória (16 MB)
const FLASH: usize = 0x1000_0000;
const FLASH_END: usize = 0x1100_0000;
/// cada bloco UF2 tem 512 bytes e leva uma página de 256 bytes de flash
const BLOCK: usize = 512;
const PAGE: usize = 256;
/// família "RP2350, ARM, modo seguro": é a que a ROM de boot aceita para este firmware
const FAMILY_RP2350_ARM_S: u32 = 0xe48b_ff59;

pub fn uf2(args: &[String]) -> Result<bool, String> {
    let [elf, out] = args else {
        return Err("uso: cargo xtask uf2 firmware.elf saida.uf2".into());
    };
    let data = std::fs::read(elf).map_err(|e| format!("{elf}: {e}"))?;
    let blocks = convert(&data).map_err(|e| format!("{elf}: {e}"))?;
    std::fs::write(out, &blocks).map_err(|e| format!("{out}: {e}"))?;
    let n = blocks.len() / BLOCK;
    println!("{out}: {n} blocos ({} KB de flash)", n * PAGE / 1024);
    Ok(true)
}

/// Os segmentos carregáveis do ELF, em blocos UF2.
fn convert(elf: &[u8]) -> Result<Vec<u8>, String> {
    let truncated = || "ELF incompleto".to_string();
    let half = |at: usize| {
        elf.get(at..at + 2)
            .map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])))
            .ok_or_else(truncated)
    };
    let word = |at: usize| {
        elf.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
            .ok_or_else(truncated)
    };
    // "\x7fELF", classe 1 (32 bits), dados 1 (little-endian)
    if elf.get(..6) != Some(b"\x7fELF\x01\x01") {
        return Err("não é um ELF de 32 bits little-endian".into());
    }
    let (table, entry_len, entries) = (word(0x1C)?, half(0x2A)?, half(0x2C)?);

    let mut pages: BTreeMap<usize, [u8; PAGE]> = BTreeMap::new();
    for i in 0..entries {
        let at = table + i * entry_len;
        let (kind, offset, addr, len) = (word(at)?, word(at + 4)?, word(at + 12)?, word(at + 16)?);
        // 1 = PT_LOAD; sem bytes no arquivo é RAM zerada, que não vai para a flash
        if kind != 1 || len == 0 {
            continue;
        }
        if addr < FLASH || addr + len > FLASH_END {
            return Err(format!("segmento fora da flash ({addr:#x}, {len} bytes)"));
        }
        let bytes = elf.get(offset..offset + len).ok_or_else(truncated)?;
        for (k, &b) in bytes.iter().enumerate() {
            let a = addr + k;
            pages.entry(a & !(PAGE - 1)).or_insert([0; PAGE])[a & (PAGE - 1)] = b;
        }
    }
    if pages.is_empty() {
        return Err("nenhum segmento para gravar".into());
    }

    let mut out = Vec::with_capacity(pages.len() * BLOCK);
    let total = pages.len() as u32;
    for (n, (addr, page)) in pages.iter().enumerate() {
        let start = out.len();
        for v in [
            0x0A32_4655, // "UF2\n"
            0x9E5D_5157,
            0x0000_2000, // o campo abaixo do total de blocos é a família
            *addr as u32,
            PAGE as u32,
            n as u32,
            total,
            FAMILY_RP2350_ARM_S,
        ] {
            out.extend(v.to_le_bytes());
        }
        out.extend(page);
        out.resize(start + BLOCK - 4, 0);
        out.extend(0x0AB1_6F30u32.to_le_bytes());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Um ELF mínimo: o cabeçalho, um segmento carregável e os bytes dele.
    fn elf(addr: u32, data: &[u8]) -> Vec<u8> {
        let mut e = vec![0u8; 52 + 32];
        e[..6].copy_from_slice(b"\x7fELF\x01\x01");
        e[0x1C..0x20].copy_from_slice(&52u32.to_le_bytes());
        e[0x2A..0x2C].copy_from_slice(&32u16.to_le_bytes());
        e[0x2C..0x2E].copy_from_slice(&1u16.to_le_bytes());
        for (at, v) in [(0, 1), (4, 84), (12, addr), (16, data.len() as u32)] {
            e[52 + at..52 + at + 4].copy_from_slice(&v.to_le_bytes());
        }
        e.extend(data);
        e
    }

    fn field(block: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]])
    }

    #[test]
    fn segment_becomes_whole_pages() {
        // 400 bytes a partir do meio de uma página: pega o fim dela, a seguinte e o começo de outra
        let data: Vec<u8> = (0..400).map(|i| (i % 251) as u8 + 1).collect();
        let out = convert(&elf(0x1000_0080, &data)).expect("converte");
        assert_eq!(out.len(), 3 * BLOCK);
        for (n, block) in out.chunks(BLOCK).enumerate() {
            assert_eq!(field(block, 0), 0x0A32_4655);
            assert_eq!(field(block, 4), 0x9E5D_5157);
            assert_eq!(field(block, 12), 0x1000_0000 + (n * PAGE) as u32);
            assert_eq!(field(block, 16), PAGE as u32);
            assert_eq!(field(block, 20), n as u32);
            assert_eq!(field(block, 24), 3);
            assert_eq!(field(block, 28), FAMILY_RP2350_ARM_S);
            assert_eq!(field(block, BLOCK - 4), 0x0AB1_6F30);
        }
        // antes do segmento a página fica zerada; depois vêm os bytes na ordem
        assert_eq!(out[32..32 + 0x80], [0; 0x80]);
        assert_eq!(out[32 + 0x80..32 + PAGE], data[..0x80]);
        assert_eq!(out[BLOCK + 32..BLOCK + 32 + PAGE], data[0x80..0x180]);
        assert_eq!(out[2 * BLOCK + 32..2 * BLOCK + 32 + 16], data[0x180..]);
        assert_eq!(
            out[2 * BLOCK + 32 + 16..2 * BLOCK + 32 + PAGE],
            [0; PAGE - 16]
        );
    }

    #[test]
    fn rejects_what_is_not_flash() {
        assert!(convert(b"nada").is_err());
        assert!(convert(&elf(0x2000_0000, &[1, 2, 3])).is_err());
    }
}
