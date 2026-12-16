//! O sintetizador de som: 8 vozes de amostras comprimidas (BRR), com envelope, ruído, modulação
//! e eco, a 32 mil amostras por segundo.
//!
//! O chip faz uma voz de cada vez dentro de cada amostra. Aqui é ao contrário: cada voz faz um
//! lote de amostras seguidas, o que é bem mais rápido e dá o mesmo resultado enquanto nenhum
//! registrador muda no meio. Quem garante isso é o [`crate::spc`], que acerta o atraso antes de
//! cada escrita.

use crate::bus::Ram;

/// amostras por lote
const BATCH: usize = 64;
/// espaço para quase dois quadros
pub const OUT: usize = 1024;

/// de quantas em quantas amostras cada ritmo de envelope anda (0: nunca)
#[rustfmt::skip]
static RATES: [u16; 32] = [
    0, 2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80,
    64, 48, 40, 32, 24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1,
];
/// o atraso de cada ritmo em relação ao contador: os de 1, 5 e 3 vezes uma potência de 2
static OFFSETS: [u16; 3] = [536, 0, 1040];
/// longe o bastante, e ainda dá para somar uma posição do lote
const NEVER: usize = usize::MAX / 2;
/// o contador de que todos os ritmos saem
const COUNTER: u32 = 2048 * 5 * 3;

/// A curva que junta quatro amostras vizinhas.
#[rustfmt::skip]
static GAUSS: [i16; 512] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2,
    2, 2, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 5, 5, 5, 5,
    6, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 10,
    11, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 15, 16, 16, 17, 17,
    18, 19, 19, 20, 20, 21, 21, 22, 23, 23, 24, 24, 25, 26, 27, 27,
    28, 29, 29, 30, 31, 32, 32, 33, 34, 35, 36, 36, 37, 38, 39, 40,
    41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56,
    58, 59, 60, 61, 62, 64, 65, 66, 67, 69, 70, 71, 73, 74, 76, 77,
    78, 80, 81, 83, 84, 86, 87, 89, 90, 92, 94, 95, 97, 99, 100, 102,
    104, 106, 107, 109, 111, 113, 115, 117, 118, 120, 122, 124, 126, 128, 130, 132,
    134, 137, 139, 141, 143, 145, 147, 150, 152, 154, 156, 159, 161, 163, 166, 168,
    171, 173, 175, 178, 180, 183, 186, 188, 191, 193, 196, 199, 201, 204, 207, 210,
    212, 215, 218, 221, 224, 227, 230, 233, 236, 239, 242, 245, 248, 251, 254, 257,
    260, 263, 267, 270, 273, 276, 280, 283, 286, 290, 293, 297, 300, 304, 307, 311,
    314, 318, 321, 325, 328, 332, 336, 339, 343, 347, 351, 354, 358, 362, 366, 370,
    374, 378, 381, 385, 389, 393, 397, 401, 405, 410, 414, 418, 422, 426, 430, 434,
    439, 443, 447, 451, 456, 460, 464, 469, 473, 477, 482, 486, 491, 495, 499, 504,
    508, 513, 517, 522, 527, 531, 536, 540, 545, 550, 554, 559, 563, 568, 573, 577,
    582, 587, 592, 596, 601, 606, 611, 615, 620, 625, 630, 635, 640, 644, 649, 654,
    659, 664, 669, 674, 678, 683, 688, 693, 698, 703, 708, 713, 718, 723, 728, 732,
    737, 742, 747, 752, 757, 762, 767, 772, 777, 782, 787, 792, 797, 802, 806, 811,
    816, 821, 826, 831, 836, 841, 846, 851, 855, 860, 865, 870, 875, 880, 884, 889,
    894, 899, 904, 908, 913, 918, 923, 927, 932, 937, 941, 946, 951, 955, 960, 965,
    969, 974, 978, 983, 988, 992, 997, 1001, 1005, 1010, 1014, 1019, 1023, 1027, 1032, 1036,
    1040, 1045, 1049, 1053, 1057, 1061, 1066, 1070, 1074, 1078, 1082, 1086, 1090, 1094, 1098, 1102,
    1106, 1109, 1113, 1117, 1121, 1125, 1128, 1132, 1136, 1139, 1143, 1146, 1150, 1153, 1157, 1160,
    1164, 1167, 1170, 1174, 1177, 1180, 1183, 1186, 1190, 1193, 1196, 1199, 1202, 1205, 1207, 1210,
    1213, 1216, 1219, 1221, 1224, 1227, 1229, 1232, 1234, 1237, 1239, 1241, 1244, 1246, 1248, 1251,
    1253, 1255, 1257, 1259, 1261, 1263, 1265, 1267, 1269, 1270, 1272, 1274, 1275, 1277, 1279, 1280,
    1282, 1283, 1284, 1286, 1287, 1288, 1290, 1291, 1292, 1293, 1294, 1295, 1296, 1297, 1297, 1298,
    1299, 1300, 1300, 1301, 1302, 1302, 1303, 1303, 1303, 1304, 1304, 1304, 1304, 1304, 1305, 1305,
];

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Release,
    Attack,
    Decay,
    Sustain,
}

