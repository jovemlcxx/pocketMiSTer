//! Pacotes USB de baixa e de plena velocidade: os identificadores, os dois CRCs e a codificação
//! em símbolos para o transmissor do PIO.

/// byte de sincronismo que abre todo pacote (KJKJKJKK na linha)
pub const SYNC: u8 = 0x80;

/// identificadores de pacote (os 4 bits e o complemento deles)
pub mod pid {
    pub const OUT: u8 = 0xE1;
    pub const IN: u8 = 0x69;
    pub const SOF: u8 = 0xA5;
    pub const SETUP: u8 = 0x2D;
    pub const DATA0: u8 = 0xC3;
    pub const DATA1: u8 = 0x4B;
    pub const ACK: u8 = 0xD2;
    pub const NAK: u8 = 0x5A;
    pub const STALL: u8 = 0x1E;
}

/// CRC5 dos 11 bits de um token (endereço e endpoint, ou o número do quadro), já na ordem em
/// que vai nos 5 bits altos do pacote.
pub const fn crc5(data: u16) -> u8 {
    // registrador de 5 bits com o polinômio x^5 + x^2 + 1, bits na ordem da linha (o menos
    // significativo primeiro); o resto sai invertido e com o termo mais alto primeiro
    let mut crc = 0x1Fu8;
    let mut i = 0;
    while i < 11 {
        let bit = ((data >> i) & 1) as u8;
        let top = (crc >> 4) & 1;
        crc = (crc << 1) & 0x1F;
        if bit != top {
            crc ^= 0x05;
        }
        i += 1;
    }
    (!crc & 0x1F).reverse_bits() >> 3
}

