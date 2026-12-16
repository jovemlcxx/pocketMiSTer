//! O processador de som (SPC700), com os 64 KB dele, os três temporizadores e as quatro portas
//! que o ligam à CPU.
//!
//! Ele roda atrasado: só é posto em dia quando a CPU mexe numa porta, e no fim do quadro. O
//! sintetizador ([`crate::dsp`]) atrasa em relação a ele do mesmo jeito.
//!
//! O console tem uma ROM de 64 bytes que recebe o programa de som pelas portas. Aqui o protocolo
//! dela está escrito em Rust ([`Boot`]), e nenhum byte da Nintendo é preciso.

use crate::bus::Ram;
use crate::dsp::{Dsp, OUT};

/// amostras de som por segundo. O cristal do som é de 1,024 MHz (32000), mas os consoles de verdade
/// ficam um pouco acima, e é esse o número do Mesen.
pub const RATE: u64 = 32_040;
/// ciclos do SPC700, 32 por amostra, por pulso do cristal do console, em 32 bits de fração
const RATIO: u64 = (32 * RATE << 32) / CRYSTAL;
/// pulsos do cristal do console por segundo
pub const CRYSTAL: u64 = 21_477_272;

#[rustfmt::skip]
static CYCLES: [u8; 256] = [
    2,8,4,5,3,4,3,6,2,6,5,4,5,4,6,8,
    2,8,4,5,4,5,5,6,5,5,6,5,2,2,4,6,
    2,8,4,5,3,4,3,6,2,6,5,4,5,4,5,4,
    2,8,4,5,4,5,5,6,5,5,6,5,2,2,3,8,
    2,8,4,5,3,4,3,6,2,6,4,4,5,4,6,6,
    2,8,4,5,4,5,5,6,5,5,4,5,2,2,4,3,
    2,8,4,5,3,4,3,6,2,6,4,4,5,4,5,5,
    2,8,4,5,4,5,5,6,5,5,5,5,2,2,3,6,
    2,8,4,5,3,4,3,6,2,6,5,4,5,2,4,5,
    2,8,4,5,4,5,5,6,5,5,5,5,2,2,12,5,
    3,8,4,5,3,4,3,6,2,6,4,4,5,2,4,4,
    2,8,4,5,4,5,5,6,5,5,5,5,2,2,3,4,
    3,8,4,5,4,5,4,7,2,5,6,4,5,2,4,9,
    2,8,4,5,5,6,6,7,4,5,5,5,2,2,6,3,
    2,8,4,5,3,4,3,6,2,4,5,3,4,3,4,3,
    2,8,4,5,4,5,5,6,3,4,5,4,2,2,4,3,
];

/// Onde está o programa que recebe o som da CPU.
#[derive(Clone, Copy, PartialEq)]
enum Boot {
    /// já acabou: roda o programa do jogo
    Off,
    /// zera o começo da memória, com as portas ainda como estavam
    Clear,
    /// mostrou 0xAA e 0xBB, e espera o 0xCC
    Hello,
    /// espera a contagem começar do zero
    Zero,
    /// recebe bytes; o próximo é este
    Bytes(u8),
}

#[derive(Clone, Copy)]
struct Timer {
    on: bool,
    target: u8,
    /// pulsos contados desde a última vez que chegou ao alvo
    stage: u32,
    out: u8,
    /// pulsos já contados desde que o console ligou
    at: u32,
}

pub struct Spc<'a> {
    pub ram: Ram<'a, u8, 0x1_0000>,
    pub dsp: Dsp<'a>,
    a: u8,
    x: u8,
    y: u8,
    sp: u8,
    pc: u16,
    /// os bits do PSW, soltos: negativo é o bit 7 de `n`, e zero é `z == 0`
    n: u8,
    z: u8,
    c: bool,
    v: bool,
    h: bool,
    b: bool,
    i: bool,
    /// a página direta: 0 ou 0x100
    dp: u16,

    /// ciclos que faltam rodar (negativo: já passou), e a fração
    left: i32,
    frac: u32,
    time: u32,
    dsp_at: u32,
    input: [u8; 4],
    output: [u8; 4],
    timers: [Timer; 3],
    rom_on: bool,
    dsp_port: u8,
    boot: Boot,
    /// a partida já viu o sinal da CPU, e ainda não leu as outras portas
    seen: bool,
}