#[derive(Clone, Copy)]
struct Voice {
    /// as três últimas amostras do bloco anterior, e as 16 deste
    samples: [i16; 19],
    /// posição no bloco, com 12 bits de fração
    at: u32,
    /// o bloco de agora, e o cabeçalho dele
    block: u16,
    header: u8,
    /// amostras de silêncio depois de uma nota começar
    delay: u8,
    stage: Stage,
    env: i32,
    /// o envelope antes do corte, que o modo de ganho dobrado olha
    hidden: i32,
}

impl Voice {
    const OFF: Voice = Voice {
        samples: [0; 19],
        at: 0,
        block: 0,
        header: 0,
        delay: 0,
        stage: Stage::Release,
        env: 0,
        hidden: 0,
    };

    fn silent(&self) -> bool {
        self.env == 0 && self.stage == Stage::Release && self.delay == 0
    }

    /// Abre o bloco de 9 bytes em `self.block`.
    fn decode(&mut self, ram: &Ram<u8, 0x1_0000>) {
        self.samples.copy_within(16.., 0);
        let at = usize::from(self.block);
        self.header = ram.get(at);
        let (shift, filter) = (self.header >> 4, self.header >> 2 & 3);
        let (mut old, mut older) = (i32::from(self.samples[2]), i32::from(self.samples[1]));
        for k in 0..16 {
            let byte = ram.get(at + 1 + k / 2);
            let nibble = if k & 1 == 0 { byte } else { byte << 4 };
            let v = i32::from(nibble as i8) >> 4;
            let mut s = if shift <= 12 {
                v << shift >> 1
            } else {
                v >> 3 << 11
            };
            let p = older >> 1;
            match filter {
                0 => {}
                1 => s += (old >> 1) + (-old >> 5),
                2 => s += old - p + (p >> 4) + (old * -3 >> 6),
                _ => s += old - p + (old * -13 >> 7) + (p * 3 >> 4),
            }
            let s = (clamp(s) * 2) as i16;
            self.samples[3 + k] = s;
            (older, old) = (old, i32::from(s));
        }
    }