/// Tabela do CRC16 (polinômio 0x8005 refletido), um byte por vez. O firmware a copia para a RAM:
/// ela é consultada a cada byte recebido, com a resposta do aparelho ainda na linha.
pub const CRC16_TABLE: [u16; 256] = {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u16;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xA001
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// valor inicial do CRC16
pub const CRC16_INIT: u16 = 0xFFFF;
/// O que sobra no CRC16 (sem a inversão final) depois de passar os dados e os dois bytes de CRC
/// de um pacote sem erro.
pub const CRC16_RESIDUE: u16 = 0xB001;

/// Um byte a mais no CRC16.
#[inline(always)]
pub const fn crc16_update(crc: u16, byte: u8) -> u16 {
    (crc >> 8) ^ CRC16_TABLE[((crc ^ byte as u16) & 0xFF) as usize]
}

/// CRC16 dos dados de um pacote DATA0/DATA1 (vai na linha com o byte baixo primeiro).
pub const fn crc16(data: &[u8]) -> u16 {
    let mut crc = CRC16_INIT;
    let mut i = 0;
    while i < data.len() {
        crc = crc16_update(crc, data[i]);
        i += 1;
    }
    !crc
}

/// Pacote de token (SETUP, IN ou OUT) para o endpoint `ep` do aparelho de endereço `addr`.
pub const fn token(pid: u8, addr: u8, ep: u8) -> [u8; 4] {
    let data = ((ep as u16 & 0x0F) << 7) | (addr as u16 & 0x7F);
    [SYNC, pid, data as u8, (crc5(data) << 3) | (data >> 8) as u8]
}

/// Pacote de início de quadro (SOF) com o número do quadro (11 bits).
pub const fn sof(frame: u16) -> [u8; 4] {
    let data = frame & 0x7FF;
    [
        SYNC,
        pid::SOF,
        data as u8,
        (crc5(data) << 3) | (data >> 8) as u8,
    ]
}

/// Símbolos de 2 bits que o transmissor do PIO consome: cada um é o endereço da instrução que
/// põe aquele nível na linha por um tempo de bit (programa `usb_tx` do Pico-PIO-USB).
pub mod symbol {
    /// fim de pacote: os dois fios em 0 por dois tempos de bit
    pub const SE0: u8 = 0;
    /// nível de repouso (J)
    pub const J: u8 = 1;
    /// solta a linha: acabou o pacote
    pub const DONE: u8 = 2;
    /// nível contrário ao de repouso (K)
    pub const K: u8 = 3;
}

/// Maior pacote que [`encode`] recebe: SYNC, PID, 64 bytes de dados e o CRC16.
pub const MAX_PACKET: usize = 68;
/// Tamanho de `out` que sempre basta para [`encode`]: cada bit vira um símbolo de 2 bits, o bit
/// stuffing acrescenta no máximo 1 a cada 6, e o fim de pacote mais o enchimento levam 2 bytes.
pub const MAX_ENCODED: usize = MAX_PACKET * 2 * 7 / 6 + 2;

/// Codifica `packet` (do SYNC ao CRC) em NRZI com bit stuffing, mais o fim de pacote, nos
/// símbolos de [`symbol`], 4 por byte com o primeiro nos bits altos. Devolve quantos bytes de
/// `out` usou. Pacote vazio dá só o fim de pacote (o "keep-alive" de baixa velocidade).
pub fn encode(packet: &[u8], out: &mut [u8]) -> usize {
    /// Acrescenta um símbolo; `n` conta os que já foram postos.
    fn put(out: &mut [u8], n: &mut usize, s: u8) {
        out[*n / 4] = (out[*n / 4] << 2) | s;
        *n += 1;
    }
    let flip = |level: u8| {
        if level == symbol::J {
            symbol::K
        } else {
            symbol::J
        }
    };
    let (mut n, mut level, mut ones) = (0, symbol::J, 0);
    for &byte in packet {
        for bit in 0..8 {
            if byte & (1 << bit) != 0 {
                // 1 = a linha fica como está
                ones += 1;
            } else {
                level = flip(level);
                ones = 0;
            }
            put(out, &mut n, level);
            if ones == 6 {
                // seis 1 seguidos: um 0 a mais, para o receptor não perder o passo
                level = flip(level);
                ones = 0;
                put(out, &mut n, level);
            }
        }
    }
    put(out, &mut n, symbol::SE0);
    put(out, &mut n, symbol::DONE);
    // completa o byte com J: a linha já está solta, e o transmissor para depois deles
    put(out, &mut n, symbol::J);
    while n % 4 != 0 {
        put(out, &mut n, symbol::J);
    }
    n / 4
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    /// Valores vistos em qualquer captura de USB: SETUP para o endereço 0, SETUP e IN para o
    /// endereço 1.
    #[test]
    fn crc5_known_tokens() {
        assert_eq!(token(pid::SETUP, 0, 0), [0x80, 0x2D, 0x00, 0x10]);
        assert_eq!(token(pid::SETUP, 1, 0), [0x80, 0x2D, 0x01, 0xE8]);
        assert_eq!(token(pid::IN, 1, 1), [0x80, 0x69, 0x81, 0x58]);
        assert_eq!(sof(0), [0x80, 0xA5, 0x00, 0x10]);
    }

    /// A tabela de 32 entradas do Pico-PIO-USB, como segunda conta independente.
    #[test]
    fn crc5_matches_reference_table() {
        const TBL: [u8; 32] = [
            0x00, 0x0b, 0x16, 0x1d, 0x05, 0x0e, 0x13, 0x18, 0x0a, 0x01, 0x1c, 0x17, 0x0f, 0x04,
            0x19, 0x12, 0x14, 0x1f, 0x02, 0x09, 0x11, 0x1a, 0x07, 0x0c, 0x1e, 0x15, 0x08, 0x03,
            0x1b, 0x10, 0x0d, 0x06,
        ];
        for data in 0..0x800u16 {
            let d = data ^ 0x1F;
            let mut crc = if d & 1 != 0 { 0x14 } else { 0x00 };
            crc = TBL[usize::from(((d >> 1) & 0x1F) as u8 ^ crc)];
            crc = TBL[usize::from(((d >> 6) & 0x1F) as u8 ^ crc)];
            assert_eq!(crc5(data), crc ^ 0x1F, "dado {data:#x}");
        }
    }

    /// O pedido GET_DESCRIPTOR(dispositivo) de toda enumeração leva o CRC DD 94.
    #[test]
    fn crc16_known_packet() {
        let setup = [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x40, 0x00];
        assert_eq!(crc16(&setup).to_le_bytes(), [0xDD, 0x94]);
        assert_eq!(crc16(&[]), 0x0000);
        // dados + CRC deixam o resíduo fixo
        let mut crc = CRC16_INIT;
        for b in setup.iter().chain(&[0xDD, 0x94]) {
            crc = crc16_update(crc, *b);
        }
        assert_eq!(crc, CRC16_RESIDUE);
    }

    /// Desfaz [`encode`]: lê os símbolos, tira o bit stuffing e devolve os bytes.
    fn decode(encoded: &[u8]) -> Vec<u8> {
        let symbols: Vec<u8> = encoded
            .iter()
            .flat_map(|b| (0..4).map(move |k| (b >> (6 - 2 * k)) & 3))
            .collect();
        let (mut level, mut ones, mut bits) = (symbol::J, 0, Vec::new());
        let mut i = 0;
        while symbols[i] != symbol::SE0 {
            let s = symbols[i];
            assert!(s == symbol::J || s == symbol::K);
            i += 1;
            if ones == 6 {
                // bit de enchimento: tem que ser uma troca de nível, e não conta
                assert_ne!(s, level, "faltou o bit stuffing");
                level = s;
                ones = 0;
                continue;
            }
            bits.push(s == level);
            ones = if s == level { ones + 1 } else { 0 };
            level = s;
        }
        assert_eq!(symbols[i + 1], symbol::DONE);
        assert!(symbols[i + 2..].iter().all(|&s| s == symbol::J));
        assert_eq!(bits.len() % 8, 0);
        bits.chunks(8)
            .map(|c| {
                c.iter()
                    .enumerate()
                    .fold(0, |b, (k, &one)| b | (u8::from(one) << k))
            })
            .collect()
    }

    #[test]
    fn encode_round_trip() {
        let mut out = [0u8; MAX_ENCODED];
        // vazio: SE0, fim e enchimento num byte só
        assert_eq!(encode(&[], &mut out), 1);
        assert_eq!(out[0], 0b00_10_01_01);
        // SYNC = KJKJKJKK: 7 zeros (trocas) e um 1
        let n = encode(&[SYNC], &mut out);
        assert_eq!(out[..2], [0b11_01_11_01, 0b11_01_11_11]);
        assert_eq!(decode(&out[..n]), [SYNC]);
        // pacotes cheios de 1 (o pior caso do bit stuffing) e de bytes variados
        let mut x = 0x1234_5678u32;
        for len in [2, 3, 4, 12, 20, MAX_PACKET] {
            for fill in [None, Some(0xFF), Some(0x00), Some(0x7E)] {
                let mut packet = [0u8; MAX_PACKET];
                for b in packet.iter_mut() {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    *b = fill.unwrap_or((x >> 16) as u8);
                }
                packet[0] = SYNC;
                let n = encode(&packet[..len], &mut out);
                assert!(n <= MAX_ENCODED);
                assert_eq!(decode(&out[..n]), packet[..len]);
            }
        }
    }
}
