//! O SA-1: um segundo 65816 dentro do cartucho, com 2 KB de RAM rápida (a IRAM), a RAM do cartucho
//! dividida com o SNES, contas, DMA e conversão de gráficos.
//!
//! Os dois processadores usam o mesmo código ([`Cpu`]) e o mesmo [`Bus`], que troca de mapa e de
//! relógio quando é a vez do chip. O SNES roda na frente; o chip o alcança nos eventos da linha e
//! quando os dois se falam (a IRAM e os registradores $22xx e $23xx). Parado num laço que só olha a
//! IRAM, o chip dorme até alguém escrever onde ele olha: os jogos o deixam assim quase o tempo todo.
//!
//! shortcut: as proteções de escrita ($2226 a $222A) e o contador linear ($2210) não existem;
//! fazer quando um jogo depender deles.

use crate::bus::{Bus, LINE, PAGE, PAGES, READ_ONLY, SLOW};
use crate::cart;
use crate::cpu::Cpu;

/// bytes da RAM rápida do chip
pub const IRAM: usize = 0x800;

/// os pedidos de interrupção do chip, nos bits de $220A, $220B e $2301
const FROM_SNES: u8 = 0x80;
const TIMER: u8 = 0x40;
const DMA: u8 = 0x20;
const NMI: u8 = 0x10;

/// quanto o chip pode estar atrás do SNES numa escrita na IRAM, em pulsos
const LAG: u32 = 100;
/// e numa leitura: quem só pergunta se o chip acabou pode saber meia linha depois
const READ_LAG: u32 = 600;

pub struct Sa1 {
    /// o cartucho tem o chip
    pub on: bool,
    /// é a vez dele: o mapa e o relógio do [`Bus`] são os do chip
    pub running: bool,
    /// tem o que fazer; fora isso está parado pelo SNES ou dormindo
    pub awake: bool,
    halted: bool,
    cpu: Cpu,
    /// até que pulso ele já rodou
    at: u32,
    /// o SNES escreveu na IRAM depois disso
    told: bool,
    /// os endereços da IRAM que o laço de espera lê, do primeiro ao último
    watch: (usize, usize),
    /// o laço de espera só depende da IRAM
    deep: bool,

    /// $2200 e $2209: a mensagem para o outro, nos 4 bits de baixo
    control: u8,
    reply: u8,
    /// interrupções do chip: pedidas e ligadas, e a NMI que ainda não entrou
    asked: u8,
    enabled: u8,
    nmi: bool,
    /// as do SNES: $80 do chip, $20 da conversão de gráficos
    snes_asked: u8,
    snes_enabled: u8,
    /// os vetores: reset, NMI e IRQ do chip, e NMI e IRQ do SNES
    vectors: [u16; 5],
    timer: u8,
    v_count: u16,
    /// o bloco de ROM de cada quarto do mapa, e o de RAM que cada lado vê em $6000
    rom_banks: [u8; 4],
    ram_block: [u8; 2],
    latched: (u16, u16),

    dma: u8,
    conversion: u8,
    from: u32,
    to: u32,
    count: u16,
    /// a conversão do primeiro tipo, feita enquanto o SNES copia
    pub converting: bool,
    bitmap_line: u8,
    bitmap: [u8; 16],
    two_bits: bool,

    math: u8,
    a: u16,
    b: u16,
    result: u64,
    overflow: bool,

    bits: u8,
    bits_at: u32,
    bit: u32,
}