    /// O próximo valor do envelope e o ritmo dele, já com as mudanças de etapa que esse valor
    /// causa.
    fn next_env(&mut self, adsr: [u8; 2], gain: u8) -> (i32, u8) {
        loop {
            let mut env = self.env;
            let (data, rate);
            if adsr[0] & 0x80 != 0 {
                data = adsr[1];
                if self.stage == Stage::Attack {
                    rate = (adsr[0] & 15) * 2 + 1;
                    env += if rate < 31 { 0x20 } else { 0x400 };
                } else {
                    env -= 1;
                    env -= env >> 8;
                    rate = if self.stage == Stage::Decay {
                        (adsr[0] >> 3 & 14) + 16
                    } else {
                        data & 31
                    };
                }
            } else {
                data = gain;
                if gain & 0x80 == 0 {
                    (env, rate) = (i32::from(gain) * 16, 31);
                } else {
                    rate = gain & 31;
                    match gain >> 5 & 3 {
                        0 => env -= 0x20,
                        1 => {
                            env -= 1;
                            env -= env >> 8;
                        }
                        k => {
                            env += if k == 3 && self.hidden >= 0x600 {
                                8
                            } else {
                                0x20
                            }
                        }
                    }
                }
            }
            let stage = self.stage;
            if stage == Stage::Decay && env >> 8 == i32::from(data >> 5) {
                self.stage = Stage::Sustain;
            }
            let cut = env.clamp(0, 0x7FF);
            if stage == Stage::Attack && cut != env {
                self.stage = Stage::Decay;
            }
            if self.stage == stage || self.env == cut {
                self.hidden = env;
                return (cut, rate);
            }
            // a etapa mudou, e a conta passa a ser outra já na próxima amostra
            if stage == Stage::Attack && self.env < 0x7E0 {
                self.hidden = env;
                return (cut, rate);
            }
        }
    }
}

pub struct Dsp {
    pub regs: [u8; 128],
    voices: [Voice; 8],
    counter: u32,
    noise: u32,
    start: u8,
    echo_at: u16,
    echo_size: u16,
    history: [[i16; 8]; 2],
    history_at: usize,
    /// o que já foi tocado e ninguém buscou, esquerda e direita
    pub out: [[i16; 2]; OUT],
    pub n: usize,
}

/// registradores
const ENDX: usize = 0x7C;
const FLG: usize = 0x6C;

impl Dsp {
    pub const fn new() -> Self {
        let mut regs = [0; 128];
        regs[FLG] = 0xE0;
        Dsp {
            regs,
            voices: [Voice::OFF; 8],
            counter: 0,
            noise: 0x4000,
            start: 0,
            echo_at: 0,
            echo_size: 0,
            history: [[0; 8]; 2],
            history_at: 0,
            out: [[0; 2]; OUT],
            n: 0,
        }
    }

    pub fn reset(&mut self) {
        self.regs[FLG] = 0xE0;
        self.voices = [Voice::OFF; 8];
        self.start = 0;
    }

    pub fn write(&mut self, at: usize, v: u8) {
        self.regs[at] = v;
        match at {
            0x4C => self.start = v,
            // qualquer escrita limpa as marcas de fim
            ENDX => self.regs[ENDX] = 0,
            _ => {}
        }
    }

    /// Faltam quantas amostras, a partir de agora, para este ritmo andar.
    fn until(&self, rate: u8, passed: usize) -> usize {
        let period = u32::from(RATES[usize::from(rate)]);
        if period == 0 {
            return NEVER;
        }
        let offset = match rate {
            30 | 31 => 0,
            _ => u32::from(OFFSETS[usize::from(rate) % 3]),
        };
        let counter = self.counter + COUNTER - passed as u32;
        ((counter + offset) % period) as usize
    }

    /// Toca `n` amostras.
    pub fn run(&mut self, ram: &mut Ram<u8, 0x1_0000>, mut n: usize) {
        while n > 0 {
            let part = n.min(BATCH);
            self.batch(ram, part);
            n -= part;
        }
    }

