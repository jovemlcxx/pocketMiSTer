//! Tudo o que a CPU enxerga: o mapa de memória, os registradores, o DMA, o HDMA e o relógio.
//!
//! O mapa é uma tabela de 2048 páginas de 8 KB. Cada entrada é o endereço da página na memória do
//! PC ou da placa, com a velocidade dela e o tipo nos 13 bits de baixo, que num endereço alinhado
//! sobram: uma leitura comum é uma consulta e um acesso. O resto (registradores, RAM de cartucho
//! menor que a página) vai pelo caminho longo.
//!
//! O relógio conta pulsos do cristal dentro da linha (1364 por linha). O que acontece em hora
//! marcada (desenhar, HDMA, fim da linha, IRQ) é um evento, e a CPU roda livre entre um e outro.

use crate::cart::{self, LoadError};
use crate::ppu::Ppu;
use crate::sa1::{IRAM, Sa1};
use crate::snes::{Memory, Parts};
use crate::spc::Spc;
use core::marker::PhantomData;
use core::ptr::{with_exposed_provenance, with_exposed_provenance_mut};

/// Memória de tamanho fixo, potência de 2, com o endereço sempre dobrado para dentro dela.
pub struct Ram<'a, T, const N: usize> {
    at: *mut T,
    owner: PhantomData<&'a mut [T; N]>,
}

impl<'a, T: Copy, const N: usize> Ram<'a, T, N> {
    const SIZE_OK: () = assert!(N.is_power_of_two());

    pub fn new(memory: &'a mut [T; N]) -> Self {
        let () = Self::SIZE_OK;
        Ram {
            at: memory.as_mut_ptr(),
            owner: PhantomData,
        }
    }

    #[inline(always)]
    pub fn get(&self, i: usize) -> T {
        // SAFETY: `at` aponta para N itens emprestados por `new`, e o índice fica abaixo de N.
        unsafe { *self.at.add(i & (N - 1)) }
    }

    #[inline(always)]
    pub fn set(&mut self, i: usize, v: T) {
        // SAFETY: como em `get`, e `&mut self` é o único dono.
        unsafe { *self.at.add(i & (N - 1)) = v }
    }

    pub fn all(&self) -> &[T; N] {
        // SAFETY: os N itens são deste empréstimo, e ninguém os muda enquanto `&self` vive.
        unsafe { &*self.at.cast::<[T; N]>() }
    }

    pub fn all_mut(&mut self) -> &mut [T; N] {
        // SAFETY: como acima, com `&mut self`.
        unsafe { &mut *self.at.cast::<[T; N]>() }
    }
}

pub const PAGES: usize = 2048;
pub(crate) const PAGE: usize = 0x2000;

// os bits de baixo de uma entrada do mapa: os pulsos por acesso (6 ou 8) e o tipo
const SPEED: usize = 15;
/// passa por `read_io`/`write_io`
pub(crate) const SLOW: usize = 16;
pub(crate) const READ_ONLY: usize = 32;

/// pulsos por linha, e linhas por quadro
pub const LINE: u32 = 1364;
pub const LINES: u32 = 262;
/// quando a linha é desenhada, com os registradores desse instante
const DRAW: u32 = 200;
/// a memória para 40 pulsos para se refrescar
const REFRESH: u32 = 538;
const HBLANK: u32 = 1096;
const HDMA: u32 = 1104;

/// Um canal de DMA ($43x0 a $43xA).
#[derive(Clone, Copy)]
struct Channel {
    control: u8,
    port: u8,
    bank: u8,
    indirect_bank: u8,
    from: u16,
    /// bytes que faltam no DMA; no HDMA indireto, de onde vêm os dados
    count: u16,
    /// a tabela do HDMA, e o contador de linhas dela
    table: u16,
    lines: u8,
    unused: u8,
    active: bool,
    transfer: bool,
}

impl Channel {
    const OFF: Channel = Channel {
        control: 0xFF,
        port: 0xFF,
        bank: 0xFF,
        indirect_bank: 0xFF,
        from: 0xFFFF,
        count: 0xFFFF,
        table: 0xFFFF,
        lines: 0xFF,
        unused: 0xFF,
        active: false,
        transfer: false,
    };
}

/// que registrador cada byte de um canal escreve, a partir do `port`
const PATTERN: [[u8; 4]; 8] = [
    [0, 0, 0, 0],
    [0, 1, 0, 1],
    [0, 0, 0, 0],
    [0, 0, 1, 1],
    [0, 1, 2, 3],
    [0, 1, 0, 1],
    [0, 0, 0, 0],
    [0, 0, 1, 1],
];
/// quantos bytes por linha no HDMA
const UNIT: [u8; 8] = [1, 2, 2, 4, 4, 4, 2, 4];