impl Sa1 {
    pub fn new(on: bool) -> Self {
        Sa1 {
            on,
            running: false,
            awake: false,
            halted: true,
            cpu: Cpu::new(),
            at: 0,
            told: false,
            watch: (0, 0),
            deep: false,
            control: 0x20,
            reply: 0,
            asked: 0,
            enabled: 0,
            nmi: false,
            snes_asked: 0,
            snes_enabled: 0,
            vectors: [0; 5],
            timer: 0,
            v_count: 0,
            rom_banks: [0, 1, 2, 3],
            ram_block: [0; 2],
            latched: (0, 0),
            dma: 0,
            conversion: 0,
            from: 0,
            to: 0,
            count: 0,
            converting: false,
            bitmap_line: 0,
            bitmap: [0; 16],
            two_bits: false,
            math: 0,
            a: 0,
            b: 0,
            result: 0,
            overflow: false,
            bits: 0,
            bits_at: 0,
            bit: 0,
        }
    }

    /// O chip pede uma IRQ ao SNES.
    #[inline(always)]
    pub fn irq(&self) -> bool {
        self.snes_asked & self.snes_enabled != 0
    }

    /// Começa a olhar um laço: o que ele lê decide se o chip pode dormir nele.
    pub fn start_watch(&mut self) {
        // o laço do SNES não apaga o que o chip dormindo espera
        if self.running {
            self.deep = true;
            self.watch = (IRAM, 0);
        }
    }

    pub fn deep(&self) -> bool {
        self.deep
    }
}

