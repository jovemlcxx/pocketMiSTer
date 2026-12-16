//! Os nomes longos do FAT: um arquivo chamado "Jogo (USA).sav" ocupa, antes da entrada dele na
//! pasta, umas entradas a mais com o nome em pedaços de 13 letras, do último para o primeiro. A
//! biblioteca do cartão da placa lê esses nomes e não os escreve.

/// uma entrada de pasta
pub type Entry = [u8; 32];
/// quantas o maior nome usa
pub const MOST: usize = 20;

/// onde ficam as 13 letras numa entrada
const AT: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];

/// Escreve em `out` as entradas do nome `name`, na ordem do disco, e devolve quantas são. `short`
/// é o nome curto da entrada que vem depois delas (8 letras e 3 da extensão, com espaços): uma soma
/// dele liga as partes. `None`: o nome é vazio ou comprido demais.
pub fn entries(name: &str, short: &[u8; 11], out: &mut [Entry; MOST]) -> Option<usize> {
    let letters = name.encode_utf16().count();
    let count = letters.div_ceil(AT.len());
    if count == 0 || count > MOST {
        return None;
    }
    let sum = short
        .iter()
        .fold(0u8, |s, &b| s.rotate_right(1).wrapping_add(b));
    for (k, e) in out[..count].iter_mut().enumerate() {
        let part = count - k;
        *e = [0; 32];
        e[0] = part as u8 | if k == 0 { 0x40 } else { 0 };
        (e[11], e[13]) = (0x0F, sum);
        // depois do nome um zero, e o resto com 0xFFFF
        let rest = core::iter::once(0).chain(core::iter::repeat(0xFFFF));
        let units = name.encode_utf16().chain(rest);
        for (at, c) in AT.iter().zip(units.skip((part - 1) * AT.len())) {
            e[*at..at + 2].copy_from_slice(&c.to_le_bytes());
        }
    }
    Some(count)
}

/// O nome do save de um jogo: o do arquivo dele, com a extensão trocada. `None` se não cabe em `out`.
pub fn save_name<'a>(rom: &str, out: &'a mut [u8]) -> Option<&'a str> {
    let base = rom.rsplit_once('.').map_or(rom, |(base, _)| base);
    let out = out.get_mut(..base.len() + 4)?;
    out[..base.len()].copy_from_slice(base.as_bytes());
    out[base.len()..].copy_from_slice(b".sav");
    core::str::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::string::String;
    use std::vec::Vec;

    /// O exemplo da especificação do FAT (Microsoft, "The quick brown.fox"), byte a byte.
    #[test]
    fn matches_the_example_of_the_specification() {
        let mut out = [[0; 32]; MOST];
        let n = entries("The quick brown.fox", b"THEQUI~1FOX", &mut out);
        assert_eq!(n, Some(2));
        let w = |s: &str| {
            s.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        assert_eq!((out[0][0], out[1][0]), (0x42, 0x01));
        assert_eq!(out[0][1..11], w("wn.fo")[..]);
        assert_eq!(out[0][14..18], w("x\0")[..]);
        assert!(out[0][18..26].iter().all(|&b| b == 0xFF));
        assert_eq!(out[1][1..11], w("The q")[..]);
        assert_eq!(out[1][14..26], w("uick b")[..]);
        assert_eq!(out[1][28..32], w("ro")[..]);
        for e in &out[..2] {
            assert_eq!((e[11], e[12], e[26], e[27]), (0x0F, 0, 0, 0));
        }
        // a soma, na forma em que a especificação a escreve
        let sum = b"THEQUI~1FOX".iter().fold(0u32, |s, &b| {
            (if s & 1 != 0 { 0x80 } else { 0 } + (s >> 1) + u32::from(b)) & 0xFF
        });
        assert_eq!((u32::from(out[0][13]), u32::from(out[1][13])), (sum, sum));
    }

    #[test]
    fn any_length_comes_back() {
        for n in [1, 12, 13, 14, 26, 255] {
            let name: String = (0..n).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
            let mut out = [[0; 32]; MOST];
            let count = entries(&name, b"00000000SAV", &mut out).unwrap_or(0);
            let units: Vec<u16> = (0..count)
                .rev()
                .flat_map(|k| AT.map(|a| u16::from_le_bytes([out[k][a], out[k][a + 1]])))
                .take_while(|&c| c != 0)
                .collect();
            assert_eq!(String::from_utf16_lossy(&units), name);
        }
        let mut out = [[0; 32]; MOST];
        assert_eq!(entries("", b"00000000SAV", &mut out), None);
        assert_eq!(entries(&"a".repeat(261), b"00000000SAV", &mut out), None);
    }

    #[test]
    fn the_save_has_the_name_of_the_game() {
        let mut out = [0; 32];
        assert_eq!(
            save_name("Jogo v1.2 (USA).sfc", &mut out),
            Some("Jogo v1.2 (USA).sav")
        );
        assert_eq!(
            save_name("Brasileirão.nes", &mut out),
            Some("Brasileirão.sav")
        );
        assert_eq!(save_name(&"a".repeat(40), &mut out), None);
    }
}