impl<'a> Spc<'a> {
    pub fn new(ram: &'a mut [u8; 0x1_0000], out: &'a mut [[i16; 2]; OUT]) -> Self {
        Spc {
            ram: Ram::new(ram),
            dsp: Dsp::new(out),
            a: 0,
            x: 0,
            y: 0,
            sp: 0xEF,
            pc: 0,
            n: 0,
            z: 1,
            c: false,
            v: false,
            h: false,
            b: false,
            i: false,
            dp: 0,
            left: 0,
            frac: 0,
            time: 0,
            dsp_at: 0,
            input: [0; 4],
            output: [0xAA, 0xBB, 0, 0],
            timers: [Timer {
                on: false,
                target: 0,
                stage: 0,
                out: 0,
                at: 0,
            }; 3],
            rom_on: true,
            dsp_port: 0,
            boot: Boot::Hello,
            seen: false,
        }
    }

    pub fn reset(&mut self) {
        self.dsp.reset();
        self.input = [0; 4];
        self.output = [0; 4];
        for t in &mut self.timers {
            t.on = false;
        }
        self.start_boot();
    }

    pub fn read_port(&self, k: usize) -> u8 {
        self.output[k & 3]
    }

    pub fn write_port(&mut self, k: usize, v: u8) {
        self.input[k & 3] = v;
    }

    /// Roda o tempo de `clocks` pulsos do cristal.
    pub fn run(&mut self, clocks: u32) {
        let t = u64::from(clocks) * RATIO + u64::from(self.frac);
        self.frac = t as u32;
        self.left += (t >> 32) as i32;
        while self.left > 0 {
            let cycles = if self.boot == Boot::Off {
                self.step()
            } else {
                self.receive()
            };
            self.left -= cycles;
            self.time = self.time.wrapping_add(cycles as u32);
        }
        // mais que isto e o sintetizador leria amostras que o programa já trocou
        if self.time.wrapping_sub(self.dsp_at) >= 64 * 32 {
            self.run_dsp();
        }
    }

    /// Põe o sintetizador em dia: uma amostra a cada 32 ciclos.
    pub fn run_dsp(&mut self) {
        let n = self.time.wrapping_sub(self.dsp_at) / 32;
        self.dsp_at = self.dsp_at.wrapping_add(32 * n);
        self.dsp.run(&mut self.ram, n as usize);
    }

    // ---- o programa de partida

    fn start_boot(&mut self) {
        for k in 0..0xF0 {
            self.ram.set(k, 0);
        }
        (self.boot, self.seen) = (Boot::Clear, false);
    }

    /// Um passo do protocolo da ROM de partida. Devolve os ciclos gastos.
    fn receive(&mut self) -> i32 {
        if self.boot == Boot::Clear {
            // 239 voltas de 10 ciclos, o tempo que a CPU tem para ver a última resposta
            self.seen = !self.seen;
            if self.seen {
                return 2390;
            }
            (self.output[0], self.output[1]) = (0xAA, 0xBB);
            self.boot = Boot::Hello;
            return 20;
        }
        // Os ciclos são os da rotina de verdade, instrução por instrução: a espera de cada estado,
        // e o tempo de ver o sinal até ler o dado. Há jogos que escrevem o sinal primeiro e o dado
        // logo depois, e a duração da carga decide em que quadro a música começa.
        let kick = self.input[0];
        let (called, wait, react) = match self.boot {
            Boot::Hello => (kick == 0xCC, 9, 30),
            Boot::Zero => (kick == 0, 7, 5),
            Boot::Bytes(y) => {
                let ahead = y.wrapping_sub(kick) as i8;
                (ahead <= 0, 11, if ahead == 0 { 8 } else { 33 })
            }
            Boot::Off | Boot::Clear => (false, 1, 0),
        };
        if !called {
            // nada muda até a CPU escrever de novo: todas as voltas da espera de uma vez
            return (self.left + wait - 1) / wait * wait;
        }
        self.seen = !self.seen;
        if self.seen {
            return react;
        }
        match self.boot {
            Boot::Zero => {
                self.boot = Boot::Bytes(0);
                0
            }
            Boot::Bytes(y) if kick == y => {
                let at = u16::from_le_bytes([self.ram.get(0), self.ram.get(1)]);
                self.ram
                    .set(usize::from(at.wrapping_add(u16::from(y))), self.input[1]);
                self.output[0] = y;
                self.boot = Boot::Bytes(y.wrapping_add(1));
                if y == 0xFF {
                    self.ram.set(1, self.ram.get(1).wrapping_add(1));
                    return 23;
                }
                17
            }
            // a partida, ou um número à frente do esperado: acabou este bloco
            _ => {
                self.next_block();
                8
            }
        }
    }