impl Bus<'_> {
    /// O lugar de `at` na IRAM: $3000 para os dois, e também $0000 para o chip.
    #[inline(always)]
    pub(crate) fn iram_index(&self, at: u32) -> Option<usize> {
        let a = at & 0x40_F800;
        (self.sa1.on && (a == 0x3000 || a == 0 && self.sa1.running))
            .then_some(at as usize & (IRAM - 1))
    }

    /// Antes de o SNES mexer na IRAM: o chip não pode estar muito atrás.
    #[inline(always)]
    pub(crate) fn meet(&mut self) {
        if self.sa1.awake && !self.sa1.running && self.now().wrapping_sub(self.sa1.at) > LAG {
            self.run_chip();
        }
    }

    /// Antes de o SNES ler a IRAM. Os jogos mandam um pedido e leem em seguida se o chip está
    /// ocupado: depois de uma escrita ele tem que já ter visto o pedido.
    #[inline(always)]
    pub(crate) fn meet_to_read(&mut self) {
        let s = &self.sa1;
        if s.awake && !s.running && (s.told || self.now().wrapping_sub(s.at) > READ_LAG) {
            self.run_chip();
        }
    }

    /// O SNES escreveu na IRAM: acorda o chip se ele esperava por isso.
    #[inline(always)]
    pub(crate) fn touched(&mut self, i: usize) {
        self.sa1.told |= !self.sa1.running;
        if !self.sa1.awake && !self.sa1.running && (self.sa1.watch.0..self.sa1.watch.1).contains(&i)
        {
            self.wake();
        }
    }

    fn wake(&mut self) {
        if !self.sa1.awake && !self.sa1.halted && !self.sa1.running {
            self.sa1.awake = true;
            self.sa1.at = self.now();
        }
    }

    /// O chip só espera pela IRAM: dorme.
    pub(crate) fn sleep(&mut self) {
        self.sa1.awake = false;
        self.clk = self.clk.max(self.stop);
    }

    /// Um endereço lido por um laço de espera do chip. `false`: ele muda sozinho.
    pub(crate) fn chip_stable(&mut self, at: u32) -> bool {
        if let Some(i) = self.iram_index(at) {
            let w = &mut self.sa1.watch;
            *w = (w.0.min(i), w.1.max(i + 2));
            return true;
        }
        let e = self.map[(at >> 13) as usize % PAGES];
        if e & SLOW != 0 {
            return at & 0x40_FFFF == 0x2301;
        }
        // a RAM do cartucho, o SNES escreve sem avisar
        self.sa1.deep &= e & READ_ONLY != 0;
        true
    }

    /// Passa a vez entre o SNES e o chip.
    #[inline(always)]
    fn turn(&mut self) {
        core::mem::swap(&mut self.map, &mut self.other_map);
        self.sa1.running = !self.sa1.running;
        self.idle = if self.sa1.running { 2 } else { 6 };
    }

    /// Roda o chip até ele alcançar o SNES.
    #[inline(never)]
    pub(crate) fn run_chip(&mut self) {
        let left = self.now().wrapping_sub(self.sa1.at);
        if left as i32 <= 0 {
            return;
        }
        self.sa1.told = false;
        let (clk, stop) = (self.clk, self.stop);
        self.turn();
        self.clk = 0;
        let mut cpu = core::mem::take(&mut self.sa1.cpu);
        while self.clk < left && self.sa1.awake {
            self.stop = left;
            let asked = self.sa1.asked & self.sa1.enabled;
            if core::mem::take(&mut self.sa1.nmi) {
                cpu.interrupt(self, 0xFFEA);
            } else if asked & !NMI != 0 && (!cpu.irq_off || cpu.waiting) {
                cpu.waiting = false;
                if !cpu.irq_off {
                    cpu.interrupt(self, 0xFFEE);
                }
            }
            if cpu.waiting || cpu.stopped {
                self.sleep();
            } else {
                cpu.run(self);
            }
        }
        self.sa1.cpu = cpu;
        self.sa1.at = self.sa1.at.wrapping_add(self.clk);
        self.turn();
        (self.clk, self.stop) = (clk, stop);
        if self.irq_pending() {
            self.poke();
        }
    }

    /// Os vetores que o chip troca, dele e do SNES.
    pub(crate) fn chip_vector(&self, at: u32) -> Option<u16> {
        let irq = match at & 0xFFEF {
            0xFFEE => 1,
            0xFFEA => 0,
            _ => return None,
        };
        if self.sa1.running {
            return Some(self.sa1.vectors[1 + irq]);
        }
        (self.sa1.on && self.sa1.reply & [0x10, 0x40][irq] != 0).then(|| self.sa1.vectors[3 + irq])
    }

    /// Uma linha nova da tela: o contador do chip.
    pub(crate) fn chip_line(&mut self) {
        let t = self.sa1.timer;
        if t & 3 != 0 && (t & 2 == 0 || u32::from(self.sa1.v_count) == self.line) {
            self.ask(TIMER);
        }
    }

    fn ask(&mut self, what: u8) {
        self.sa1.asked |= what;
        if self.sa1.enabled & what != 0 {
            self.sa1.nmi |= what == NMI;
            self.wake();
            if self.sa1.running {
                self.poke();
            }
        }
    }

    pub(crate) fn chip_reset(&mut self) {
        let on = self.sa1.on;
        self.sa1 = Sa1::new(on);
        if on {
            for k in 0..4 {
                self.set_rom_bank(k, k as u8);
            }
            self.set_ram_block(0);
            core::mem::swap(&mut self.map, &mut self.other_map);
            self.set_ram_block(0);
            core::mem::swap(&mut self.map, &mut self.other_map);
        }
    }

    // ---- o mapa

    /// Monta os dois mapas de um cartucho com o chip.
    pub(crate) fn build_chip_maps(&mut self) {
        let ram_at = self.sram.as_mut_ptr().expose_provenance();
        let wram_at = self.wram.all_mut().as_mut_ptr().expose_provenance();
        let size = self.sram.len();
        for (snes, map) in [(true, &mut *self.map), (false, &mut *self.other_map)] {
            let (ram_speed, rom_speed) = if snes { (8, 8) } else { (4, 2) };
            for (n, e) in map.iter_mut().enumerate() {
                let (bank, p) = (n >> 3, n & 7);
                *e = match bank {
                    0x7E | 0x7F if snes => wram_at + ((bank & 1) << 16 | p << 13) | 8,
                    0x40..=0x4F if size >= PAGE => {
                        ram_at + ((bank & 15) << 16 | p << 13) % size | ram_speed
                    }
                    0x40..=0x7F => SLOW | ram_speed,
                    _ if p == 0 && snes && bank < 0xC0 => wram_at | 8,
                    // os registradores, a IRAM, e a RAM do cartucho até `set_ram_block`
                    _ if p < 4 && bank < 0xC0 => SLOW | if snes { 6 } else { 2 },
                    // o endereço vem de `set_rom_bank`
                    _ => READ_ONLY | rom_speed,
                };
            }
        }
    }

    /// O bloco de 1 MB que aparece no quarto `k` da ROM.
    fn set_rom_bank(&mut self, k: usize, v: u8) {
        self.sa1.rom_banks[k] = v;
        let rom_at = self.rom.as_ptr().expose_provenance();
        let size = self.rom.len();
        // a metade em $8000 só segue o registrador com o bit 7 dele
        let low = if v & 0x80 != 0 { usize::from(v & 7) } else { k };
        let high = usize::from(v & 7);
        for map in [&mut *self.map, &mut *self.other_map] {
            let mut put = |n: usize, at: usize| {
                let at = cart::mirror(at, size);
                let at = if at + PAGE <= size { at } else { 0 };
                map[n] = rom_at + at | map[n] & (PAGE - 1);
            };
            for b in 0..32 {
                let bank = [0x00, 0x20, 0x80, 0xA0][k] + b;
                for p in 0..4 {
                    put(bank << 3 | 4 | p, low << 20 | b << 15 | p << 13);
                }
            }
            for n in 0..128 {
                put((0xC0 + k * 16) << 3 | n, high << 20 | n << 13);
            }
        }
    }

    /// A página de RAM do cartucho que aparece em $6000 para quem está rodando.
    fn set_ram_block(&mut self, v: u8) {
        let snes = !self.sa1.running;
        self.sa1.ram_block[usize::from(!snes)] = v;
        let size = self.sram.len();
        // o chip também pode ver a RAM ponto a ponto
        let e = if size < PAGE || !snes && v & 0x80 != 0 {
            SLOW | 4
        } else {
            let block = usize::from(v & if snes { 0x1F } else { 0x7F });
            let at = self.sram.as_mut_ptr().expose_provenance();
            at + block * PAGE % size | if snes { 8 } else { 4 }
        };
        for bank in (0..0x40).chain(0x80..0xC0) {
            self.map[bank << 3 | 3] = e;
        }
    }

    /// Um ponto da RAM do cartucho vista como imagem, para o chip: o byte, e quanto o ponto está
    /// deslocado nele.
    fn pixel(&self, at: u32) -> Option<(usize, u8)> {
        if !self.sa1.running || self.sram.is_empty() {
            return None;
        }
        let n = match at >> 16 & 0xFF {
            0x60..=0x6F => at as usize & 0xF_FFFF,
            b if b & 0x40 == 0 && at >> 13 & 7 == 3 => {
                usize::from(self.sa1.ram_block[1] & 0x7F) * PAGE + (at as usize & (PAGE - 1))
            }
            _ => return None,
        };
        let size = self.sram.len();
        Some(if self.sa1.two_bits {
            (n / 4 % size, (n as u8 & 3) * 2)
        } else {
            (n / 2 % size, (n as u8 & 1) * 4)
        })
    }

    // ---- os registradores

    /// O que não é a IRAM: `None` se o endereço não é do chip.
    #[inline(never)]
    pub(crate) fn chip_read(&mut self, at: u32) -> Option<u8> {
        if let Some((i, shift)) = self.pixel(at) {
            let mask = if self.sa1.two_bits { 3 } else { 15 };
            return Some(self.sram[i] >> shift & mask);
        }
        let open = (at >> 8) as u8;
        if at & 0x40_FF00 != 0x2300 {
            // o chip não enxerga nada do resto do SNES
            return self.sa1.running.then_some(open);
        }
        if !self.sa1.running && self.sa1.awake {
            self.run_chip();
        }
        let s = &mut self.sa1;
        Some(match at & 0xFF {
            0x00 => s.snes_asked | s.reply & 0x5F,
            0x01 => s.asked | s.control & 15,
            0x02 => {
                let now = if s.running {
                    s.at.wrapping_add(self.clk).wrapping_sub(self.master)
                } else {
                    self.clk
                };
                s.latched = ((now % LINE / 4) as u16, self.line as u16);
                s.latched.0 as u8
            }
            0x03 => (s.latched.0 >> 8) as u8,
            0x04 => s.latched.1 as u8,
            0x05 => (s.latched.1 >> 8) as u8,
            r @ 0x06..=0x0A => (s.result >> (8 * (r - 6))) as u8,
            0x0B => u8::from(s.overflow) << 7,
            0x0C => self.next_bits() as u8,
            0x0D => {
                let v = (self.next_bits() >> 8) as u8;
                if self.sa1.bits & 0x80 != 0 {
                    self.skip_bits();
                }
                v
            }
            0x0E => 1,
            _ => open,
        })
    }

    /// Os 16 bits da leitura por pedaços ($2258).
    fn next_bits(&mut self) -> u32 {
        let at = self.sa1.bits_at;
        let v = (0..4).fold(0, |v, k| v | u32::from(self.peek(at + k)) << (8 * k));
        v >> self.sa1.bit
    }

    fn skip_bits(&mut self) {
        let s = &mut self.sa1;
        let n = u32::from(s.bits & 15);
        s.bit += if n == 0 { 16 } else { n };
        s.bits_at = s.bits_at + (s.bit >> 4) * 2 & 0xFF_FFFF;
        s.bit &= 15;
    }

    /// `false` se o endereço não é do chip.
    #[inline(never)]
    pub(crate) fn chip_write(&mut self, at: u32, v: u8) -> bool {
        if let Some((i, shift)) = self.pixel(at) {
            let mask = if self.sa1.two_bits { 3 } else { 15 };
            self.sram[i] = self.sram[i] & !(mask << shift) | (v & mask) << shift;
            return true;
        }
        if at & 0x40_FF00 != 0x2200 {
            return self.sa1.running;
        }
        if !self.sa1.running && self.sa1.awake {
            self.run_chip();
        }
        let r = at & 0xFF;
        let s = &mut self.sa1;
        let word = |w: &mut u16| {
            let shift = 8 * (r & 1);
            *w = *w & !(0xFF << shift) | u16::from(v) << shift;
        };
        match r {
            0x00 => {
                let before = s.control;
                s.control = v;
                let was = s.halted;
                s.halted = v & 0x60 != 0;
                if v & 0x20 != 0 {
                    s.awake = false;
                } else if before & 0x20 != 0 {
                    s.cpu = Cpu::new();
                    s.cpu.pc = s.vectors[0];
                }
                if s.halted {
                    s.awake = false;
                } else if was {
                    self.wake();
                }
                if v & 0x80 != 0 {
                    self.ask(FROM_SNES);
                }
                if v & 0x10 != 0 {
                    self.ask(NMI);
                }
                // a mensagem dos 4 bits de baixo também acorda quem a espera
                self.wake();
            }
            0x01 => {
                s.snes_enabled = v & 0xA0;
                self.poke();
            }
            0x02 => s.snes_asked &= !v,
            // os vetores começam no byte baixo, em endereço ímpar
            0x03..=0x08 => set_byte(&mut s.vectors[(r as usize - 3) / 2], r & 1 == 0, v),
            0x09 => {
                s.reply = v;
                s.snes_asked |= v & 0x80;
            }
            0x0A => {
                s.enabled = v & 0xF0;
                self.poke();
            }
            0x0B => s.asked &= !v,
            0x0C..=0x0F => set_byte(&mut s.vectors[3 + (r as usize - 12) / 2], r & 1 != 0, v),
            0x10 => s.timer = v,
            0x14 | 0x15 => word(&mut s.v_count),
            0x20..=0x23 => {
                let k = r as usize & 3;
                if s.rom_banks[k] != v {
                    self.set_rom_bank(k, v);
                }
            }
            0x24 | 0x25 => {
                if s.ram_block[usize::from(s.running)] != v {
                    self.set_ram_block(v);
                }
            }
            0x30 => {
                s.dma = v;
                if v & 0x80 == 0 {
                    s.bitmap_line = 0;
                }
            }
            0x31 => {
                s.conversion = v;
                if v & 0x80 != 0 {
                    s.converting = false;
                }
            }
            0x32..=0x34 => {
                let shift = 8 * (r - 0x32);
                s.from = s.from & !(0xFF << shift) | u32::from(v) << shift;
            }
            0x35..=0x37 => {
                let shift = 8 * (r - 0x35);
                s.to = s.to & !(0xFF << shift) | u32::from(v) << shift;
                let to_ram = s.dma & 4 != 0;
                if r == 0x36 && s.dma & 0xB0 == 0xB0 {
                    s.converting = true;
                    s.snes_asked |= 0x20;
                } else if s.dma & 0xA0 == 0x80 && r == if to_ram { 0x37 } else { 0x36 } {
                    self.chip_dma();
                }
            }
            0x38 | 0x39 => word(&mut s.count),
            0x3F => s.two_bits = v & 0x80 != 0,
            0x40..=0x4F => {
                s.bitmap[r as usize & 15] = v;
                if r & 7 == 7 && s.dma & 0xB0 == 0xA0 {
                    self.convert_bitmap();
                }
            }
            0x50 => {
                s.math = v & 3;
                if v & 2 != 0 {
                    (s.result, s.overflow) = (0, false);
                }
            }
            0x51 => set_byte(&mut s.a, false, v),
            0x52 => set_byte(&mut s.a, true, v),
            0x53 => set_byte(&mut s.b, false, v),
            0x54 => {
                set_byte(&mut s.b, true, v);
                s.calculate();
            }
            0x58 => {
                s.bits = v;
                if v & 0x80 == 0 {
                    self.skip_bits();
                }
            }
            0x59..=0x5B => {
                let shift = 8 * (r - 0x59);
                s.bits_at = s.bits_at & !(0xFF << shift) | u32::from(v) << shift;
                s.bit = 0;
            }
            _ => {}
        }
        true
    }

    /// A cópia comum do chip.
    fn chip_dma(&mut self) {
        let s = &self.sa1;
        let (mode, from, to, n) = (s.dma, s.from, s.to, u32::from(s.count));
        for k in 0..n {
            let a = from.wrapping_add(k);
            let v = match mode & 3 {
                0 => self.peek(a & 0xFF_FFFF),
                1 if !self.sram.is_empty() => self.sram[a as usize % self.sram.len()],
                1 => 0,
                _ => self.iram[a as usize % IRAM],
            };
            let b = to.wrapping_add(k) as usize;
            if mode & 4 == 0 {
                self.iram[b % IRAM] = v;
            } else if !self.sram.is_empty() {
                let i = b % self.sram.len();
                self.sram[i] = v;
            }
        }
        if self.sa1.running {
            self.clk += 2 * n;
        }
        self.ask(DMA);
        // o laço de espera pode olhar o que a cópia mudou
        self.wake();
    }

    /// Conversão do segundo tipo: oito pontos que o chip escreveu em $2240 viram uma linha de um
    /// bloco, na IRAM.
    fn convert_bitmap(&mut self) {
        let s = &mut self.sa1;
        let kind = u32::from(s.conversion & 3).min(2);
        let planes = 8usize >> kind;
        let line = usize::from(s.bitmap_line);
        let points: [u8; 8] = core::array::from_fn(|x| s.bitmap[(line & 1) << 3 | x]);
        let base = s.to as usize & (IRAM - 1) & !((1 << (7 - kind)) - 1);
        let base = base + (line & 8) * planes + (line & 7) * 2;
        for p in 0..planes {
            let v = points.iter().fold(0, |v, c| v << 1 | c >> p & 1);
            self.iram[(base + ((p & 6) << 3) + (p & 1)) % IRAM] = v;
        }
        s.bitmap_line = s.bitmap_line + 1 & 15;
    }

    /// Conversão do primeiro tipo: o SNES copia a imagem da RAM do cartucho, e o que ele lê sai em
    /// blocos de 8x8 pontos. O bloco é convertido na IRAM quando o primeiro byte dele é pedido.
    pub(crate) fn converted(&mut self, at: u32) -> u8 {
        let s = &self.sa1;
        let kind = u32::from(s.conversion & 3).min(2);
        let planes = 8usize >> kind;
        let width = u32::from(s.conversion >> 2 & 7).min(5);
        let (from, to) = (s.from as usize, s.to as usize);
        let tile_size = 64usize >> kind;
        let at = at as usize & 0xF_FFFF;
        let size = self.sram.len().max(1);
        if at.is_multiple_of(tile_size) && !self.sram.is_empty() {
            let row = (8usize << width) >> kind;
            let tile = at.wrapping_sub(from) % size / tile_size;
            let (tx, ty) = (tile & (1 << width) - 1, tile >> width);
            let mut src = from + ty * 8 * row + tx * planes;
            for y in 0..8 {
                let mut points = (0..planes).fold(0u64, |v, k| {
                    v | u64::from(self.sram[(src + k) % size]) << (8 * k)
                });
                src += row;
                let mut out = [0u8; 8];
                for _ in 0..8 {
                    for o in &mut out[..planes] {
                        *o = *o << 1 | points as u8 & 1;
                        points >>= 1;
                    }
                }
                for (p, o) in out[..planes].iter().enumerate() {
                    self.iram[(to + y * 2 + ((p & 6) << 3) + (p & 1)) % IRAM] = *o;
                }
            }
        }
        self.iram[(to + at % tile_size) % IRAM]
    }
}

