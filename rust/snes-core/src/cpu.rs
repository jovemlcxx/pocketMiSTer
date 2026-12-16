//! O 65816, o processador principal do SNES: uma instrução por chamada, somando no relógio da
//! linha ([`Bus::clk`]) os ciclos de cada acesso à memória e os internos ([`Bus::idle`]).
//!
//! As 120 instruções de conta com o acumulador (ORA, AND, EOR, ADC, STA, LDA, CMP e SBC, em 15
//! endereçamentos) passam por dois saltos, o do endereçamento e o da conta: um braço para cada
//! uma não caberia na RAM da placa.
//!
//! Um laço que só espera (lê a mesma memória e desvia para trás com tudo igual) pula direto para
//! o próximo evento da linha, em voltas inteiras: o resultado é o mesmo de rodar todas elas.

use crate::bus::Bus;

/// máscaras do endereço do segundo byte de um acesso de 16 bits
const BANK0: u32 = 0xFFFF;
const ANY: u32 = 0xFF_FFFF;

/// bits do registrador P
mod flag {
    pub const C: u8 = 1;
    pub const Z: u8 = 2;
    pub const I: u8 = 4;
    pub const D: u8 = 8;
    pub const X: u8 = 16;
    pub const M: u8 = 32;
    pub const V: u8 = 64;
    pub const N: u8 = 128;
}

pub struct Cpu {
    pub a: u16,
    pub x: u16,
    pub y: u16,
    pub s: u16,
    pub d: u16,
    pub pc: u16,
    /// os bancos, já deslocados para o lugar deles no endereço
    pub pb: u32,
    pub db: u32,
    /// os bits N e Z: N é o bit 15 (ou o 16), Z é os 16 de baixo em zero
    nz: u32,
    c: u32,
    v: bool,
    pub m8: bool,
    pub x8: bool,
    pub e: bool,
    decimal: bool,
    pub irq_off: bool,
    /// parada em WAI, até uma interrupção, ou em STP, até o reset
    pub waiting: bool,
    pub stopped: bool,
    spin: Spin,
}

/// O último desvio curto para trás, para achar os laços de espera.
#[derive(Clone, Copy)]
struct Spin {
    target: u32,
    clk: u32,
    regs: (u16, u16, u16, u32, u32),
    /// o laço já foi lido, e só espera
    checked: bool,
    only_waits: bool,
}

impl Spin {
    const NONE: Spin = Spin {
        target: u32::MAX,
        clk: 0,
        regs: (0, 0, 0, 0, 0),
        checked: false,
        only_waits: false,
    };
}

impl Cpu {
    pub const fn new() -> Self {
        Cpu {
            a: 0,
            x: 0,
            y: 0,
            s: 0x01FF,
            d: 0,
            pc: 0,
            pb: 0,
            db: 0,
            nz: 1,
            c: 0,
            v: false,
            m8: true,
            x8: true,
            e: true,
            decimal: false,
            irq_off: true,
            waiting: false,
            stopped: false,
            spin: Spin::NONE,
        }
    }

    pub fn reset(&mut self, b: &mut Bus) {
        *self = Cpu::new();
        self.pc = b.read16(0xFFFC, BANK0) as u16;
    }

    pub fn p(&self) -> u8 {
        let bit = |on: bool, f: u8| if on { f } else { 0 };
        bit(self.c != 0, flag::C)
            | bit(self.nz & 0xFFFF == 0, flag::Z)
            | bit(self.irq_off, flag::I)
            | bit(self.decimal, flag::D)
            | bit(self.x8, flag::X)
            | bit(self.m8, flag::M)
            | bit(self.v, flag::V)
            | bit(self.nz & 0x1_8000 != 0, flag::N)
    }

    #[inline(never)]
    fn set_p(&mut self, b: &mut Bus, p: u8) {
        self.c = u32::from(p & flag::C);
        self.set_n_z(p & flag::N != 0, p & flag::Z != 0);
        self.v = p & flag::V != 0;
        self.decimal = p & flag::D != 0;
        let was_off = self.irq_off;
        self.irq_off = p & flag::I != 0;
        self.m8 = self.e || p & flag::M != 0;
        self.x8 = self.e || p & flag::X != 0;
        if self.x8 {
            self.x &= 0xFF;
            self.y &= 0xFF;
        }
        if was_off && !self.irq_off {
            // uma interrupção pode estar esperando
            b.poke();
        }
    }

    #[inline(always)]
    fn set_n_z(&mut self, n: bool, z: bool) {
        self.nz = match (n, z) {
            (false, false) => 1,
            (true, false) => 0x8000,
            (false, true) => 0,
            (true, true) => 0x1_0000,
        };
    }

    /// N e Z do valor `v`, de 8 bits se `narrow`.
    #[inline(always)]
    fn nz_of(&mut self, v: u32, narrow: bool) {
        self.nz = if narrow { (v & 0xFF) << 8 } else { v & 0xFFFF };
    }