pub struct Bus<'a> {
    /// pulsos desde o começo da linha, e até onde a CPU pode rodar sem olhar os eventos
    pub clk: u32,
    pub stop: u32,
    /// pulsos de um ciclo interno da CPU
    pub idle: u32,
    /// pulsos até o começo desta linha, e até onde o som já rodou
    pub(crate) master: u32,
    sound_at: u32,
    pub line: u32,
    /// o próximo evento da linha (posição em `EVENTS`)
    phase: usize,
    pub frame_done: bool,
    pub(crate) map: &'a mut [usize; PAGES],
    pub(crate) rom: &'a [u8],
    pub wram: Ram<'a, u8, 0x2_0000>,
    pub sram: &'a mut [u8],
    pub ppu: Ppu<'a>,
    pub spc: Spc<'a>,
    /// o chip do cartucho, o mapa de quem não está rodando (ele ou o SNES) e a memória dos dois
    pub sa1: Sa1,
    pub(crate) other_map: &'a mut [usize; PAGES],
    pub(crate) iram: &'a mut [u8; IRAM],
    /// endereço da porta $2180
    wram_at: usize,

    // ---- os registradores $42xx
    nmi_on: bool,
    /// a IRQ do contador: 1 = pelo ponto, 2 = pela linha
    irq_mode: u8,
    auto_pad: bool,
    h_time: u32,
    v_time: u32,
    /// a IRQ desta linha já passou
    irq_seen: bool,
    nmi_flag: bool,
    irq_flag: bool,
    /// a NMI esperando a CPU
    pub nmi_pending: bool,
    multiplicand: u8,
    dividend: u16,
    quotient: u16,
    product: u16,
    fast_rom: bool,
    port_out: u8,

    channels: [Channel; 8],
    hdma_on: u8,

    /// os botões seguros, no formato do console (B no bit mais alto)
    pub pads: [u16; 2],
    auto_read: [u16; 2],
    shift: [u32; 2],
    strobe: bool,
}

impl<'a> Bus<'a> {
    pub fn new(memory: Memory<'a>, header: cart::Header) -> Result<Self, LoadError> {
        let Memory {
            rom,
            wram,
            vram,
            aram,
            sram,
            map,
            parts,
            screen,
            iram,
            chip_map,
        } = memory;
        let Parts {
            objects,
            queue,
            painter,
            sound,
        } = parts;
        if rom.as_ptr().expose_provenance() % PAGE != 0
            || wram.as_mut_ptr().expose_provenance() % PAGE != 0
            || sram.as_mut_ptr().expose_provenance() % PAGE != 0
        {
            return Err(LoadError::Alignment);
        }
        let on = header.layout == cart::Layout::Sa1;
        if !on {
            build_map(map, rom, wram, sram, header.layout);
        }
        let mut bus = Bus {
            clk: 0,
            stop: 0,
            idle: 6,
            master: 0,
            sound_at: 0,
            line: 0,
            phase: 0,
            frame_done: false,
            map,
            rom,
            wram: Ram::new(wram),
            sram,
            ppu: Ppu::new(vram, objects, queue, painter, screen),
            spc: Spc::new(aram, sound),
            sa1: Sa1::new(on),
            other_map: chip_map,
            iram,
            wram_at: 0,
            nmi_on: false,
            irq_mode: 0,
            auto_pad: false,
            h_time: 0x1FF,
            v_time: 0x1FF,
            irq_seen: false,
            nmi_flag: false,
            irq_flag: false,
            nmi_pending: false,
            multiplicand: 0xFF,
            dividend: 0xFFFF,
            quotient: 0,
            product: 0,
            fast_rom: false,
            port_out: 0xFF,
            channels: [Channel::OFF; 8],
            hdma_on: 0,
            pads: [0; 2],
            auto_read: [0; 2],
            shift: [0; 2],
            strobe: false,
        };
        if on {
            bus.build_chip_maps();
        }
        Ok(bus)
    }

    /// O botão de reset: os registradores voltam ao começo, e a memória fica.
    pub fn reset(&mut self) {
        (self.clk, self.stop, self.phase, self.line) = (0, 0, 0, 0);
        self.sound_at = self.master;
        (self.nmi_on, self.irq_mode, self.auto_pad) = (false, 0, false);
        (self.nmi_flag, self.irq_flag, self.nmi_pending) = (false, false, false);
        (self.hdma_on, self.strobe, self.frame_done) = (0, false, false);
        self.set_fast_rom(false);
        self.chip_reset();
        self.ppu.reset();
        self.spc.reset();
    }