    /// O endereço do próximo bloco, ou o do programa, se a porta 1 for zero.
    fn next_block(&mut self) {
        self.ram.set(0, self.input[2]);
        self.ram.set(1, self.input[3]);
        self.output[0] = self.input[0];
        if self.input[1] != 0 {
            self.boot = Boot::Zero;
            return;
        }
        self.boot = Boot::Off;
        (self.a, self.x, self.y, self.sp) = (0, 0, 0, 0xEF);
        (self.dp, self.n, self.z) = (0, 0, 0);
        self.jump(u16::from_le_bytes([self.input[2], self.input[3]]));
    }

    // ---- temporizadores

    /// O tempo em pulsos do temporizador `k`: 8 kHz os dois primeiros, 64 kHz o último.
    fn sync_timer(&mut self, k: usize) {
        let shift = if k == 2 { 4 } else { 7 };
        let now = self.time >> shift;
        let t = &mut self.timers[k];
        let passed = now.wrapping_sub(t.at) & u32::MAX >> shift;
        t.at = now;
        if t.on {
            t.stage += passed;
            let target = full(t.target);
            t.out = t.out.wrapping_add((t.stage / target) as u8) & 15;
            t.stage %= target;
        }
    }

    // ---- memória

    fn read(&mut self, at: u16) -> u8 {
        if at & 0xFFF0 != 0xF0 {
            // o vetor de partida, no fim da ROM: há programas que recomeçam a carga por ele
            if at >= 0xFFFE && self.rom_on {
                return 0xFFC0u16.to_le_bytes()[usize::from(at & 1)];
            }
            return self.ram.get(usize::from(at));
        }
        match at & 15 {
            2 => self.dsp_port,
            3 => {
                self.run_dsp();
                self.dsp.regs[usize::from(self.dsp_port & 0x7F)]
            }
            k @ 4..=7 => self.input[usize::from(k - 4)],
            8 | 9 => self.ram.get(usize::from(at)),
            k @ 13..=15 => {
                let k = usize::from(k - 13);
                self.sync_timer(k);
                core::mem::take(&mut self.timers[k].out)
            }
            _ => 0,
        }
    }

    fn write(&mut self, at: u16, v: u8) {
        self.ram.set(usize::from(at), v);
        if at & 0xFFF0 != 0xF0 {
            return;
        }
        match at & 15 {
            1 => {
                for k in 0..3 {
                    self.sync_timer(k);
                    let (on, t) = (v >> k & 1 != 0, &mut self.timers[k]);
                    if on && !t.on {
                        (t.stage, t.out) = (0, 0);
                    }
                    t.on = on;
                }
                if v & 0x10 != 0 {
                    (self.input[0], self.input[1]) = (0, 0);
                }
                if v & 0x20 != 0 {
                    (self.input[2], self.input[3]) = (0, 0);
                }
                self.rom_on = v & 0x80 != 0;
            }
            2 => self.dsp_port = v,
            3 if self.dsp_port < 0x80 => {
                self.run_dsp();
                self.dsp.write(usize::from(self.dsp_port), v);
            }
            k @ 4..=7 => self.output[usize::from(k - 4)] = v,
            k @ 10..=12 => {
                let k = usize::from(k - 10);
                self.sync_timer(k);
                self.timers[k].target = v;
            }
            _ => {}
        }
    }

    #[inline(always)]
    fn next(&mut self) -> u8 {
        let v = self.ram.get(usize::from(self.pc));
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn next16(&mut self) -> u16 {
        let low = self.next();
        u16::from_le_bytes([low, self.next()])
    }

    /// Endereço na página direta.
    fn direct(&self, at: u8) -> u16 {
        self.dp | u16::from(at)
    }

    fn next_direct(&mut self) -> u16 {
        let at = self.next();
        self.direct(at)
    }

    /// 16 bits da página direta, sem sair dela.
    fn read_word(&mut self, at: u8) -> u16 {
        let low = self.read(self.direct(at));
        u16::from_le_bytes([low, self.read(self.direct(at.wrapping_add(1)))])
    }

    fn write_word(&mut self, at: u8, v: u16) {
        self.write(self.direct(at), v as u8);
        self.write(self.direct(at.wrapping_add(1)), (v >> 8) as u8);
    }

    fn push(&mut self, v: u8) {
        self.ram.set(0x100 | usize::from(self.sp), v);
        self.sp = self.sp.wrapping_sub(1);
    }

    fn pop(&mut self) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        self.ram.get(0x100 | usize::from(self.sp))
    }