    #[inline(always)]
    fn set_a(&mut self, v: u32) {
        if self.m8 {
            self.a = self.a & 0xFF00 | v as u16 & 0xFF;
        } else {
            self.a = v as u16;
        }
        self.nz_of(v, self.m8);
    }

    #[inline(always)]
    fn set_x(&mut self, v: u32) {
        self.x = if self.x8 { v & 0xFF } else { v } as u16;
        self.nz_of(v, self.x8);
    }

    #[inline(always)]
    fn set_y(&mut self, v: u32) {
        self.y = if self.x8 { v & 0xFF } else { v } as u16;
        self.nz_of(v, self.x8);
    }

    /// o acumulador na largura de agora
    #[inline(always)]
    fn a_now(&self) -> u32 {
        u32::from(self.a) & if self.m8 { 0xFF } else { 0xFFFF }
    }

    #[inline(always)]
    fn read(&mut self, b: &mut Bus, at: u32, narrow: bool, wrap: u32) -> u32 {
        if narrow {
            b.read8(at)
        } else {
            b.read16(at, wrap)
        }
    }

    #[inline(always)]
    fn write(&mut self, b: &mut Bus, at: u32, v: u32, narrow: bool, wrap: u32) {
        if narrow {
            b.write8(at, v);
        } else {
            b.write16(at, v, wrap);
        }
    }

    // ---- pilha

    #[inline(always)]
    fn move_s(&mut self, n: u16) {
        self.s = self.s.wrapping_add(n);
        if self.e {
            self.s = 0x0100 | self.s & 0xFF;
        }
    }

    #[inline(never)]
    fn push8(&mut self, b: &mut Bus, v: u32) {
        b.write8(u32::from(self.s), v);
        self.move_s(0xFFFF);
    }

    #[inline(never)]
    fn push16(&mut self, b: &mut Bus, v: u32) {
        if self.e {
            self.push8(b, v >> 8);
            self.push8(b, v);
            return;
        }
        b.write16(u32::from(self.s.wrapping_sub(1)), v, BANK0);
        self.s = self.s.wrapping_sub(2);
    }

    #[inline(never)]
    fn pull8(&mut self, b: &mut Bus) -> u32 {
        self.move_s(1);
        b.read8(u32::from(self.s))
    }

    #[inline(never)]
    fn pull16(&mut self, b: &mut Bus) -> u32 {
        if self.e {
            let low = self.pull8(b);
            return low | self.pull8(b) << 8;
        }
        let v = b.read16(u32::from(self.s.wrapping_add(1)), BANK0);
        self.s = self.s.wrapping_add(2);
        v
    }

    fn push(&mut self, b: &mut Bus, v: u32, narrow: bool) {
        if narrow {
            self.push8(b, v);
        } else {
            self.push16(b, v);
        }
    }

    fn pull(&mut self, b: &mut Bus, narrow: bool) -> u32 {
        if narrow {
            self.pull8(b)
        } else {
            self.pull16(b)
        }
    }

    // ---- endereçamentos: cada um devolve o endereço e soma os ciclos internos dele

    #[inline(always)]
    fn dp(&self, b: &mut Bus, ins: u32) -> u32 {
        if self.d & 0xFF != 0 {
            b.clk += b.idle;
        }
        u32::from(self.d.wrapping_add(ins as u16 >> 8))
    }

    #[inline(always)]
    fn dp_index(&self, b: &mut Bus, ins: u32, index: u16) -> u32 {
        b.clk += b.idle;
        let o = ins as u16 >> 8;
        if self.d & 0xFF != 0 {
            b.clk += b.idle;
        } else if self.e {
            return u32::from(self.d | o.wrapping_add(index) & 0xFF);
        }
        u32::from(self.d.wrapping_add(o).wrapping_add(index))
    }

    #[inline(always)]
    fn abs(&self, ins: u32) -> u32 {
        self.db | ins >> 8 & 0xFFFF
    }

    /// Soma o índice a um endereço; custa um ciclo se é escrita, índice de 16 bits ou muda de
    /// página.
    #[inline(always)]
    fn index(&self, b: &mut Bus, base: u32, index: u16, write: bool) -> u32 {
        let at = base + u32::from(index) & ANY;
        if write || !self.x8 || (at ^ base) & 0xFF00 != 0 {
            b.clk += b.idle;
        }
        at
    }