    /// Faz a CPU parar depois da instrução de agora, para olhar as interrupções.
    #[inline(always)]
    pub fn poke(&mut self) {
        self.stop = 0;
    }

    // ---- a memória

    #[inline(always)]
    fn entry(&self, at: u32) -> usize {
        self.map[(at >> 13) as usize % PAGES]
    }

    #[inline(always)]
    pub fn read8(&mut self, at: u32) -> u32 {
        let e = self.entry(at);
        self.clk += (e & SPEED) as u32;
        if e & SLOW != 0 {
            return u32::from(self.read_io(at));
        }
        // SAFETY: a entrada aponta para uma página inteira de 8 KB, emprestada por `'a`.
        u32::from(unsafe { *page(e, at) })
    }

    /// Lê 16 bits; `wrap` dobra o endereço do segundo byte (no banco 0 ele não sai do banco).
    #[inline(always)]
    pub fn read16(&mut self, at: u32, wrap: u32) -> u32 {
        let e = self.entry(at);
        if e & SLOW != 0 || at as usize % PAGE == PAGE - 1 {
            return self.read16_split(at, wrap);
        }
        self.clk += 2 * (e & SPEED) as u32;
        // SAFETY: como em `read8`, e os dois bytes estão na mesma página.
        u32::from(u16::from_le(unsafe {
            page(e, at).cast::<u16>().read_unaligned()
        }))
    }

    #[cold]
    #[inline(never)]
    fn read16_split(&mut self, at: u32, wrap: u32) -> u32 {
        if let Some(i) = self.iram_index(at).filter(|&i| i < IRAM - 1) {
            self.meet_to_read();
            self.clk += 2 * (self.entry(at) & SPEED) as u32;
            return u32::from(u16::from_le_bytes([self.iram[i], self.iram[i + 1]]));
        }
        let low = self.read8(at);
        low | self.read8(at + 1 & wrap) << 8
    }

    /// Lê um ponteiro de 24 bits do banco 0.
    #[inline(never)]
    pub fn read24(&mut self, at: u32) -> u32 {
        let low = self.read16(at, 0xFFFF);
        low | self.read8(at + 2 & 0xFFFF) << 16
    }

    #[inline(always)]
    pub fn write8(&mut self, at: u32, v: u32) {
        let e = self.entry(at);
        self.clk += (e & SPEED) as u32;
        if e & (SLOW | READ_ONLY) != 0 {
            if e & SLOW != 0 {
                self.write_io(at, v as u8);
            }
            return;
        }
        // SAFETY: como em `read8`; só as páginas de RAM, emprestadas com `&mut`, chegam aqui.
        unsafe { *page_mut(e, at) = v as u8 }
    }

    #[inline(always)]
    pub fn write16(&mut self, at: u32, v: u32, wrap: u32) {
        let e = self.entry(at);
        if e & (SLOW | READ_ONLY) != 0 || at as usize % PAGE == PAGE - 1 {
            return self.write16_split(at, v, wrap);
        }
        self.clk += 2 * (e & SPEED) as u32;
        // SAFETY: como em `write8`, e os dois bytes estão na mesma página.
        unsafe {
            page_mut(e, at)
                .cast::<u16>()
                .write_unaligned((v as u16).to_le())
        }
    }

    #[cold]
    #[inline(never)]
    fn write16_split(&mut self, at: u32, v: u32, wrap: u32) {
        self.write8(at, v & 0xFF);
        self.write8(at + 1 & wrap, v >> 8);
    }

    /// A instrução em `at` com os três bytes seguintes, e quantos pulsos custa ler cada um. Não
    /// soma no relógio: quem sabe o tamanho dela é a CPU.
    #[inline(always)]
    pub fn fetch(&mut self, at: u32) -> (u32, u32) {
        let e = self.entry(at);
        let speed = (e & SPEED) as u32;
        if e & SLOW != 0 || at as usize % PAGE > PAGE - 4 {
            return (self.fetch_split(at), speed);
        }
        // SAFETY: os quatro bytes estão na mesma página, inteira e emprestada.
        let v = unsafe { page(e, at).cast::<u32>().read_unaligned() };
        (u32::from_le(v), speed)
    }