    fn batch(&mut self, ram: &mut Ram<u8, 0x1_0000>, n: usize) {
        let reg = |at: usize| self.regs[at];
        let (flags, modulated, noisy, echoed) = (reg(FLG), reg(0x2D), reg(0x3D), reg(0x4D));
        let release = if flags & 0x80 != 0 { 0xFF } else { reg(0x5C) };
        let start = core::mem::take(&mut self.start);
        self.regs[ENDX] &= !start;

        let mut noise = [0i16; BATCH];
        if flags & 31 != 0 {
            let mut next = self.until(flags & 31, 0);
            for (i, s) in noise[..n].iter_mut().enumerate() {
                if i == next {
                    let feedback = self.noise << 13 ^ self.noise << 14;
                    self.noise = feedback & 0x4000 ^ self.noise >> 1;
                    next += usize::from(RATES[usize::from(flags & 31)]);
                }
                *s = (self.noise * 2) as i16;
            }
        } else {
            noise.fill((self.noise * 2) as i16);
        }

        let mut main = [[0i32; 2]; BATCH];
        let mut echo = [[0i32; 2]; BATCH];
        // a voz de agora e a anterior, que pode modular o tom dela
        let mut wave = [0i16; BATCH];
        for k in 0..8 {
            let bit = 1 << k;
            let v = &mut self.voices[k];
            if start & bit != 0 {
                *v = Voice {
                    delay: 5,
                    stage: Stage::Attack,
                    ..Voice::OFF
                };
            }
            if release & bit != 0 {
                v.stage = Stage::Release;
                if flags & 0x80 != 0 {
                    v.env = 0;
                }
            }
            if v.silent() {
                wave.fill(0);
                (self.regs[16 * k + 8], self.regs[16 * k + 9]) = (0, 0);
                continue;
            }
            let modulated = k > 0 && modulated & bit != 0;
            let noise = (noisy & bit != 0).then_some(&noise);
            self.voice(ram, k, &mut wave[..n], modulated, noise);
            let volume = [self.regs[16 * k], self.regs[16 * k + 1]].map(|v| i32::from(v as i8));
            for (m, &s) in main[..n].iter_mut().zip(&wave) {
                for (m, volume) in m.iter_mut().zip(volume) {
                    *m = clamp(*m + (i32::from(s) * volume >> 7));
                }
            }
            if echoed & bit != 0 {
                for (m, &s) in echo[..n].iter_mut().zip(&wave) {
                    for (m, volume) in m.iter_mut().zip(volume) {
                        *m = clamp(*m + (i32::from(s) * volume >> 7));
                    }
                }
            }
        }
        self.echo(ram, &mut main[..n], &echo[..n]);
        self.counter = (self.counter + COUNTER - n as u32) % COUNTER;
        let mute = flags & 0x40 != 0;
        for s in &main[..n] {
            if self.n == OUT {
                break;
            }
            self.out[self.n] = if mute { [0; 2] } else { s.map(|s| s as i16) };
            self.n += 1;
        }
    }

    /// Uma voz por um lote, já com o envelope. `wave` chega com a voz anterior.
    fn voice(
        &mut self,
        ram: &Ram<u8, 0x1_0000>,
        k: usize,
        wave: &mut [i16],
        modulated: bool,
        noise: Option<&[i16; BATCH]>,
    ) {
        let r: [u8; 8] = core::array::from_fn(|i| self.regs[16 * k + i]);
        let pitch = i32::from(u16::from_le_bytes([r[2], r[3] & 0x3F]));
        let (adsr, gain) = ([r[5], r[6]], r[7]);
        // o endereço desta amostra no diretório: onde começa e para onde volta
        let entry = usize::from(self.regs[0x5D]) * 256 + usize::from(r[4]) * 4;
        let word = |at: usize| u16::from_le_bytes([ram.get(at), ram.get(at + 1)]);
        let mut v = self.voices[k];
        let mut ended = false;
        let mut env = 0;
        let mut next = usize::MAX;
        let mut s = 0;
        if v.delay == 0 && v.stage != Stage::Release {
            let rate;
            (env, rate) = v.next_env(adsr, gain);
            next = self.until(rate, 0);
        }
        for (i, w) in wave.iter_mut().enumerate() {
            if v.delay > 0 {
                v.delay -= 1;
                *w = 0;
                if v.delay == 0 {
                    v.block = word(entry);
                    v.decode(ram);
                    if v.header & 3 == 1 {
                        (v.stage, v.env, ended) = (Stage::Release, 0, true);
                    }
                    if v.stage != Stage::Release {
                        let rate;
                        (env, rate) = v.next_env(adsr, gain);
                        next = i + 1 + self.until(rate, i + 1);
                    }
                }
                continue;
            }
            s = match noise {
                Some(noise) => i32::from(noise[i]),
                None => {
                    let at = (v.at >> 12) as usize;
                    let phase = (v.at >> 4 & 0xFF) as usize;
                    let x = &v.samples[at..at + 4];
                    let part = |g: usize, x: i16| i32::from(GAUSS[g]) * i32::from(x) >> 11;
                    let sum =
                        part(255 - phase, x[0]) + part(511 - phase, x[1]) + part(256 + phase, x[2]);
                    clamp(i32::from(sum as i16) + part(phase, x[3])) & !1
                }
            };
            s = s * v.env >> 11 & !1;
            let step = if modulated {
                pitch + ((i32::from(*w) >> 5) * pitch >> 10)
            } else {
                pitch
            };
            *w = s as i16;

            if v.stage == Stage::Release {
                v.env = (v.env - 8).max(0);
            } else if i == next {
                v.env = env;
                let rate;
                (env, rate) = v.next_env(adsr, gain);
                next = i + 1 + self.until(rate, i + 1);
            }

            v.at += step.clamp(0, 0x7FFF) as u32;
            if v.at >= 16 << 12 {
                v.at -= 16 << 12;
                if v.header & 1 != 0 {
                    ended = true;
                    v.block = word(entry + 2);
                } else {
                    v.block = v.block.wrapping_add(9);
                }
                v.decode(ram);
                if v.header & 3 == 1 {
                    (v.stage, v.env, ended) = (Stage::Release, 0, true);
                }
            }
        }
        self.voices[k] = v;
        self.regs[ENDX] |= u8::from(ended) << k;
        self.regs[16 * k + 8] = (v.env >> 4) as u8;
        self.regs[16 * k + 9] = (s >> 8) as u8;
    }