    fn jump(&mut self, pc: u16) {
        self.pc = pc;
        if pc >= 0xFFC0 && self.rom_on {
            self.start_boot();
        }
    }

    fn call(&mut self, pc: u16) {
        let [low, high] = self.pc.to_le_bytes();
        self.push(high);
        self.push(low);
        self.jump(pc);
    }

    // ---- contas

    fn nz(&mut self, v: u8) -> u8 {
        (self.n, self.z) = (v, v);
        v
    }

    fn nz16(&mut self, v: u16) {
        self.n = (v >> 8) as u8;
        self.z = u8::from(v != 0);
    }

    fn psw(&self) -> u8 {
        self.n & 0x80
            | u8::from(self.v) << 6
            | u8::from(self.dp != 0) << 5
            | u8::from(self.b) << 4
            | u8::from(self.h) << 3
            | u8::from(self.i) << 2
            | u8::from(self.z == 0) << 1
            | u8::from(self.c)
    }

    fn set_psw(&mut self, v: u8) {
        self.n = v;
        self.v = v & 0x40 != 0;
        self.dp = u16::from(v & 0x20) << 3;
        self.b = v & 0x10 != 0;
        self.h = v & 8 != 0;
        self.i = v & 4 != 0;
        self.z = !v & 2;
        self.c = v & 1 != 0;
    }

    fn adc(&mut self, a: u8, b: u8) -> u8 {
        let sum = u16::from(a) + u16::from(b) + u16::from(self.c);
        let r = sum as u8;
        self.c = sum > 0xFF;
        self.v = !(a ^ b) & (a ^ r) & 0x80 != 0;
        self.h = (a ^ b ^ r) & 0x10 != 0;
        self.nz(r)
    }

    fn compare(&mut self, a: u8, b: u8) {
        self.c = a >= b;
        self.nz(a.wrapping_sub(b));
    }

    /// As seis contas das colunas 4 a 9, pela ordem dos códigos. Comparar devolve o próprio `a`.
    fn alu(&mut self, op: u8, a: u8, b: u8) -> u8 {
        match op >> 5 {
            0 => self.nz(a | b),
            1 => self.nz(a & b),
            2 => self.nz(a ^ b),
            3 => {
                self.compare(a, b);
                a
            }
            4 => self.adc(a, b),
            _ => self.adc(a, !b),
        }
    }

    /// Deslocar, somar ou subtrair 1 (colunas B e C), pela ordem dos códigos.
    fn shift(&mut self, op: u8, v: u8) -> u8 {
        let carry = u8::from(self.c);
        let r = match op >> 5 {
            0 | 1 => {
                self.c = v & 0x80 != 0;
                v << 1 | if op >> 5 == 1 { carry } else { 0 }
            }
            2 | 3 => {
                self.c = v & 1 != 0;
                v >> 1 | if op >> 5 == 3 { carry << 7 } else { 0 }
            }
            4 => v.wrapping_sub(1),
            _ => v.wrapping_add(1),
        };
        self.nz(r)
    }

    /// O endereço das colunas 4 a 7.
    fn operand(&mut self, op: u8) -> u16 {
        let odd = op & 0x10 != 0;
        match (op & 3, odd) {
            (0, false) => self.next_direct(),
            (0, true) => {
                let at = self.next().wrapping_add(self.x);
                self.direct(at)
            }
            (1, false) => self.next16(),
            (1, true) => self.next16().wrapping_add(u16::from(self.x)),
            (2, false) => self.direct(self.x),
            (2, true) => self.next16().wrapping_add(u16::from(self.y)),
            (_, false) => {
                let at = self.next().wrapping_add(self.x);
                self.read_word(at)
            }
            (_, true) => {
                let at = self.next();
                self.read_word(at).wrapping_add(u16::from(self.y))
            }
        }
    }

    /// Desvia se `taken`. Devolve os ciclos a mais.
    fn branch(&mut self, taken: bool) -> i32 {
        let offset = self.next() as i8;
        if !taken {
            return 0;
        }
        self.pc = self.pc.wrapping_add(offset as u16);
        2
    }

