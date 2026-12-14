//! Os pacotes do HDMI que levam o som: cada um vai num "data island" no apagamento de uma linha,
//! com 2 símbolos de guarda, 32 de dados e mais 2 de guarda, em cada uma das três pistas. Portado
//! do `data_packet.cpp` do pico-infonesPlus (Shuichi Takano, MIT), que é a referência do teste.

/// as palavras de um data island numa pista (dois símbolos em cada, o primeiro nos bits de baixo)
pub const ISLAND_WORDS: usize = 18;
/// pistas 0 (com os sincronismos), 1 e 2
pub type Island = [[u32; ISLAND_WORDS]; 3];

/// os 16 símbolos de 4 bits (TERC4)
pub static TERC4: [u16; 16] = [
    0x29C, 0x263, 0x2E4, 0x2E2, 0x171, 0x11E, 0x18E, 0x13C, 0x2CC, 0x139, 0x19C, 0x2C6, 0x28E,
    0x271, 0x163, 0x2C3,
];
/// guarda do data island nas pistas 1 e 2
pub const DATA_GUARD: u32 = 0x133 | 0x133 << 10;
/// guarda antes da imagem, por pista
pub const VIDEO_GUARD: [u32; 3] = [0x2CC | 0x2CC << 10, DATA_GUARD, 0x2CC | 0x2CC << 10];

/// o código de correção (BCH) de um byte: polinômio x^8 + x^7 + x^6 + 1, bit mais baixo primeiro
static BCH: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut v = 0;
    while v < 256 {
        let mut crc = v as u8;
        let mut k = 0;
        while k < 8 {
            crc = if crc & 1 != 0 {
                crc >> 1 ^ 0x83
            } else {
                crc >> 1
            };
            k += 1;
        }
        t[v] = crc;
        v += 1;
    }
    t
};

pub fn bch(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, &b| BCH[usize::from(b ^ crc)])
}

fn pair(a: u32, b: u32) -> u32 {
    u32::from(TERC4[(a & 15) as usize]) | u32::from(TERC4[(b & 15) as usize]) << 10
}

/// Um pacote: 3 bytes de cabeçalho e 4 subpacotes de 7, cada um com a sua correção no fim.
#[derive(Clone, Copy, Default)]
pub struct Packet {
    header: [u8; 4],
    sub: [[u8; 8]; 4],
}

impl Packet {
    fn sealed(mut self) -> Packet {
        self.header[3] = bch(&self.header[..3]);
        for sub in &mut self.sub {
            sub[7] = bch(&sub[..7]);
        }
        self
    }

    /// Relógio do som: a tela o recompõe como `pixels * n / (128 * cts)`.
    pub fn clock_regeneration(cts: u32, n: u32) -> Packet {
        let [_, c2, c1, c0] = cts.to_be_bytes();
        let [_, n2, n1, n0] = n.to_be_bytes();
        Packet {
            header: [1, 0, 0, 0],
            sub: [[0, c2, c1, c0, n2, n1, n0, 0]; 4],
        }
        .sealed()
    }

    /// Até 4 amostras mono, que vão iguais aos dois canais. `frame` é a posição da primeira no
    /// bloco de 192 quadros do IEC 60958, que marca o começo do bloco.
    pub fn audio(samples: &[i16], frame: u32) -> Packet {
        let n = samples.len().min(4);
        let mut p = Packet {
            header: [2, (1 << n) - 1, 0, 0],
            sub: [[0; 8]; 4],
        };
        for (i, (sub, &s)) in p.sub.iter_mut().zip(samples).enumerate() {
            if (frame + i as u32).is_multiple_of(192) {
                p.header[2] |= 0x10 << i;
            }
            let [lo, hi] = s.to_le_bytes();
            // V, U e C em 0 (amostra válida); P é a paridade par da amostra
            let parity = (s as u16).count_ones() as u8 & 1;
            *sub = [0, lo, hi, 0, lo, hi, parity << 3 | parity << 7, 0];
        }
        p.sealed()
    }

    /// Um InfoFrame: os bytes de dados a partir do 1, com a soma de conferência no 0.
    fn info(kind: u8, version: u8, len: u8, data: [u8; 6]) -> Packet {
        let mut p = Packet {
            header: [kind, version, len, 0],
            sub: [[0; 8]; 4],
        };
        p.sub[0][1..7].copy_from_slice(&data);
        let sum = p
            .header
            .iter()
            .chain(&data)
            .fold(0u8, |s, &b| s.wrapping_add(b));
        p.sub[0][0] = sum.wrapping_neg();
        p.sealed()
    }