    #[cold]
    #[inline(never)]
    fn fetch_split(&mut self, at: u32) -> u32 {
        if let Some(i) = self.iram_index(at).filter(|&i| i < IRAM - 3) {
            self.meet();
            return (0..4).fold(0, |v, k| v | u32::from(self.iram[i + k]) << (8 * k));
        }
        let bank = at & 0xFF_0000;
        (0..4).fold(0, |v, k| {
            v | u32::from(self.peek(bank | at + k & 0xFFFF)) << (8 * k)
        })
    }

    /// Lê um byte sem somar no relógio.
    #[inline(always)]
    pub(crate) fn peek(&mut self, at: u32) -> u8 {
        let e = self.entry(at);
        if e & SLOW != 0 {
            let clk = self.clk;
            let v = self.read_io(at);
            self.clk = clk;
            return v;
        }
        // SAFETY: como em `read8`.
        unsafe { *page(e, at) }
    }

    /// Ninguém além da CPU muda este endereço antes do próximo evento, e ler não mexe em nada.
    pub fn stable(&mut self, at: u32) -> bool {
        if self.sa1.running {
            return self.chip_stable(at);
        }
        // o chip só roda nos eventos e quando o SNES fala com ele
        if self.iram_index(at).is_some() || self.sa1.on && at & 0x40_FFFF == 0x2300 {
            return true;
        }
        self.entry(at) & SLOW == 0 || at & 0x40_0000 == 0 && matches!(at & 0xFFFF, 0x4210 | 0x4212)
    }

    fn set_fast_rom(&mut self, on: bool) {
        if on == self.fast_rom {
            return;
        }
        self.fast_rom = on;
        let speed = if on { 6 } else { 8 };
        for e in &mut self.map[PAGES / 2..] {
            if *e & READ_ONLY != 0 {
                *e = *e & !SPEED | speed;
            }
        }
    }

    // ---- os eventos da linha

    /// A CPU pode rodar até aqui.
    pub fn schedule(&mut self) {
        let next = match self.phase {
            0 => DRAW,
            1 => REFRESH,
            2 => HDMA,
            _ => LINE,
        };
        self.stop = next.min(self.irq_clk());
    }

    /// Quando a IRQ do contador dispara nesta linha (`u32::MAX`: não dispara).
    fn irq_clk(&self) -> u32 {
        if self.irq_seen || self.irq_mode == 0 || self.irq_mode & 2 != 0 && self.line != self.v_time
        {
            return u32::MAX;
        }
        match self.irq_mode & 1 {
            0 => 10,
            _ if self.h_time >= 340 => u32::MAX,
            _ => 4 * self.h_time + 14,
        }
    }

    /// Faz tudo o que já venceu até `clk`.
    #[inline(never)]
    pub fn events(&mut self) {
        // o chip acompanha uma vez por linha, e quando o SNES fala com ele
        if self.sa1.awake && self.clk >= LINE {
            self.run_chip();
        }
        loop {
            if self.clk >= self.irq_clk() {
                self.irq_seen = true;
                self.irq_flag = true;
            }
            match self.phase {
                0 if self.clk >= DRAW => {
                    self.ppu.draw_line(self.line);
                    self.phase = 1;
                }
                1 if self.clk >= REFRESH => {
                    self.clk += 40;
                    self.phase = 2;
                }
                2 if self.clk >= HDMA => {
                    self.phase = 3;
                    if self.hdma_on != 0 && self.line <= self.ppu.height() {
                        self.hdma_line();
                    }
                }
                3 if self.clk >= LINE => {
                    self.clk -= LINE;
                    self.master = self.master.wrapping_add(LINE);
                    self.phase = 0;
                    self.next_line();
                }
                _ => break,
            }
        }
        self.schedule();
    }

    fn next_line(&mut self) {
        self.irq_seen = false;
        self.line += 1;
        if self.sa1.on {
            self.chip_line();
        }
        if self.line == LINES {
            self.line = 0;
            self.nmi_flag = false;
            self.frame_done = true;
            self.ppu.start_frame();
            self.hdma_start();
        } else if self.line == self.ppu.height() + 1 {
            self.ppu.start_vblank();
            self.nmi_flag = true;
            self.nmi_pending |= self.nmi_on;
            if self.auto_pad {
                self.auto_read = self.pads;
            }
            // o som acompanha ao menos uma vez por quadro
            self.run_sound();
        }
    }

    pub fn irq_pending(&self) -> bool {
        self.irq_flag || self.sa1.irq()
    }

    /// Pulsos desde que o console ligou.
    #[inline(always)]
    pub(crate) fn now(&self) -> u32 {
        self.master.wrapping_add(self.clk)
    }