    /// Onde está o operando das contas com o acumulador (menos o imediato), quanto a instrução
    /// mede e a máscara do segundo byte.
    #[inline(always)]
    fn operand(&mut self, b: &mut Bus, ins: u32, write: bool) -> (u32, u32, u32) {
        let (x, y) = (self.x, self.y);
        match ins & 0x1F {
            0x01 => {
                let p = self.dp_index(b, ins, x);
                (self.db | b.read16(p, BANK0), 2, ANY)
            }
            0x03 => {
                b.clk += b.idle;
                (u32::from(self.s.wrapping_add(ins as u16 >> 8)), 2, BANK0)
            }
            0x05 => (self.dp(b, ins), 2, BANK0),
            0x07 => {
                let p = self.dp(b, ins);
                (b.read24(p), 2, ANY)
            }
            0x0D => (self.abs(ins), 3, ANY),
            0x0F => (ins >> 8, 4, ANY),
            0x11 => {
                let p = self.dp(b, ins);
                let base = self.db | b.read16(p, BANK0);
                (self.index(b, base, y, write), 2, ANY)
            }
            0x12 => {
                let p = self.dp(b, ins);
                (self.db | b.read16(p, BANK0), 2, ANY)
            }
            0x13 => {
                b.clk += 2 * b.idle;
                let p = u32::from(self.s.wrapping_add(ins as u16 >> 8));
                let base = self.db | b.read16(p, BANK0);
                (base + u32::from(y) & ANY, 2, ANY)
            }
            0x15 => (self.dp_index(b, ins, x), 2, BANK0),
            0x17 => {
                let p = self.dp(b, ins);
                (b.read24(p) + u32::from(y) & ANY, 2, ANY)
            }
            0x19 => (self.index(b, self.abs(ins), y, write), 3, ANY),
            0x1D => (self.index(b, self.abs(ins), x, write), 3, ANY),
            // 0x1F
            _ => ((ins >> 8) + u32::from(x) & ANY, 4, ANY),
        }
    }

    // ---- contas

    /// Soma com vai-um; a subtração é a soma com `v` invertido.
    #[inline(always)]
    fn adc(&mut self, v: u32, subtract: bool) {
        let (bits, mask) = if self.m8 { (8, 0xFF) } else { (16, 0xFFFF) };
        let v = if subtract { v ^ mask } else { v };
        if self.decimal {
            return self.adc_decimal(v, subtract);
        }
        let a = u32::from(self.a) & mask;
        let r = a + v + self.c;
        self.v = (a ^ r) & (v ^ r) & 1 << (bits - 1) != 0;
        self.c = r >> bits;
        self.set_a(r & mask);
    }

    /// `v` já vem invertido na subtração.
    #[cold]
    #[inline(never)]
    fn adc_decimal(&mut self, v: u32, subtract: bool) {
        let bits = if self.m8 { 8 } else { 16 };
        let a = self.a_now();
        let mut carry = self.c;
        let mut r = 0;
        let mut last = 0;
        for at in (0..bits).step_by(4) {
            let mut digit = (a >> at & 15) + (v >> at & 15) + carry;
            last = r | digit << at;
            if subtract {
                // aqui o vai-um quer dizer que não pediu emprestado
                carry = u32::from(digit > 15);
                if carry == 0 {
                    digit = digit.wrapping_sub(6);
                }
            } else {
                if digit > 9 {
                    digit += 6;
                }
                carry = u32::from(digit > 15);
            }
            r |= (digit & 15) << at;
        }
        // o V sai da soma antes do acerto do último dígito
        self.v = !(a ^ v) & (a ^ last) & 1 << (bits - 1) != 0;
        self.c = carry;
        self.set_a(r);
    }

    #[inline(always)]
    fn compare(&mut self, register: u16, v: u32, narrow: bool) {
        let r = u32::from(register) & if narrow { 0xFF } else { 0xFFFF };
        self.c = u32::from(r >= v);
        self.nz_of(r.wrapping_sub(v), narrow);
    }

    /// A conta `op` (os 3 bits de cima da instrução) com o valor `v`.
    #[inline(always)]
    fn alu(&mut self, op: u32, v: u32) {
        let a = u32::from(self.a);
        match op {
            0 => self.set_a(a | v),
            1 => self.set_a(a & v),
            2 => self.set_a(a ^ v),
            3 => self.adc(v, false),
            5 => self.set_a(v),
            6 => self.compare(self.a, v, self.m8),
            _ => self.adc(v, true),
        }
    }

    /// As contas que leem, mudam e escrevem um valor.
    #[inline(always)]
    fn modify(&mut self, op: Modify, v: u32) -> u32 {
        let (top, mask) = if self.m8 {
            (0x80, 0xFF)
        } else {
            (0x8000, 0xFFFF)
        };
        let r = match op {
            Modify::Asl => {
                self.c = u32::from(v & top != 0);
                v << 1
            }
            Modify::Rol => {
                let r = v << 1 | self.c;
                self.c = u32::from(v & top != 0);
                r
            }
            Modify::Lsr => {
                self.c = v & 1;
                v >> 1
            }
            Modify::Ror => {
                let r = v >> 1 | if self.c != 0 { top } else { 0 };
                self.c = v & 1;
                r
            }
            Modify::Dec => v.wrapping_sub(1),
            Modify::Inc => v + 1,
            Modify::Tsb | Modify::Trb => {
                let a = u32::from(self.a) & mask;
                // só o Z muda
                let n = self.nz & 0x1_8000 != 0;
                self.set_n_z(n, v & a == 0);
                return if matches!(op, Modify::Tsb) {
                    v | a
                } else {
                    v & !a
                };
            }
        };
        self.nz_of(r, self.m8);
        r & mask
    }