    /// Um bit de memória: endereço de 13 bits e o número do bit.
    fn bit_operand(&mut self) -> (u16, u8) {
        let w = self.next16();
        (w & 0x1FFF, (w >> 13) as u8)
    }

    /// O programa está parado num laço de duas instruções, uma leitura e o desvio que acabou de
    /// voltar a ela? Devolve quantos ciclos dá para pular sem que a leitura mude.
    fn idle(&mut self) -> i32 {
        let (op, at) = (
            self.ram.get(usize::from(self.pc)),
            self.ram.get(usize::from(self.pc.wrapping_add(1))),
        );
        if self.dp != 0 || self.left <= 0 {
            return 0;
        }
        match (op, at) {
            // esperando um temporizador
            (0xE4 | 0xEB | 0xF8, 0xFD..=0xFF) => {
                let k = usize::from(at - 0xFD);
                self.sync_timer(k);
                let t = &self.timers[k];
                if t.out != 0 {
                    return 0;
                }
                let period = if k == 2 { 16 } else { 128 };
                let wait = if t.on {
                    ((full(t.target) - t.stage) * period - self.time % period) as i32
                } else {
                    i32::MAX
                };
                wait.min(self.left) / 7 * 7
            }
            // esperando a CPU
            (0xE4 | 0xEB | 0xF8 | 0x64 | 0x7E | 0x3E, 0xF4..=0xF7) => self.left,
            _ => 0,
        }
    }

    /// Roda uma instrução e devolve os ciclos dela.
    fn step(&mut self) -> i32 {
        let op = self.next();
        let mut cycles = i32::from(CYCLES[usize::from(op)]);
        let odd = op & 0x10 != 0;
        match op & 15 {
            0 => match op >> 4 {
                0 => {}
                2 => self.dp = 0,
                4 => self.dp = 0x100,
                6 => self.c = false,
                8 => self.c = true,
                10 => self.i = true,
                12 => self.i = false,
                14 => (self.v, self.h) = (false, false),
                k => {
                    let taken = match k {
                        1 => self.n & 0x80 == 0,
                        3 => self.n & 0x80 != 0,
                        5 => !self.v,
                        7 => self.v,
                        9 => !self.c,
                        11 => self.c,
                        13 => self.z != 0,
                        _ => self.z == 0,
                    };
                    let back = self.ram.get(usize::from(self.pc)) == 0xFC;
                    cycles += self.branch(taken);
                    if taken && back && k >= 13 {
                        cycles += self.idle();
                    }
                }
            },
            1 => {
                let vector = 0xFFDE - 2 * usize::from(op >> 4);
                let to = u16::from_le_bytes([self.ram.get(vector), self.ram.get(vector + 1)]);
                self.call(to);
            }
            2 => {
                let at = self.next_direct();
                let (v, bit) = (self.read(at), 1 << (op >> 5));
                self.write(at, if odd { v & !bit } else { v | bit });
            }
            3 => {
                let at = self.next_direct();
                let set = self.read(at) >> (op >> 5) & 1 != 0;
                cycles += self.branch(set != odd);
            }
            4..=7 if op < 0xC0 => {
                let at = self.operand(op);
                let v = self.read(at);
                self.a = self.alu(op, self.a, v);
            }
            4..=7 if op < 0xE0 => {
                let at = self.operand(op);
                self.write(at, self.a);
            }
            4..=7 => {
                let at = self.operand(op);
                let v = self.read(at);
                self.a = self.nz(v);
            }
            8 if op < 0xC0 && !odd => {
                let v = self.next();
                self.a = self.alu(op, self.a, v);
            }
            8 | 9 if op < 0xC0 => {
                let (to, b) = if op & 0x1F == 0x19 {
                    (self.direct(self.x), self.read(self.direct(self.y)))
                } else {
                    let from = self.next();
                    let b = if op & 1 != 0 {
                        self.read(self.direct(from))
                    } else {
                        from
                    };
                    (self.next_direct(), b)
                };
                let a = self.read(to);
                let r = self.alu(op, a, b);
                if op >> 5 != 3 {
                    self.write(to, r);
                }
            }
            11 | 12 if op < 0xC0 => {
                if op & 0x1F == 0x1C {
                    self.a = self.shift(op, self.a);
                } else {
                    let at = if op & 15 == 12 {
                        self.next16()
                    } else {
                        self.operand(op & 0x10)
                    };
                    let v = self.read(at);
                    let r = self.shift(op, v);
                    self.write(at, r);
                }
            }
            _ => cycles += self.step_other(op),
        }
        cycles
    }