    /// O endereço de uma interrupção.
    pub fn vector(&mut self, at: u32) -> u16 {
        match self.chip_vector(at) {
            Some(v) => v,
            None => self.read16(at, 0xFFFF) as u16,
        }
    }

    fn in_vblank(&self) -> bool {
        self.line > self.ppu.height()
    }

    /// Põe o som em dia com a CPU.
    pub fn run_sound(&mut self) {
        let now = self.now();
        let dt = now.wrapping_sub(self.sound_at);
        self.sound_at = now;
        self.spc.run(dt);
    }

    // ---- DMA

    /// Um byte do barramento B ($21xx), o dos registradores do vídeo e do som.
    fn write_b(&mut self, port: u8, v: u8) {
        match port {
            0x00..=0x3F => self.ppu.write(port, v),
            0x40..=0x7F => {
                self.run_sound();
                self.spc.write_port(usize::from(port & 3), v);
            }
            0x80 => {
                self.wram.set(self.wram_at, v);
                self.wram_at = self.wram_at + 1 & 0x1_FFFF;
            }
            0x81 => self.wram_at = self.wram_at & 0x1_FF00 | usize::from(v),
            0x82 => self.wram_at = self.wram_at & 0x1_00FF | usize::from(v) << 8,
            0x83 => self.wram_at = self.wram_at & 0xFFFF | usize::from(v & 1) << 16,
            _ => {}
        }
    }

    fn read_b(&mut self, port: u8) -> u8 {
        match port {
            0x00..=0x3F => self.ppu.read(port, self.line, self.clk),
            0x40..=0x7F => {
                self.run_sound();
                self.spc.read_port(usize::from(port & 3))
            }
            0x80 => {
                let v = self.wram.get(self.wram_at);
                self.wram_at = self.wram_at + 1 & 0x1_FFFF;
                v
            }
            _ => 0x21,
        }
    }

    /// Roda os canais pedidos em $420B, com a CPU parada. Os eventos da linha continuam.
    #[inline(never)]
    fn dma(&mut self, channels: u8) {
        self.clk += 16;
        for k in 0..8 {
            if channels & 1 << k == 0 {
                continue;
            }
            self.clk += 8;
            let c = self.channels[k];
            let pattern = PATTERN[usize::from(c.control & 7)];
            let step = match c.control >> 3 & 3 {
                0 => 1u16,
                2 => 0xFFFF,
                _ => 0,
            };
            let bank = u32::from(c.bank) << 16;
            let (mut from, mut left) = (c.from, u32::from(c.count.wrapping_sub(1)) + 1);
            let mut i = 0;
            while left > 0 {
                self.schedule();
                // quantos bytes cabem até o próximo evento
                let n = (self.stop.saturating_sub(self.clk) / 8 + 1).min(left);
                let n = if c.control & 0x80 == 0 {
                    self.dma_block(&c, bank | u32::from(from), n, i, step)
                } else {
                    for j in 0..n {
                        let port = c.port.wrapping_add(pattern[(i + j as usize) & 3]);
                        let v = self.read_b(port);
                        let at = bank | u32::from(from.wrapping_add(step.wrapping_mul(j as u16)));
                        self.poke_a(at, v);
                    }
                    n
                };
                from = from.wrapping_add(step.wrapping_mul(n as u16));
                i += n as usize;
                left -= n;
                self.clk += 8 * n;
                if self.clk >= self.stop {
                    self.events();
                }
            }
            self.channels[k].from = from;
            self.channels[k].count = 0;
        }
        self.poke();
    }

    /// Até `n` bytes da memória para os registradores, a partir do byte `i` do padrão do canal.
    /// Devolve quantos foram: um bloco não passa do fim da página.
    fn dma_block(&mut self, c: &Channel, at: u32, n: u32, i: usize, step: u16) -> u32 {
        let pattern = PATTERN[usize::from(c.control & 7)];
        if self.sa1.converting && at & 0xF0_0000 == 0x40_0000 {
            for j in 0..n {
                let v = self.converted(at + j);
                self.write_b(c.port.wrapping_add(pattern[(i + j as usize) & 3]), v);
            }
            return n;
        }
        let e = self.entry(at);
        let in_page = (PAGE - at as usize % PAGE) as u32;
        if e & SLOW == 0 && step == 1 {
            let n = n.min(in_page);
            // SAFETY: os `n` bytes estão na mesma página, inteira e emprestada por `'a`, que é
            // mais longo que esta função. Uma escrita em WRAM pela porta $2180 com a origem na
            // própria WRAM não existe no console (o acesso é ao mesmo chip), e é descartada.
            let bytes = unsafe { core::slice::from_raw_parts(page(e, at), n as usize) };
            if c.port == 0x18 && c.control & 7 == 1 && self.ppu.write_vram_words(i, bytes) {
                return n;
            }
            let in_wram = at >> 17 == 0x3F || at & 0x40_E000 == 0;
            if c.port == 0x80 && in_wram {
                return n;
            }
            for (j, &v) in bytes.iter().enumerate() {
                self.write_b(c.port.wrapping_add(pattern[(i + j) & 3]), v);
            }
            return n;
        }
        for j in 0..n {
            let from = (at as u16).wrapping_add(step.wrapping_mul(j as u16));
            let v = self.peek(at & 0xFF_0000 | u32::from(from));
            self.write_b(c.port.wrapping_add(pattern[(i + j as usize) & 3]), v);
        }
        n
    }