    #[inline(never)]
    fn modify_at(&mut self, b: &mut Bus, at: u32, wrap: u32, op: Modify) {
        let v = self.read(b, at, self.m8, wrap);
        b.clk += b.idle;
        let r = self.modify(op, v);
        self.write(b, at, r, self.m8, wrap);
    }

    #[inline(never)]
    fn modify_a(&mut self, b: &mut Bus, op: Modify) {
        b.clk += b.idle;
        let r = self.modify(op, self.a_now()) as u16;
        self.a = if self.m8 { self.a & 0xFF00 | r } else { r };
    }

    #[inline(never)]
    fn bit(&mut self, v: u32) {
        let wide = if self.m8 { v << 8 } else { v };
        self.v = wide & 0x4000 != 0;
        self.set_n_z(wide & 0x8000 != 0, v & self.a_now() == 0);
    }

    // ---- desvios

    #[inline(always)]
    fn branch(&mut self, b: &mut Bus, ins: u32) {
        // o PC já está depois da instrução
        let from = self.pc;
        let offset = (ins >> 8) as i8;
        let to = from.wrapping_add_signed(i16::from(offset));
        b.clk += b.idle;
        if self.e && (to ^ from) & 0xFF00 != 0 {
            b.clk += b.idle;
        }
        self.pc = to;
        // um laço de espera é curto
        if (-16..0).contains(&offset) {
            self.spin(b, from);
        }
    }

    /// Um desvio curto para trás, do fim da instrução em `from` para o PC de agora.
    #[inline(never)]
    fn spin(&mut self, b: &mut Bus, from: u16) {
        let target = self.pb | u32::from(self.pc);
        let regs = (self.a, self.x, self.y, self.nz, self.c);
        let s = &mut self.spin;
        if s.target != target || s.regs != regs {
            let checked = s.target == target && s.checked;
            *s = Spin {
                target,
                clk: b.clk,
                regs,
                checked,
                only_waits: checked && s.only_waits,
            };
            return;
        }
        if !s.checked {
            let only_waits = waits(b, self, from);
            self.spin.checked = true;
            self.spin.only_waits = only_waits;
        }
        let s = &mut self.spin;
        if s.only_waits && b.sa1.running && b.sa1.deep() {
            return b.sleep();
        }
        // o relógio volta a zero a cada linha, e aí a volta não dá para medir
        let lap = b.clk.wrapping_sub(s.clk);
        if s.only_waits && (1..400).contains(&lap) && b.stop > b.clk {
            b.clk += (b.stop - b.clk) / lap * lap;
        }
        s.clk = b.clk;
    }

    /// Entra numa interrupção; `vector` é o do modo nativo, e o de emulação fica 0x10 depois.
    pub fn interrupt(&mut self, b: &mut Bus, vector: u32) {
        b.clk += 2 * b.idle;
        self.waiting = false;
        let p = u32::from(self.p());
        self.enter(b, vector, if self.e { p & !0x10 } else { p });
    }

    #[inline(never)]
    fn enter(&mut self, b: &mut Bus, vector: u32, p: u32) {
        if !self.e {
            self.push8(b, self.pb >> 16);
        }
        self.push16(b, u32::from(self.pc));
        self.push8(b, p);
        self.irq_off = true;
        self.decimal = false;
        self.pb = 0;
        let vector = if self.e { vector + 0x10 } else { vector };
        self.pc = b.vector(vector);
    }

    /// MVN e MVP: um byte por volta, parando no próximo evento (a instrução continua depois dele).
    #[inline(never)]
    fn block_move(&mut self, b: &mut Bus, ins: u32, speed: u32, step: u16) {
        let (to, from) = (ins << 8 & 0xFF_0000, ins & 0xFF_0000);
        self.db = to;
        let width = if self.x8 { 0xFF } else { 0xFFFF };
        loop {
            b.clk += 3 * speed;
            let v = b.read8(from | u32::from(self.x));
            b.write8(to | u32::from(self.y), v);
            b.clk += 2 * b.idle;
            self.x = self.x.wrapping_add(step) & width;
            self.y = self.y.wrapping_add(step) & width;
            self.a = self.a.wrapping_sub(1);
            if self.a == 0xFFFF {
                self.pc = self.pc.wrapping_add(3);
                return;
            }
            if b.clk >= b.stop {
                return;
            }
        }
    }

    /// Roda até o próximo evento da linha.
    #[inline(never)]
    pub fn run(&mut self, b: &mut Bus) {
        while b.clk < b.stop {
            self.step(b);
        }
    }