    /// As instruções que não seguem o desenho da tabela.
    fn step_other(&mut self, op: u8) -> i32 {
        match op {
            0xC8 => {
                let v = self.next();
                self.compare(self.x, v);
            }
            0xAD => {
                let v = self.next();
                self.compare(self.y, v);
            }
            0x1E | 0x3E | 0x5E | 0x7E => {
                let at = if op & 0x20 == 0 {
                    self.next16()
                } else {
                    self.next_direct()
                };
                let v = self.read(at);
                let r = if op & 0x40 == 0 { self.x } else { self.y };
                self.compare(r, v);
            }
            0xC9 | 0xCC => {
                let at = self.next16();
                self.write(at, if op == 0xC9 { self.x } else { self.y });
            }
            0xD8 | 0xCB => {
                let at = self.next_direct();
                self.write(at, if op == 0xD8 { self.x } else { self.y });
            }
            0xD9 => {
                let at = self.next().wrapping_add(self.y);
                self.write(self.direct(at), self.x);
            }
            0xDB => {
                let at = self.next().wrapping_add(self.x);
                self.write(self.direct(at), self.y);
            }
            0xE8 => {
                let v = self.next();
                self.a = self.nz(v);
            }
            0xCD => {
                let v = self.next();
                self.x = self.nz(v);
            }
            0x8D => {
                let v = self.next();
                self.y = self.nz(v);
            }
            0xE9 | 0xF8 | 0xF9 => {
                let at = match op {
                    0xE9 => self.next16(),
                    0xF8 => self.next_direct(),
                    _ => {
                        let at = self.next().wrapping_add(self.y);
                        self.direct(at)
                    }
                };
                let v = self.read(at);
                self.x = self.nz(v);
            }
            0xEB | 0xEC | 0xFB => {
                let at = match op {
                    0xEC => self.next16(),
                    0xEB => self.next_direct(),
                    _ => {
                        let at = self.next().wrapping_add(self.x);
                        self.direct(at)
                    }
                };
                let v = self.read(at);
                self.y = self.nz(v);
            }
            0x0A | 0x2A | 0x4A | 0x6A | 0x8A | 0xAA => {
                let (at, bit) = self.bit_operand();
                let m = self.read(at) >> bit & 1 != 0;
                self.c = match op {
                    0x0A => self.c | m,
                    0x2A => self.c | !m,
                    0x4A => self.c & m,
                    0x6A => self.c & !m,
                    0x8A => self.c ^ m,
                    _ => m,
                };
            }
            0xCA | 0xEA => {
                let (at, bit) = self.bit_operand();
                let v = self.read(at);
                let r = if op == 0xEA {
                    v ^ 1 << bit
                } else {
                    v & !(1 << bit) | u8::from(self.c) << bit
                };
                self.write(at, r);
            }
            0x1A | 0x3A => {
                let at = self.next();
                let v = self.read_word(at);
                let v = if op == 0x1A {
                    v.wrapping_sub(1)
                } else {
                    v.wrapping_add(1)
                };
                self.write_word(at, v);
                self.nz16(v);
            }
            0x5A | 0x7A | 0x9A => {
                let at = self.next();
                let (ya, v) = (self.ya(), self.read_word(at));
                if op == 0x5A {
                    self.c = ya >= v;
                    self.nz16(ya.wrapping_sub(v));
                } else {
                    let v = if op == 0x9A { !v } else { v };
                    self.c = op == 0x9A;
                    let low = self.adc(ya as u8, v as u8);
                    let high = self.adc((ya >> 8) as u8, (v >> 8) as u8);
                    (self.a, self.y) = (low, high);
                    self.nz16(self.ya());
                }
            }
            0xBA => {
                let at = self.next();
                let v = self.read_word(at);
                [self.a, self.y] = v.to_le_bytes();
                self.nz16(v);
            }
            0xDA => {
                let at = self.next();
                self.write_word(at, self.ya());
            }
            0xFA | 0x8F => {
                let from = self.next();
                let v = if op == 0xFA {
                    self.read(self.direct(from))
                } else {
                    from
                };
                let to = self.next_direct();
                self.write(to, v);
            }
            0xDC => self.y = self.shift(0x80, self.y),
            0xFC => self.y = self.shift(0xA0, self.y),
            0x1D => self.x = self.shift(0x80, self.x),
            0x3D => self.x = self.shift(0xA0, self.x),
            0x0D => self.push(self.psw()),
            0x2D => self.push(self.a),
            0x4D => self.push(self.x),
            0x6D => self.push(self.y),
            0x8E => {
                let v = self.pop();
                self.set_psw(v);
            }
            0xAE => self.a = self.pop(),
            0xCE => self.x = self.pop(),
            0xEE => self.y = self.pop(),
            0x5D => self.x = self.nz(self.a),
            0x7D => self.a = self.nz(self.x),
            0x9D => self.x = self.nz(self.sp),
            0xBD => self.sp = self.x,
            0xDD => self.a = self.nz(self.y),
            0xFD => self.y = self.nz(self.a),
            0xED => self.c = !self.c,
            0x0E | 0x4E => {
                let at = self.next16();
                let v = self.read(at);
                self.nz(self.a.wrapping_sub(v));
                self.write(at, if op == 0x0E { v | self.a } else { v & !self.a });
            }
            0x2E | 0xDE => {
                let mut at = self.next();
                if op == 0xDE {
                    at = at.wrapping_add(self.x);
                }
                let v = self.read(self.direct(at));
                return self.branch(v != self.a);
            }
            0x6E => {
                let at = self.next_direct();
                let v = self.read(at).wrapping_sub(1);
                self.write(at, v);
                return self.branch(v != 0);
            }
            0xFE => {
                self.y = self.y.wrapping_sub(1);
                return self.branch(self.y != 0);
            }
            0x9E => self.divide(),
            0xCF => {
                let r = u16::from(self.y) * u16::from(self.a);
                [self.a, self.y] = r.to_le_bytes();
                self.nz(self.y);
            }
            0xBE => {
                if !self.c || self.a > 0x99 {
                    self.a = self.a.wrapping_sub(0x60);
                    self.c = false;
                }
                if !self.h || self.a & 15 > 9 {
                    self.a = self.a.wrapping_sub(6);
                }
                self.nz(self.a);
            }
            0xDF => {
                if self.c || self.a > 0x99 {
                    self.a = self.a.wrapping_add(0x60);
                    self.c = true;
                }
                if self.h || self.a & 15 > 9 {
                    self.a = self.a.wrapping_add(6);
                }
                self.nz(self.a);
            }
            0x9F => self.a = self.nz(self.a.rotate_left(4)),
            0xAF => {
                self.write(self.direct(self.x), self.a);
                self.x = self.x.wrapping_add(1);
            }
            0xBF => {
                let v = self.read(self.direct(self.x));
                self.a = self.nz(v);
                self.x = self.x.wrapping_add(1);
            }
            0x0F => {
                let psw = self.psw();
                let to = u16::from_le_bytes([self.ram.get(0xFFDE), self.ram.get(0xFFDF)]);
                self.call(to);
                self.push(psw);
                (self.b, self.i) = (true, false);
            }
            0x1F => {
                let at = usize::from(self.next16().wrapping_add(u16::from(self.x)));
                let to = u16::from_le_bytes([self.ram.get(at), self.ram.get(at + 1)]);
                self.jump(to);
            }
            0x2F => {
                self.branch(true);
            }
            0x3F => {
                let to = self.next16();
                self.call(to);
            }
            0x4F => {
                let to = 0xFF00 | u16::from(self.next());
                self.call(to);
            }
            0x5F => {
                let to = self.next16();
                self.jump(to);
            }
            0x6F | 0x7F => {
                if op == 0x7F {
                    let v = self.pop();
                    self.set_psw(v);
                }
                let low = self.pop();
                let to = u16::from_le_bytes([low, self.pop()]);
                self.jump(to);
            }
            // SLEEP e STOP: nada acorda este processador
            _ => {
                self.pc = self.pc.wrapping_sub(1);
                return self.left.max(0);
            }
        }
        0
    }