impl Sa1 {
    fn calculate(&mut self) {
        let a = i64::from(self.a as i16);
        match self.math {
            0 => self.result = (a * i64::from(self.b as i16)) as u32 as u64,
            1 => {
                let by = i64::from(self.b);
                let (q, r) = if by == 0 {
                    (0, a)
                } else {
                    // o resto nunca é negativo
                    (a.div_euclid(by), a.rem_euclid(by))
                };
                self.result = u64::from(q as u16) | u64::from(r as u16) << 16;
                self.a = 0;
            }
            _ => {
                let sum = self.result as i64 + a * i64::from(self.b as i16);
                self.overflow = !(0..1 << 40).contains(&sum);
                self.result = sum as u64 & 0xFF_FFFF_FFFF;
            }
        }
        self.b = 0;
    }
}

fn set_byte(w: &mut u16, high: bool, v: u8) {
    *w = if high {
        *w & 0xFF | u16::from(v) << 8
    } else {
        *w & 0xFF00 | u16::from(v)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn math(mode: u8, a: i16, b: u16) -> Sa1 {
        let mut s = Sa1::new(true);
        (s.math, s.a, s.b) = (mode, a as u16, b);
        s.calculate();
        s
    }

    #[test]
    fn multiplies_and_divides_with_sign() {
        assert_eq!(math(0, -3, 7).result, (-21i32) as u32 as u64);
        // quociente para baixo, resto positivo
        let s = math(1, -7, 2);
        assert_eq!((s.result as u16 as i16, s.result >> 16), (-4, 1));
        assert_eq!(math(1, 100, 0).result, 100 << 16);
    }

    #[test]
    fn sums_products_in_40_bits() {
        let mut s = Sa1::new(true);
        s.math = 2;
        for _ in 0..3 {
            (s.a, s.b) = (0x7FFF, 0x7FFF);
            s.calculate();
        }
        assert_eq!(s.result, 3 * 0x7FFF * 0x7FFF);
        assert!(!s.overflow);
    }
}