    #[inline(always)]
    pub fn step(&mut self, b: &mut Bus) {
        let (ins, speed) = b.fetch(self.pb | u32::from(self.pc));
        // o tamanho da instrução: anda o PC e paga a leitura dela
        macro_rules! len {
            ($n:expr) => {{
                let n: u32 = $n;
                self.pc = self.pc.wrapping_add(n as u16);
                b.clk += speed * n;
            }};
        }
        // uma instrução de um byte com ciclos internos
        macro_rules! one {
            ($idle:expr) => {{
                self.pc = self.pc.wrapping_add(1);
                b.clk += speed + b.idle * $idle;
            }};
        }
        // valor imediato de 8 ou 16 bits
        macro_rules! imm {
            ($narrow:expr) => {
                if $narrow {
                    len!(2);
                    ins >> 8 & 0xFF
                } else {
                    len!(3);
                    ins >> 8 & 0xFFFF
                }
            };
        }
        macro_rules! at_dp {
            () => {{
                len!(2);
                self.dp(b, ins)
            }};
        }
        macro_rules! at_dp_x {
            () => {{
                len!(2);
                self.dp_index(b, ins, self.x)
            }};
        }
        macro_rules! at_abs {
            () => {{
                len!(3);
                self.abs(ins)
            }};
        }
        macro_rules! at_abs_x {
            ($write:expr) => {{
                len!(3);
                self.index(b, self.abs(ins), self.x, $write)
            }};
        }
        macro_rules! branch {
            ($taken:expr) => {{
                len!(2);
                if $taken {
                    self.branch(b, ins)
                }
            }};
        }
        let n = self.nz & 0x1_8000 != 0;
        let z = self.nz & 0xFFFF == 0;
        let word = ins >> 8 & 0xFFFF;
        match ins & 0xFF {
            // ---- desvios
            0x10 => branch!(!n),
            0x30 => branch!(n),
            0x50 => branch!(!self.v),
            0x70 => branch!(self.v),
            0x90 => branch!(self.c == 0),
            0xB0 => branch!(self.c != 0),
            0xD0 => branch!(!z),
            0xF0 => branch!(z),
            0x80 => branch!(true),
            0x82 => {
                len!(3);
                b.clk += b.idle;
                self.pc = self.pc.wrapping_add(word as u16);
            }
            0x4C => {
                len!(3);
                let from = self.pc;
                self.pc = word as u16;
                if from.wrapping_sub(self.pc) <= 16 {
                    self.spin(b, from);
                }
            }
            0x5C => {
                b.clk += 4 * speed;
                self.pc = word as u16;
                self.pb = ins >> 8 & 0xFF_0000;
            }
            0x6C => {
                b.clk += 3 * speed;
                self.pc = b.read16(word, BANK0) as u16;
            }
            0x7C => {
                b.clk += 3 * speed + b.idle;
                let at = self.pb | word + u32::from(self.x) & 0xFFFF;
                self.pc = b.read16(at, ANY) as u16;
            }
            0xDC => {
                b.clk += 3 * speed;
                let v = b.read24(word);
                self.pc = v as u16;
                self.pb = v & 0xFF_0000;
            }
            0x20 => {
                b.clk += 3 * speed + b.idle;
                self.push16(b, u32::from(self.pc.wrapping_add(2)));
                self.pc = word as u16;
            }
            0x22 => {
                b.clk += 4 * speed + b.idle;
                self.push8(b, self.pb >> 16);
                self.push16(b, u32::from(self.pc.wrapping_add(3)));
                self.pc = word as u16;
                self.pb = ins >> 8 & 0xFF_0000;
            }
            0xFC => {
                b.clk += 3 * speed + b.idle;
                self.push16(b, u32::from(self.pc.wrapping_add(2)));
                let at = self.pb | word + u32::from(self.x) & 0xFFFF;
                self.pc = b.read16(at, ANY) as u16;
            }
            0x60 => {
                b.clk += speed + 3 * b.idle;
                self.pc = self.pull16(b).wrapping_add(1) as u16;
            }
            0x6B => {
                b.clk += speed + 2 * b.idle;
                self.pc = self.pull16(b).wrapping_add(1) as u16;
                self.pb = self.pull8(b) << 16;
            }
            0x40 => {
                b.clk += speed + 2 * b.idle;
                let p = self.pull8(b) as u8;
                self.set_p(b, p);
                self.pc = self.pull16(b) as u16;
                if !self.e {
                    self.pb = self.pull8(b) << 16;
                }
            }
            0x00 => {
                len!(2);
                let p = u32::from(self.p());
                // em emulação o BRK divide o vetor com a IRQ
                self.enter(b, if self.e { 0xFFEE } else { 0xFFE6 }, p);
            }
            0x02 => {
                len!(2);
                let p = u32::from(self.p());
                self.enter(b, 0xFFE4, p);
            }

            // ---- X, Y e o zero
            0xA2 => {
                let v = imm!(self.x8);
                self.set_x(v);
            }
            0xA0 => {
                let v = imm!(self.x8);
                self.set_y(v);
            }
            0xA6 => {
                let at = at_dp!();
                let v = self.read(b, at, self.x8, BANK0);
                self.set_x(v);
            }
            0xA4 => {
                let at = at_dp!();
                let v = self.read(b, at, self.x8, BANK0);
                self.set_y(v);
            }
            0xB6 => {
                len!(2);
                let at = self.dp_index(b, ins, self.y);
                let v = self.read(b, at, self.x8, BANK0);
                self.set_x(v);
            }
            0xB4 => {
                let at = at_dp_x!();
                let v = self.read(b, at, self.x8, BANK0);
                self.set_y(v);
            }
            0xAE => {
                let at = at_abs!();
                let v = self.read(b, at, self.x8, ANY);
                self.set_x(v);
            }
            0xAC => {
                let at = at_abs!();
                let v = self.read(b, at, self.x8, ANY);
                self.set_y(v);
            }
            0xBE => {
                len!(3);
                let at = self.index(b, self.abs(ins), self.y, false);
                let v = self.read(b, at, self.x8, ANY);
                self.set_x(v);
            }
            0xBC => {
                let at = at_abs_x!(false);
                let v = self.read(b, at, self.x8, ANY);
                self.set_y(v);
            }
            0x86 => {
                let at = at_dp!();
                self.write(b, at, u32::from(self.x), self.x8, BANK0);
            }
            0x84 => {
                let at = at_dp!();
                self.write(b, at, u32::from(self.y), self.x8, BANK0);
            }
            0x96 => {
                len!(2);
                let at = self.dp_index(b, ins, self.y);
                self.write(b, at, u32::from(self.x), self.x8, BANK0);
            }
            0x94 => {
                let at = at_dp_x!();
                self.write(b, at, u32::from(self.y), self.x8, BANK0);
            }
            0x8E => {
                let at = at_abs!();
                self.write(b, at, u32::from(self.x), self.x8, ANY);
            }
            0x8C => {
                let at = at_abs!();
                self.write(b, at, u32::from(self.y), self.x8, ANY);
            }
            0x64 => {
                let at = at_dp!();
                self.write(b, at, 0, self.m8, BANK0);
            }
            0x74 => {
                let at = at_dp_x!();
                self.write(b, at, 0, self.m8, BANK0);
            }
            0x9C => {
                let at = at_abs!();
                self.write(b, at, 0, self.m8, ANY);
            }
            0x9E => {
                let at = at_abs_x!(true);
                self.write(b, at, 0, self.m8, ANY);
            }
            0xE0 => {
                let v = imm!(self.x8);
                self.compare(self.x, v, self.x8);
            }
            0xC0 => {
                let v = imm!(self.x8);
                self.compare(self.y, v, self.x8);
            }
            0xE4 => {
                let at = at_dp!();
                let v = self.read(b, at, self.x8, BANK0);
                self.compare(self.x, v, self.x8);
            }
            0xC4 => {
                let at = at_dp!();
                let v = self.read(b, at, self.x8, BANK0);
                self.compare(self.y, v, self.x8);
            }
            0xEC => {
                let at = at_abs!();
                let v = self.read(b, at, self.x8, ANY);
                self.compare(self.x, v, self.x8);
            }
            0xCC => {
                let at = at_abs!();
                let v = self.read(b, at, self.x8, ANY);
                self.compare(self.y, v, self.x8);
            }

            // ---- BIT
            0x24 => {
                let at = at_dp!();
                let v = self.read(b, at, self.m8, BANK0);
                self.bit(v);
            }
            0x2C => {
                let at = at_abs!();
                let v = self.read(b, at, self.m8, ANY);
                self.bit(v);
            }
            0x34 => {
                let at = at_dp_x!();
                let v = self.read(b, at, self.m8, BANK0);
                self.bit(v);
            }
            0x3C => {
                let at = at_abs_x!(false);
                let v = self.read(b, at, self.m8, ANY);
                self.bit(v);
            }
            0x89 => {
                // o imediato só mexe no Z
                let v = imm!(self.m8);
                self.set_n_z(n, v & u32::from(self.a) == 0);
            }

            // ---- lê, muda e escreve
            op @ (0x06 | 0x26 | 0x46 | 0x66 | 0xC6 | 0xE6) => {
                let at = at_dp!();
                self.modify_at(b, at, BANK0, Modify::of(op));
            }
            op @ (0x16 | 0x36 | 0x56 | 0x76 | 0xD6 | 0xF6) => {
                let at = at_dp_x!();
                self.modify_at(b, at, BANK0, Modify::of(op));
            }
            op @ (0x0E | 0x2E | 0x4E | 0x6E | 0xCE | 0xEE) => {
                let at = at_abs!();
                self.modify_at(b, at, ANY, Modify::of(op));
            }
            op @ (0x1E | 0x3E | 0x5E | 0x7E | 0xDE | 0xFE) => {
                let at = at_abs_x!(true);
                self.modify_at(b, at, ANY, Modify::of(op));
            }
            op @ (0x04 | 0x14) => {
                let at = at_dp!();
                self.modify_at(b, at, BANK0, Modify::test(op));
            }
            op @ (0x0C | 0x1C) => {
                let at = at_abs!();
                self.modify_at(b, at, ANY, Modify::test(op));
            }
            op @ (0x0A | 0x2A | 0x4A | 0x6A) => {
                len!(1);
                self.modify_a(b, Modify::of(op));
            }
            0x1A => {
                len!(1);
                self.modify_a(b, Modify::Inc);
            }
            0x3A => {
                len!(1);
                self.modify_a(b, Modify::Dec);
            }

            // ---- entre registradores
            0xE8 => {
                one!(1);
                self.set_x(u32::from(self.x) + 1);
            }
            0xC8 => {
                one!(1);
                self.set_y(u32::from(self.y) + 1);
            }
            0xCA => {
                one!(1);
                self.set_x(u32::from(self.x).wrapping_sub(1));
            }
            0x88 => {
                one!(1);
                self.set_y(u32::from(self.y).wrapping_sub(1));
            }
            0xAA => {
                one!(1);
                self.set_x(u32::from(self.a));
            }
            0xA8 => {
                one!(1);
                self.set_y(u32::from(self.a));
            }
            0x8A => {
                one!(1);
                self.set_a(u32::from(self.x));
            }
            0x98 => {
                one!(1);
                self.set_a(u32::from(self.y));
            }
            0x9B => {
                one!(1);
                self.set_y(u32::from(self.x));
            }
            0xBB => {
                one!(1);
                self.set_x(u32::from(self.y));
            }
            0xBA => {
                one!(1);
                self.set_x(u32::from(self.s));
            }
            0x9A => {
                one!(1);
                self.s = self.x;
                self.move_s(0);
            }
            0x1B => {
                one!(1);
                self.s = self.a;
                self.move_s(0);
            }
            0x3B => {
                one!(1);
                self.a = self.s;
                self.nz_of(u32::from(self.a), false);
            }
            0x5B => {
                one!(1);
                self.d = self.a;
                self.nz_of(u32::from(self.a), false);
            }
            0x7B => {
                one!(1);
                self.a = self.d;
                self.nz_of(u32::from(self.a), false);
            }
            0xEB => {
                one!(2);
                self.a = self.a.swap_bytes();
                self.nz_of(u32::from(self.a), true);
            }

            // ---- pilha
            0x48 => {
                one!(1);
                self.push(b, u32::from(self.a), self.m8);
            }
            0xDA => {
                one!(1);
                self.push(b, u32::from(self.x), self.x8);
            }
            0x5A => {
                one!(1);
                self.push(b, u32::from(self.y), self.x8);
            }
            0x68 => {
                one!(2);
                let v = self.pull(b, self.m8);
                self.set_a(v);
            }
            0xFA => {
                one!(2);
                let v = self.pull(b, self.x8);
                self.set_x(v);
            }
            0x7A => {
                one!(2);
                let v = self.pull(b, self.x8);
                self.set_y(v);
            }
            0x08 => {
                one!(1);
                let p = u32::from(self.p());
                self.push8(b, p);
            }
            0x28 => {
                one!(2);
                let p = self.pull8(b) as u8;
                self.set_p(b, p);
            }
            0x8B => {
                one!(1);
                self.push8(b, self.db >> 16);
            }
            0x4B => {
                one!(1);
                self.push8(b, self.pb >> 16);
            }
            0xAB => {
                one!(2);
                let v = self.pull8(b);
                self.db = v << 16;
                self.nz_of(v, true);
            }
            0x0B => {
                one!(1);
                self.push16(b, u32::from(self.d));
            }
            0x2B => {
                one!(2);
                let v = self.pull16(b);
                self.d = v as u16;
                self.nz_of(v, false);
            }
            0xF4 => {
                len!(3);
                self.push16(b, word);
            }
            0xD4 => {
                let at = at_dp!();
                let v = b.read16(at, BANK0);
                self.push16(b, v);
            }
            0x62 => {
                len!(3);
                b.clk += b.idle;
                self.push16(b, u32::from(self.pc.wrapping_add(word as u16)));
            }

            // ---- bits de estado e o resto
            0x18 => {
                one!(1);
                self.c = 0;
            }
            0x38 => {
                one!(1);
                self.c = 1;
            }
            0x58 => {
                one!(1);
                self.irq_off = false;
                b.poke();
            }
            0x78 => {
                one!(1);
                self.irq_off = true;
            }
            0xB8 => {
                one!(1);
                self.v = false;
            }
            0xD8 => {
                one!(1);
                self.decimal = false;
            }
            0xF8 => {
                one!(1);
                self.decimal = true;
            }
            0xC2 => {
                len!(2);
                b.clk += b.idle;
                let p = self.p() & !(ins >> 8) as u8;
                self.set_p(b, p);
            }
            0xE2 => {
                len!(2);
                b.clk += b.idle;
                let p = self.p() | (ins >> 8) as u8;
                self.set_p(b, p);
            }
            0xFB => {
                one!(1);
                let c = self.c != 0;
                self.c = u32::from(self.e);
                self.e = c;
                if c {
                    self.move_s(0);
                    let p = self.p();
                    self.set_p(b, p);
                }
            }
            0xEA => one!(1),
            // WDM: dois bytes, sem efeito
            0x42 => len!(2),
            0xCB => {
                one!(2);
                self.waiting = true;
                b.poke();
            }
            0xDB => {
                one!(2);
                self.stopped = true;
                b.poke();
            }
            0x54 => self.block_move(b, ins, speed, 1),
            0x44 => self.block_move(b, ins, speed, 0xFFFF),

            // ---- contas com o acumulador
            0x09 | 0x29 | 0x49 | 0x69 | 0xA9 | 0xC9 | 0xE9 => {
                let v = imm!(self.m8);
                self.alu(ins >> 5 & 7, v);
            }
            op => {
                let store = op >> 5 == 4;
                let (at, n, wrap) = self.operand(b, ins, store);
                len!(n);
                if store {
                    self.write(b, at, u32::from(self.a), self.m8, wrap);
                } else {
                    let v = self.read(b, at, self.m8, wrap);
                    self.alu(op >> 5, v);
                }
            }
        }
    }
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
enum Modify {
    Asl,
    Rol,
    Lsr,
    Ror,
    Dec,
    Inc,
    Tsb,
    Trb,
}

impl Modify {
    #[inline(always)]
    fn of(op: u32) -> Self {
        match op >> 5 {
            0 => Modify::Asl,
            1 => Modify::Rol,
            2 => Modify::Lsr,
            3 => Modify::Ror,
            6 => Modify::Dec,
            _ => Modify::Inc,
        }
    }