    /// Escreve um byte pelo barramento A, sem somar no relógio.
    fn poke_a(&mut self, at: u32, v: u8) {
        let clk = self.clk;
        self.write8(at, u32::from(v));
        self.clk = clk;
    }

    /// Começo do quadro: cada canal de HDMA volta ao começo da tabela.
    fn hdma_start(&mut self) {
        for c in &mut self.channels {
            c.active = false;
        }
        if self.hdma_on == 0 {
            return;
        }
        self.clk += 18;
        for k in 0..8 {
            if self.hdma_on & 1 << k != 0 {
                self.channels[k].table = self.channels[k].from;
                self.channels[k].active = true;
                self.hdma_reload(k);
            }
        }
    }

    /// Lê da tabela o próximo contador de linhas e, no modo indireto, o próximo endereço.
    fn hdma_reload(&mut self, k: usize) {
        let mut c = self.channels[k];
        let bank = u32::from(c.bank) << 16;
        let mut next = |bus: &mut Self| {
            let v = bus.peek(bank | u32::from(c.table));
            c.table = c.table.wrapping_add(1);
            bus.clk += 8;
            v
        };
        let lines = next(self);
        if c.control & 0x40 != 0 {
            let low = next(self);
            let high = next(self);
            c.count = u16::from_le_bytes([low, high]);
        }
        c.lines = lines;
        c.active = lines != 0;
        c.transfer = c.active;
        self.channels[k] = c;
    }

    /// O HDMA do fim de uma linha: o que cada canal escreve vale na linha seguinte.
    #[inline(never)]
    fn hdma_line(&mut self) {
        self.clk += 18;
        for k in 0..8 {
            if self.hdma_on & 1 << k == 0 || !self.channels[k].active {
                continue;
            }
            let c = self.channels[k];
            self.clk += 8;
            if c.transfer {
                let indirect = c.control & 0x40 != 0;
                let (bank, mut from) = if indirect {
                    (c.indirect_bank, c.count)
                } else {
                    (c.bank, c.table)
                };
                let bank = u32::from(bank) << 16;
                let mode = usize::from(c.control & 7);
                for &offset in &PATTERN[mode][..usize::from(UNIT[mode])] {
                    let (at, port) = (bank | u32::from(from), c.port.wrapping_add(offset));
                    if c.control & 0x80 == 0 {
                        let v = self.peek(at);
                        self.write_b(port, v);
                    } else {
                        let v = self.read_b(port);
                        self.poke_a(at, v);
                    }
                    from = from.wrapping_add(1);
                    self.clk += 8;
                }
                if indirect {
                    self.channels[k].count = from;
                } else {
                    self.channels[k].table = from;
                }
            }
            let c = &mut self.channels[k];
            c.lines = c.lines.wrapping_sub(1);
            c.transfer = c.lines & 0x80 != 0;
            if c.lines & 0x7F == 0 {
                self.hdma_reload(k);
            }
        }
    }

    // ---- registradores da CPU

    /// Os 12 botões de um controle, no formato em que o console os lê: B no bit 15.
    fn pad_bits(&self, k: usize) -> u32 {
        // depois dos 16 bits o controle responde 1
        u32::from(self.pads[k]) << 16 | 0xFFFF
    }