    /// Junta o eco à saída, e guarda o novo na memória.
    fn echo(&mut self, ram: &mut Ram<u8, 0x1_0000>, main: &mut [[i32; 2]], input: &[[i32; 2]]) {
        let reg = |at: usize| i32::from(self.regs[at] as i8);
        let main_volume = [reg(0x0C), reg(0x1C)];
        let echo_volume = [reg(0x2C), reg(0x3C)];
        let feedback = reg(0x0D);
        let filter: [i32; 8] = core::array::from_fn(|k| reg(16 * k + 15));
        let base = u16::from(self.regs[0x6D]) << 8;
        let write = self.regs[FLG] & 0x20 == 0;
        for (out, input) in main.iter_mut().zip(input) {
            let at = usize::from(base.wrapping_add(self.echo_at));
            let now = self.history_at;
            for side in 0..2 {
                let at = at + 2 * side;
                let old = i16::from_le_bytes([ram.get(at), ram.get(at + 1)]);
                let history = &mut self.history[side];
                history[now] = old >> 1;
                // o primeiro número do filtro é o da amostra mais velha
                let mut sum = 0;
                for (k, f) in filter[..7].iter().enumerate() {
                    sum += i32::from(history[now + 1 + k & 7]) * f >> 6;
                }
                let last = i32::from(history[now]) * filter[7] >> 6;
                let heard = clamp(i32::from(sum as i16) + i32::from(last as i16)) & !1;
                let volume = |s: i32, v: i32| i32::from((s * v >> 7) as i16);
                out[side] =
                    clamp(volume(out[side], main_volume[side]) + volume(heard, echo_volume[side]));
                if write {
                    let new = clamp(input[side] + volume(heard, feedback)) & !1;
                    let [low, high] = (new as i16).to_le_bytes();
                    ram.set(at, low);
                    ram.set(at + 1, high);
                }
            }
            self.history_at = now + 1 & 7;
            if self.echo_at == 0 {
                self.echo_size = u16::from(self.regs[0x7D] & 15) << 11;
            }
            self.echo_at += 4;
            if self.echo_at >= self.echo_size {
                self.echo_at = 0;
            }
        }
    }
}

impl Default for Dsp {
    fn default() -> Self {
        Self::new()
    }
}

fn clamp(v: i32) -> i32 {
    v.clamp(-0x8000, 0x7FFF)
}