    /// PCM de 2 canais, 16 bits, 44,1 kHz.
    pub fn audio_info() -> Packet {
        Packet::info(0x84, 1, 10, [0x11, 0x09, 0, 0, 0, 0])
    }

    /// A imagem, RGB de faixa completa. `standard`: é o 640x480p60 (VIC 1), senão um modo sem
    /// número. `four_three`: declara a imagem como 4:3, para o monitor esticar a linha até lá.
    pub fn video_info(standard: bool, four_three: bool) -> Packet {
        let aspect = if four_three { 0x58 } else { 0x48 };
        Packet::info(0x82, 2, 13, [0x12, aspect, 0x08, u8::from(standard), 0, 0])
    }

    /// Os símbolos das três pistas. O island fica dentro do pulso horizontal (nível 0); `vsync`
    /// é o pulso vertical ativo nesta linha (nível 0 também).
    pub fn encode(&self, out: &mut Island, vsync: bool) {
        let hv = if vsync { 0 } else { 2 };
        let [l0, l1, l2] = out;
        l0[0] = pair(0b1100 | hv, 0b1100 | hv);
        l0[ISLAND_WORDS - 1] = l0[0];
        for l in [&mut *l1, &mut *l2] {
            l[0] = DATA_GUARD;
            l[ISLAND_WORDS - 1] = DATA_GUARD;
        }
        // pista 0: o cabeçalho, um bit por símbolo no bit 2; o bit 3 só não vai no primeiro
        for (i, &byte) in self.header.iter().enumerate() {
            let byte = u32::from(byte);
            for k in 0..4 {
                let bit = |b: u32| (byte >> b & 1) << 2 | hv | 8;
                let first = if i == 0 && k == 0 {
                    bit(0) & !8
                } else {
                    bit(2 * k)
                };
                l0[1 + 4 * i + k as usize] = pair(first, bit(2 * k + 1));
            }
        }
        // pistas 1 e 2: os bits pares dos quatro subpacotes numa, os ímpares na outra
        for i in 0..8 {
            let mut v = u32::from_le_bytes(self.sub.map(|s| s[i]));
            // transpõe: o nibble k passa a ter o bit k dos quatro
            let t = (v ^ v >> 7) & 0x00AA_00AA;
            v ^= t ^ t << 7;
            let t = (v ^ v >> 14) & 0x0000_CCCC;
            v ^= t ^ t << 14;
            l1[1 + 2 * i] = pair(v, v >> 16);
            l1[2 + 2 * i] = pair(v >> 4, v >> 20);
            l2[1 + 2 * i] = pair(v >> 8, v >> 24);
            l2[2 + 2 * i] = pair(v >> 12, v >> 28);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// as mesmas palavras que o código em C gera, pacote por pacote
    #[test]
    fn wide_picture_declares_no_standard_mode() {
        // bytes 2 (proporção) e 4 (VIC) do AVI InfoFrame, depois da soma de conferência
        let [standard, pixel, wide] = [(true, true), (false, true), (false, false)]
            .map(|(s, f)| Packet::video_info(s, f).sub[0]);
        assert_eq!([standard[2], standard[4]], [0x58, 1]);
        // a linha de 512 ou 768 pontos: sem número, mas 4:3
        assert_eq!([pixel[2], pixel[4]], [0x58, 0]);
        assert_eq!([wide[2], wide[4]], [0x48, 0]);
    }

    #[test]
    fn matches_the_reference_encoder() {
        const REFERENCE: [Island; 4] = include!("hdmi_reference.in");
        let ours = [
            (Packet::clock_regeneration(28000, 6272), true),
            (Packet::audio(&[1000, -2000, 32767], 0), false),
            (Packet::audio_info(), true),
            (Packet::video_info(true, true), true),
        ];
        for (i, (packet, vsync)) in ours.iter().enumerate() {
            let mut island = [[0; ISLAND_WORDS]; 3];
            // o gerador chama "vsync" o nível do fio, e aqui é o pulso ativo
            packet.encode(&mut island, !vsync);
            assert_eq!(island, REFERENCE[i], "pacote {i}");
        }
    }
}