    fn ya(&self) -> u16 {
        u16::from_le_bytes([self.a, self.y])
    }

    /// DIV YA,X, com o resultado que o chip dá quando ele não cabe em 8 bits.
    fn divide(&mut self) {
        let (ya, x) = (u32::from(self.ya()), u32::from(self.x));
        self.v = self.y >= self.x;
        self.h = self.y & 15 >= self.x & 15;
        let (q, r) = if u32::from(self.y) < x << 1 {
            (ya / x, ya % x)
        } else {
            let over = ya - (x << 9);
            (255 - over / (256 - x), x + over % (256 - x))
        };
        (self.a, self.y) = (q as u8, r as u8);
        self.nz(self.a);
    }
}

/// O alvo de um temporizador: 0 vale 256.
fn full(target: u8) -> u32 {
    if target == 0 { 256 } else { u32::from(target) }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::boxed::Box;

    fn machine(program: &[u8]) -> Spc<'static> {
        let ram = Box::leak(Box::new([0u8; 0x1_0000]));
        ram[0x200..0x200 + program.len()].copy_from_slice(program);
        let mut spc = Spc::new(ram, Box::leak(Box::new([[0; 2]; OUT])));
        (spc.boot, spc.pc) = (Boot::Off, 0x200);
        spc
    }

    #[test]
    fn receives_a_program_through_the_ports() {
        let mut spc = machine(&[]);
        spc.reset();
        let wait = |spc: &mut Spc, k: usize, v: u8| {
            for _ in 0..2000 {
                spc.run(60);
                if spc.read_port(k) == v {
                    return;
                }
            }
            panic!("a porta {k} não chegou a {v:02x}");
        };
        wait(&mut spc, 0, 0xAA);
        wait(&mut spc, 1, 0xBB);
        // 300 bytes em 0x300: passa da volta do contador
        let program: std::vec::Vec<u8> = (0..300).map(|k| (k * 7) as u8).collect();
        for (k, v) in [(1, 1), (2, 0x00), (3, 0x03), (0, 0xCC)] {
            spc.write_port(k, v);
        }
        wait(&mut spc, 0, 0xCC);
        for (k, &v) in program.iter().enumerate() {
            spc.write_port(1, v);
            spc.write_port(0, k as u8);
            wait(&mut spc, 0, k as u8);
        }
        // o programa em 0x200: MOV $F5,#0x77 ; BRA -2
        spc.ram.all_mut()[0x200..0x205].copy_from_slice(&[0x8F, 0x77, 0xF5, 0x2F, 0xFE]);
        let end = (program.len() as u8).wrapping_add(1);
        for (k, v) in [(1, 0), (2, 0x00), (3, 0x02), (0, end)] {
            spc.write_port(k, v);
        }
        wait(&mut spc, 1, 0x77);
        assert_eq!(&spc.ram.all()[0x300..0x300 + 300], &program[..]);
    }

    #[test]
    fn a_program_restarts_the_loader_through_its_vector() {
        // MOV X,#0 ; MOV A,$FFFE ; MOV $12,A ; MOV A,$FFFF ; MOV $13,A ; JMP [$0012+X]
        let mut spc = machine(&[
            0xCD, 0, 0xE5, 0xFE, 0xFF, 0xC4, 0x12, 0xE5, 0xFF, 0xFF, 0xC4, 0x13, 0x1F, 0x12, 0,
        ]);
        spc.rom_on = true;
        for _ in 0..2000 {
            spc.run(60);
        }
        assert_eq!((spc.read_port(0), spc.read_port(1)), (0xAA, 0xBB));
    }

    #[test]
    fn a_skipped_wait_ends_on_the_same_cycle() {
        // conta em $10 as voltas do temporizador 0; a segunda versão tem um NOP no laço, e por
        // isso roda sem pulo nenhum
        let start = [0x8F, 10, 0xFA, 0x8F, 1, 0xF1];
        let count = |wait: &[u8]| {
            let mut program = start.to_vec();
            program.extend_from_slice(wait);
            program.extend_from_slice(&[0xAB, 0x10, 0x2F, (-(wait.len() as i8) - 4) as u8]);
            let mut spc = machine(&program);
            for _ in 0..1000 {
                spc.run(5000);
            }
            spc.ram.get(0x10)
        };
        let skipped = count(&[0xEB, 0xFD, 0xF0, 0xFC]);
        // 5 milhões de pulsos são 238 mil ciclos, e cada volta leva 1280
        assert_eq!(skipped, 186);
        assert_eq!(count(&[0xEB, 0xFD, 0x00, 0xF0, 0xFB]), skipped);
    }

    #[test]
    fn divides_like_the_chip() {
        let mut spc = machine(&[]);
        for (ya, x, a, y) in [
            (0x0064, 7, 14, 2),
            (0x1234, 0x56, 54, 16),
            (0xFFFF, 0, 0, 255),
        ] {
            [spc.a, spc.y] = u16::to_le_bytes(ya);
            spc.x = x;
            spc.divide();
            assert_eq!((spc.a, spc.y), (a, y), "{ya:04x} / {x:02x}");
        }
    }
}