    #[inline(never)]
    fn read_io(&mut self, at: u32) -> u8 {
        let a = at & 0xFFFF;
        // barramento solto: fica o último byte que passou, o mais alto do endereço da instrução
        let open = (at >> 8) as u8;
        if self.sa1.on {
            if let Some(i) = self.iram_index(at) {
                self.meet_to_read();
                return self.iram[i];
            }
            if (self.sa1.running || at & 0x40_FE00 == 0x2200)
                && let Some(v) = self.chip_read(at)
            {
                return v;
            }
        }
        if at & 0x40_0000 != 0 || a >= 0x6000 {
            return self.sram_index(at).map_or(open, |i| self.sram[i]);
        }
        match a {
            0x2100..=0x21FF => self.read_b(a as u8),
            0x4016 | 0x4017 => {
                self.clk += 6;
                let k = (a & 1) as usize;
                if self.strobe {
                    self.shift[k] = self.pad_bits(k);
                }
                let v = (self.shift[k] >> 31) as u8;
                if !self.strobe {
                    self.shift[k] = self.shift[k] << 1 | 1;
                }
                if k == 0 { v | 0x40 } else { v | 0x1C | 0x40 }
            }
            0x4210 => {
                let v = u8::from(self.nmi_flag) << 7 | 0x42;
                self.nmi_flag = false;
                v
            }
            0x4211 => {
                let v = u8::from(self.irq_flag) << 7 | open & 0x7F;
                self.irq_flag = false;
                v
            }
            0x4212 => {
                let h = self.clk < 4 || self.clk >= HBLANK;
                let reading =
                    self.auto_pad && (1..4).contains(&self.line.wrapping_sub(self.ppu.height()));
                u8::from(self.in_vblank()) << 7 | u8::from(h) << 6 | u8::from(reading) | open & 0x3E
            }
            0x4213 => self.port_out,
            0x4214 => self.quotient as u8,
            0x4215 => (self.quotient >> 8) as u8,
            0x4216 => self.product as u8,
            0x4217 => (self.product >> 8) as u8,
            0x4218..=0x421F => {
                let pad = match a >> 1 & 3 {
                    0 => self.auto_read[0],
                    1 => self.auto_read[1],
                    _ => 0,
                };
                (pad >> (8 * (a & 1))) as u8
            }
            0x4300..=0x437F => {
                let c = &self.channels[(a >> 4 & 7) as usize];
                match a & 15 {
                    0 => c.control,
                    1 => c.port,
                    2 => c.from as u8,
                    3 => (c.from >> 8) as u8,
                    4 => c.bank,
                    5 => c.count as u8,
                    6 => (c.count >> 8) as u8,
                    7 => c.indirect_bank,
                    8 => c.table as u8,
                    9 => (c.table >> 8) as u8,
                    10 => c.lines,
                    11 | 15 => c.unused,
                    _ => open,
                }
            }
            0x4000..=0x41FF => {
                self.clk += 6;
                open
            }
            _ => open,
        }
    }

    #[inline(never)]
    fn write_io(&mut self, at: u32, v: u8) {
        let a = at & 0xFFFF;
        if self.sa1.on {
            if let Some(i) = self.iram_index(at) {
                self.meet();
                self.iram[i] = v;
                self.touched(i);
                return;
            }
            if (self.sa1.running || at & 0x40_FE00 == 0x2200) && self.chip_write(at, v) {
                return;
            }
        }
        if at & 0x40_0000 != 0 || a >= 0x6000 {
            if let Some(i) = self.sram_index(at) {
                self.sram[i] = v;
            }
            return;
        }
        match a {
            0x2100..=0x21FF => self.write_b(a as u8, v),
            0x4016 => {
                self.clk += 6;
                let on = v & 1 != 0;
                if self.strobe && !on {
                    self.shift = [self.pad_bits(0), self.pad_bits(1)];
                }
                self.strobe = on;
            }
            0x4200 => {
                let nmi_on = v & 0x80 != 0;
                // ligar a NMI com a bandeira dela já em pé dispara na hora
                if nmi_on && !self.nmi_on && self.nmi_flag {
                    self.nmi_pending = true;
                }
                self.nmi_on = nmi_on;
                self.auto_pad = v & 1 != 0;
                self.irq_mode = v >> 4 & 3;
                if self.irq_mode == 0 {
                    self.irq_flag = false;
                }
                self.move_irq();
            }
            0x4201 => {
                if self.port_out & 0x80 != 0 && v & 0x80 == 0 {
                    self.ppu.latch_counters(self.line, self.clk);
                }
                self.port_out = v;
            }
            0x4202 => self.multiplicand = v,
            0x4203 => {
                self.product = u16::from(self.multiplicand) * u16::from(v);
                self.quotient = u16::from(v);
            }
            0x4204 => self.dividend = self.dividend & 0xFF00 | u16::from(v),
            0x4205 => self.dividend = self.dividend & 0xFF | u16::from(v) << 8,
            0x4206 => {
                let by = u16::from(v);
                self.quotient = self.dividend.checked_div(by).unwrap_or(0xFFFF);
                self.product = self.dividend.checked_rem(by).unwrap_or(self.dividend);
            }
            0x4207 => {
                self.h_time = self.h_time & 0x100 | u32::from(v);
                self.move_irq();
            }
            0x4208 => {
                self.h_time = self.h_time & 0xFF | u32::from(v & 1) << 8;
                self.move_irq();
            }
            0x4209 => {
                self.v_time = self.v_time & 0x100 | u32::from(v);
                self.move_irq();
            }
            0x420A => {
                self.v_time = self.v_time & 0xFF | u32::from(v & 1) << 8;
                self.move_irq();
            }
            0x420B => self.dma(v),
            0x420C => self.hdma_on = v,
            0x420D => self.set_fast_rom(v & 1 != 0),
            0x4300..=0x437F => {
                let c = &mut self.channels[(a >> 4 & 7) as usize];
                let low = |r: u16| r & 0xFF00 | u16::from(v);
                let high = |r: u16| r & 0xFF | u16::from(v) << 8;
                match a & 15 {
                    0 => c.control = v,
                    1 => c.port = v,
                    2 => c.from = low(c.from),
                    3 => c.from = high(c.from),
                    4 => c.bank = v,
                    5 => c.count = low(c.count),
                    6 => c.count = high(c.count),
                    7 => c.indirect_bank = v,
                    8 => c.table = low(c.table),
                    9 => c.table = high(c.table),
                    10 => c.lines = v,
                    11 | 15 => c.unused = v,
                    _ => {}
                }
            }
            0x4000..=0x41FF => self.clk += 6,
            _ => {}
        }
    }