    #[inline(always)]
    fn test(op: u32) -> Self {
        if op & 0x10 == 0 {
            Modify::Tsb
        } else {
            Modify::Trb
        }
    }
}

/// O laço do PC de agora até `from` só lê memória que ninguém mais muda e mexe nos registradores:
/// com os registradores iguais no começo de duas voltas, todas as seguintes serão iguais.
#[cold]
#[inline(never)]
fn waits(b: &mut Bus, cpu: &Cpu, from: u16) -> bool {
    b.sa1.start_watch();
    let (mut pc, mut m8, mut x8) = (cpu.pc, cpu.m8, cpu.x8);
    while pc != from {
        if from.wrapping_sub(pc) > 16 {
            return false;
        }
        let (ins, _) = b.fetch(cpu.pb | u32::from(pc));
        let width = |narrow: bool| if narrow { 2 } else { 3 };
        let n = match ins & 0xFF {
            // desvios e imediatos
            0x10 | 0x30 | 0x50 | 0x70 | 0x90 | 0xB0 | 0xD0 | 0xF0 | 0x80 => 2,
            0x4C => 3,
            0x09 | 0x29 | 0x49 | 0x69 | 0x89 | 0xA9 | 0xC9 | 0xE9 => width(m8),
            0xA0 | 0xA2 | 0xC0 | 0xE0 => width(x8),
            // SEP e REP que só mexem nas larguras: a volta anterior já as deixou assim
            0xC2 | 0xE2 if ins & 0xCF00 == 0 && !cpu.e => {
                let on = ins & 0xFF == 0xE2;
                m8 = if ins & 0x2000 != 0 { on } else { m8 };
                x8 = if ins & 0x1000 != 0 { on } else { x8 };
                2
            }
            // só registradores
            0x0A | 0x2A | 0x4A | 0x6A | 0x1A | 0x3A | 0xE8 | 0xC8 | 0xCA | 0x88 | 0xAA | 0xA8
            | 0x8A | 0x98 | 0x9B | 0xBB | 0x18 | 0x38 | 0xEA | 0xEB => 1,
            // leituras
            0x05 | 0x25 | 0x45 | 0x65 | 0xA5 | 0xC5 | 0xE5 | 0x24 | 0xA4 | 0xA6 | 0xC4 | 0xE4 => {
                if !b.stable(u32::from(cpu.d.wrapping_add(ins as u16 >> 8))) {
                    return false;
                }
                2
            }
            0x0D | 0x2D | 0x4D | 0x6D | 0xAD | 0xCD | 0xED | 0x2C | 0xAC | 0xAE | 0xCC | 0xEC => {
                if !b.stable(cpu.abs(ins)) {
                    return false;
                }
                3
            }
            0x0F | 0x2F | 0x4F | 0x6F | 0xAF | 0xCF | 0xEF => {
                if !b.stable(ins >> 8) {
                    return false;
                }
                4
            }
            _ => return false,
        };
        pc = pc.wrapping_add(n);
    }
    true
}