    /// A hora da IRQ mudou: se o ponto novo já passou nesta linha, ela fica para a próxima.
    fn move_irq(&mut self) {
        self.irq_seen = false;
        self.irq_seen = self.irq_clk() <= self.clk;
        self.poke();
    }

    /// Onde `at` cai na RAM do cartucho, para as que são menores que uma página.
    fn sram_index(&self, at: u32) -> Option<usize> {
        (!self.sram.is_empty() && self.entry(at) & SRAM_PAGE == SRAM_PAGE)
            .then(|| at as usize % self.sram.len())
    }
}

/// página de RAM de cartucho que vai pelo caminho longo
const SRAM_PAGE: usize = SLOW | 64;

#[inline(always)]
fn page(e: usize, at: u32) -> *const u8 {
    with_exposed_provenance(e & !(PAGE - 1) | at as usize & PAGE - 1)
}

#[inline(always)]
fn page_mut(e: usize, at: u32) -> *mut u8 {
    with_exposed_provenance_mut(e & !(PAGE - 1) | at as usize & PAGE - 1)
}

fn build_map(
    map: &mut [usize; PAGES],
    rom: &[u8],
    wram: &mut [u8; 0x2_0000],
    sram: &mut [u8],
    layout: cart::Layout,
) {
    let rom_at = rom.as_ptr().expose_provenance();
    let wram_at = wram.as_mut_ptr().expose_provenance();
    let sram_at = sram.as_mut_ptr().expose_provenance();
    for (n, e) in map.iter_mut().enumerate() {
        let (bank, p) = (n >> 3, n & 7);
        let system = bank & 0x40 == 0;
        *e = if bank & 0xFE == 0x7E {
            wram_at + ((bank & 1) << 16 | p << 13) | 8
        } else if system && p == 0 {
            wram_at | 8
        } else if system && p < 3 {
            // $2000 a $5FFF: os registradores
            SLOW | 6
        } else if let Some(k) = sram_page(layout, bank, p, sram.len()) {
            if sram.len() < PAGE {
                SRAM_PAGE | 8
            } else {
                sram_at + (k * PAGE) % sram.len() | 8
            }
        } else if let Some(at) =
            cart::rom_page(layout, bank, p, rom.len()).filter(|at| at + PAGE <= rom.len())
        {
            rom_at + at | 8 | READ_ONLY
        } else {
            SLOW | 8
        };
    }
}

/// Que página da RAM do cartucho aparece aqui, se aparece alguma.
fn sram_page(layout: cart::Layout, bank: usize, p: usize, size: usize) -> Option<usize> {
    if size == 0 {
        return None;
    }
    match layout {
        cart::Layout::LoRom => {
            (matches!(bank & 0x7F, 0x70..=0x7F) && p < 4).then(|| (bank & 15) * 4 + p)
        }
        _ => (bank & 0x7F >= 0x20 && bank & 0x40 == 0 && p == 3).then_some(bank & 0x1F),
    }
}
