//! Mappers 0 (NROM), 1 (MMC1), 2 (UxROM), 3 (CNROM), 4 (MMC3), 5 (MMC5), 7 (AxROM), 9 (MMC2),
//! 10 (MMC4), 11 (Color Dreams), 16 (Bandai FCG), 19 (Namco 163), 23/25 (VRC2 e VRC4), 24/26
//! (VRC6), 33 (Taito TC0190), 34 (BNROM e NINA-001), 64 (RAMBO-1), 69 (Sunsoft FME-7), 91, 111
//! (GTROM) e 118 (TxSROM). Referências: NESdev Wiki e os mappers do Mesen.
//! Porte de `firmware/src/nes/mapper.c`. Diferenças de forma, sem mudar o comportamento:
//! - as páginas do CPU de $6000-$FFFF ficam aqui como deslocamentos ([`Mapper::prg`],
//!   [`Mapper::wram`]) em vez de ponteiros na tabela do sistema;
//! - a linha de IRQ do CPU é sempre igual a [`Mapper::irq_flag`] no C (toda mudança de uma
//!   acompanha a outra), então o sistema copia a flag depois de cada chamada.

use crate::Ppu;
use crate::ppu::NAMES;

/// as duas tabelas de nomes do console e, no MMC5, a ExRAM e a de preenchimento
const NT_A: u16 = NAMES;
const NT_B: u16 = NAMES + 0x400;
const NT_EXRAM: u16 = NAMES + 0x800;
const NT_FILL: u16 = NAMES + 0xC00;

/// O que aparece numa página de 2 KB de $6000-$7FFF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wram {
    /// PRG-RAM, a partir deste deslocamento (leitura e escrita)
    Ram(u16),
    /// PRG-ROM, a partir deste deslocamento (só leitura)
    Rom(u32),
    /// nada: o barramento aberto responde
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mirror {
    Vertical,
    Horizontal,
    SingleA,
    SingleB,
}

#[derive(Clone, Debug)]
pub struct Mapper {
    pub id: u8,
    prg_size: u32,
    chr_ram_size: u32,
    vertical_mirroring: bool,
    four_screen: bool,
    /// deslocamento na PRG-ROM de cada banco de 8 KB de $8000-$FFFF
    pub prg: [u32; 4],
    /// páginas de 2 KB de $6000-$7FFF
    pub wram: [Wram; 4],

    /// registradores de banco (uso depende do mapper)
    pub reg: [u8; 16],
    /// MMC3: $8000; FME-7: comando; MMC1: qual dos dois bancos de CHR foi escrito por último
    pub select: u8,
    /// MMC1: registrador serial
    pub shift: u8,
    pub shift_n: u8,
    /// MMC1: escritas em ciclos seguidos são ignoradas
    pub last_write_cycle: u32,
    /// MMC1: $8000-$9FFF
    pub control: u8,
    pub irq_latch: u8,
    pub irq_counter: u8,
    pub irq_reload: bool,
    pub irq_enabled: bool,
    pub irq_flag: bool,
    /// FME-7 e Bandai FCG
    pub irq_counter16: u16,
    /// Bandai FCG: o valor que $800A copia para o contador
    pub irq_latch16: u16,
    pub irq_count_enabled: bool,
    /// VRC: modo linha = a cada 341/3 ciclos de CPU
    pub vrc_prescaler: i16,
    pub vrc_cycle_mode: bool,
    pub vrc_enable_after_ack: bool,
    /// VRC4: banco de 1 KB de cada página da CHR (4 bits baixos e 5 altos, escritos à parte)
    pub bank: [u16; 8],
    /// MMC5: modo da CHR, modo da ExRAM e os dois fatores da multiplicação
    chr_mode: u8,
    ram_mode: u8,
    factor: [u8; 2],
    /// MMC5: a linha pedida chegou e o jogo ainda não leu $5204
    irq_pending: bool,
    /// Namco 163: a RAM de 128 bytes do chip e o endereço (bit 7 = avança a cada acesso)
    chip_ram: [u8; 128],
    chip_addr: u8,
    /// true para os mappers com contador de ciclos de CPU: chamar [`Mapper::cpu_cycle`] a cada
    /// ciclo
    pub has_cpu_cycle: bool,
    /// a ROM também responde nas escritas em $8000-$FFFF: vale o E do valor com o byte da ROM
    pub bus_conflicts: bool,
    /// as escritas na RAM de $6000-$7FFF também chegam a [`Mapper::write`] (NINA-001)
    pub sees_ram_writes: bool,
}

impl Mapper {
    pub fn supported(id: u8) -> bool {
        matches!(
            id,
            0..=5
                | 7
                | 9..=11
                | 16
                | 19
                | 23..=26
                | 33
                | 34
                | 64
                | 69
                | 91
                | 111
                | 118
                | 159
        )
    }

    /// Os mappers com o contador de IRQ dos VRC da Konami.
    fn vrc_irq(&self) -> bool {
        matches!(self.id, 23..=26)
    }

    /// Os campos antes de ligar: a parte de [`Mapper::new`] que não depende da PPU, em `const`.
    const fn raw(
        id: u8,
        prg_size: u32,
        chr_ram_size: u32,
        vertical_mirroring: bool,
        four_screen: bool,
    ) -> Self {
        Mapper {
            id,
            prg_size,
            chr_ram_size,
            vertical_mirroring,
            four_screen,
            prg: [0; 4],
            wram: [
                Wram::Ram(0),
                Wram::Ram(0x800),
                Wram::Ram(0x1000),
                Wram::Ram(0x1800),
            ],
            reg: [0; 16],
            select: 0,
            shift: 0,
            shift_n: 0,
            last_write_cycle: 0,
            control: 0,
            irq_latch: 0,
            irq_counter: 0,
            irq_reload: false,
            irq_enabled: false,
            irq_flag: false,
            irq_counter16: 0,
            irq_latch16: 0,
            irq_count_enabled: false,
            vrc_prescaler: 0,
            vrc_cycle_mode: false,
            vrc_enable_after_ack: false,
            bank: [0; 8],
            chr_mode: 0,
            ram_mode: 0,
            factor: [0; 2],
            irq_pending: false,
            chip_ram: [0; 128],
            chip_addr: 0,
            has_cpu_cycle: matches!(id, 16 | 19 | 23..=26 | 69),
            bus_conflicts: false,
            sees_ram_writes: false,
        }
    }

    /// Mapper sem cartucho: só ocupa o lugar num console ainda não ligado (`Nes::blank`).
    pub const fn blank() -> Self {
        Self::raw(0, 0, 0, false, false)
    }

    /// Mapper ligado (o `mapper_init` do C). A PPU recebe as páginas de CHR e de nomes e o
    /// gancho de A12 (MMC3). `chr_ram_size` só vale quando a PPU não tem CHR-ROM.
    pub fn new(
        id: u8,
        prg_size: u32,
        chr_ram_size: u32,
        vertical_mirroring: bool,
        four_screen: bool,
        ppu: &mut Ppu,
    ) -> Self {
        let (id, chr_ram_size) = match id {
            // a placa do 16 com outra EEPROM, e a EEPROM não é emulada ([`Mapper::read`])
            159 => (16, chr_ram_size),
            // dois bancos de padrões nos 16 KB de baixo e dois de tabelas de nomes nos de cima
            111 => (111, 0x4000),
            _ => (id, chr_ram_size),
        };
        let mut m = Self::raw(id, prg_size, chr_ram_size, vertical_mirroring, four_screen);
        ppu.chr_writable = ppu.chr_rom.is_empty();
        ppu.a12_hook = matches!(id, 4 | 91 | 118);
        ppu.line_hook = id == 5;
        ppu.fill_table = id == 5;
        ppu.latch_hook = matches!(id, 9 | 10);
        ppu.latch_narrow = id == 9;
        m.mirroring(
            ppu,
            if m.vertical_mirroring {
                Mirror::Vertical
            } else {
                Mirror::Horizontal
            },
        );
        m.prg_16k(0, 0);
        m.prg_16k(1, -1);
        m.chr_8k(ppu, 0);
        match id {
            1 => {
                m.control = 0x0C;
                m.mmc1_update(ppu);
            }
            4 | 118 => {
                m.reg[6] = 0;
                m.reg[7] = 1;
                m.mmc3_update(ppu);
            }
            5 => {
                // 4 bancos de 8 KB, com o último em $E000
                m.control = 3;
                m.reg[3] = 0xFF;
                m.mmc5_prg();
            }
            7 => {
                m.prg_32k(0);
                m.mirroring(ppu, Mirror::SingleA);
            }
            9 | 10 => {
                if id == 9 {
                    for (slot, bank) in [(0, 0), (1, -3), (2, -2), (3, -1)] {
                        m.prg_8k(slot, bank);
                    }
                }
                ppu.latch = [1; 2];
                ppu.latch_chr = [[0; 2]; 2];
                ppu.latch_apply(0);
                ppu.latch_apply(1);
            }
            11 => {
                m.prg_32k(0);
                m.bus_conflicts = true;
            }
            16 => {
                m.prg_16k(1, 0x0F);
                // $6000-$7FFF são registradores (FCG-1/2) e a leitura da EEPROM
                m.wram = [Wram::Open; 4];
            }
            19 | 69 => m.prg_8k(3, -1),
            23 | 25 => {
                for slot in 0..8 {
                    m.chr_1k(ppu, slot, 0);
                }
                m.vrc4_prg();
            }
            34 => {
                m.prg_32k(0);
                // sem CHR-ROM é a BNROM; com ela, a NINA-001, de registradores em $7FFD-$7FFF
                m.bus_conflicts = ppu.chr_rom.is_empty();
                m.sees_ram_writes = !m.bus_conflicts;
            }
            64 => m.rambo1_update(ppu),
            91 => m.wram = [Wram::Open; 4],
            111 => {
                m.wram = [Wram::Open; 4];
                m.gtrom_write(ppu, 0);
            }
            _ => {}
        }
        m
    }

    // ---- utilitários de banco ----
    /// slot 0-3 = $8000/$A000/$C000/$E000
    fn prg_8k(&mut self, slot: usize, bank: i32) {
        let count = (self.prg_size / 0x2000) as i32;
        let mut bank = bank;
        if bank < 0 {
            bank += count;
        }
        self.prg[slot] = (bank % count) as u32 * 0x2000;
    }
    /// slot 0-1 = $8000/$C000
    fn prg_16k(&mut self, slot: usize, bank: i32) {
        let count = (self.prg_size / 0x4000) as i32;
        let mut bank = bank;
        if bank < 0 {
            bank += count;
        }
        bank %= count;
        self.prg_8k(slot * 2, bank * 2);
        self.prg_8k(slot * 2 + 1, bank * 2 + 1);
    }
    fn prg_32k(&mut self, bank: i32) {
        self.prg_16k(0, bank * 2);
        self.prg_16k(1, bank * 2 + 1);
    }

    fn chr_1k(&self, ppu: &mut Ppu, slot: usize, bank: i32) {
        let size = if ppu.chr_rom.is_empty() {
            self.chr_ram_size
        } else {
            ppu.chr_rom.len() as u32
        };
        let count = (size / 0x400) as i32;
        ppu.set_chr(slot, (bank % count) as u32 * 0x400);
    }
    fn chr_2k(&self, ppu: &mut Ppu, slot: usize, bank: i32) {
        self.chr_1k(ppu, slot, bank * 2);
        self.chr_1k(ppu, slot + 1, bank * 2 + 1);
    }
    fn chr_4k(&self, ppu: &mut Ppu, slot: usize, bank: i32) {
        for i in 0..4 {
            self.chr_1k(ppu, slot + i, bank * 4 + i as i32);
        }
    }
    fn chr_8k(&self, ppu: &mut Ppu, bank: i32) {
        for i in 0..8 {
            self.chr_1k(ppu, i, bank * 8 + i as i32);
        }
    }

    /// Espelhamento das tabelas de nomes. Uma placa com as quatro telas não espelha nada.
    fn mirroring(&self, ppu: &mut Ppu, mode: Mirror) {
        ppu.nt = match mode {
            _ if self.four_screen => [NT_A, NT_B, NAMES + 0x800, NAMES + 0xC00],
            Mirror::Vertical => [NT_A, NT_B, NT_A, NT_B],
            Mirror::Horizontal => [NT_A, NT_A, NT_B, NT_B],
            Mirror::SingleA => [NT_A; 4],
            Mirror::SingleB => [NT_B; 4],
        };
    }

    // ---- MMC1 ----
    fn mmc1_update(&mut self, ppu: &mut Ppu) {
        const MIR: [Mirror; 4] = [
            Mirror::SingleA,
            Mirror::SingleB,
            Mirror::Vertical,
            Mirror::Horizontal,
        ];
        self.mirroring(ppu, MIR[usize::from(self.control & 3)]);
        if self.control & 0x10 != 0 {
            self.chr_4k(ppu, 0, i32::from(self.reg[0]));
            self.chr_4k(ppu, 4, i32::from(self.reg[1]));
        } else {
            self.chr_8k(ppu, i32::from(self.reg[0] >> 1));
        }
        self.mmc1_prg();
    }

    fn mmc1_prg(&mut self) {
        // SUROM (512 KB, Dragon Warrior III): a linha de cima da PRG sai do bit 4 do banco de
        // CHR, o último dos dois que o jogo escreveu
        let high = if self.prg_size == 0x80000 {
            let last = usize::from(self.select != 0 && self.control & 0x10 != 0);
            i32::from(self.reg[last] & 0x10)
        } else {
            0
        };
        let prg = i32::from(self.reg[2] & 0x0F) | high;
        match (self.control >> 2) & 3 {
            0 | 1 => self.prg_32k(prg >> 1),
            2 => {
                self.prg_16k(0, high);
                self.prg_16k(1, prg);
            }
            _ => {
                self.prg_16k(0, prg);
                self.prg_16k(1, 0x0F | high);
            }
        }
    }

    fn mmc1_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8, cycles: u32) {
        let consecutive = cycles.wrapping_sub(self.last_write_cycle) < 2; // escritas duplas de RMW: só a primeira vale
        self.last_write_cycle = cycles;
        if v & 0x80 != 0 {
            self.shift = 0;
            self.shift_n = 0;
            self.control |= 0x0C;
            self.mmc1_prg();
            return;
        }
        if consecutive {
            return;
        }
        self.shift |= (v & 1) << self.shift_n;
        self.shift_n += 1;
        if self.shift_n < 5 {
            return;
        }
        let v = self.shift;
        self.shift = 0;
        self.shift_n = 0;
        match (addr >> 13) & 3 {
            0 => self.control = v,
            3 => {
                self.reg[2] = v;
                self.mmc1_prg();
                return;
            }
            r => {
                self.reg[usize::from(r) - 1] = v;
                self.select = (r - 1) as u8;
            }
        }
        self.mmc1_update(ppu);
    }

    // ---- MMC3 ----
    fn mmc3_prg(&mut self) {
        if self.select & 0x40 != 0 {
            self.prg_8k(0, -2);
            self.prg_8k(2, i32::from(self.reg[6]));
        } else {
            self.prg_8k(0, i32::from(self.reg[6]));
            self.prg_8k(2, -2);
        }
        self.prg_8k(1, i32::from(self.reg[7]));
        self.prg_8k(3, -1);
    }

    /// O banco de CHR do registrador `r` (0 e 1 são de 2 KB; 2 a 5, de 1 KB).
    fn mmc3_chr(&self, ppu: &mut Ppu, r: usize) {
        let inv = if self.select & 0x80 != 0 { 4 } else { 0 }; // inversão de A12: troca as metades da CHR
        let bank = i32::from(self.reg[r]);
        if r < 2 {
            self.chr_2k(ppu, (r * 2) ^ inv, bank >> 1);
        } else {
            self.chr_1k(ppu, (r + 2) ^ inv, bank);
        }
    }

    fn mmc3_update(&mut self, ppu: &mut Ppu) {
        self.mmc3_prg();
        for r in 0..6 {
            self.mmc3_chr(ppu, r);
        }
    }

    fn mmc3_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        match addr & 0xE001 {
            0x8000 => {
                let moved = self.select ^ v;
                self.select = v;
                if moved & 0x80 != 0 {
                    self.mmc3_update(ppu);
                } else if moved & 0x40 != 0 {
                    self.mmc3_prg();
                }
            }
            0x8001 => {
                let r = usize::from(self.select & 7);
                if self.id == 118 {
                    // TxSROM: o bit 7 do banco de CHR escolhe a tabela de nomes. Os bancos de
                    // 2 KB valem por duas tabelas; com as metades da CHR trocadas, são os de 1 KB
                    let table = NT_A + u16::from(v >> 7) * 0x400;
                    match (self.select & 0x80 != 0, r) {
                        (false, 0) => ppu.nt[..2].fill(table),
                        (false, 1) => ppu.nt[2..].fill(table),
                        (true, 2..=5) => ppu.nt[r - 2] = table,
                        _ => {}
                    }
                }
                self.reg[r] = v;
                if r < 6 {
                    self.mmc3_chr(ppu, r);
                } else {
                    self.mmc3_prg();
                }
            }
            0xA000 if self.id != 118 => self.mirror_bit(ppu, v),
            0xC000 => self.irq_latch = v,
            0xC001 => {
                self.irq_counter = 0;
                self.irq_reload = true;
            }
            0xE000 => {
                self.irq_enabled = false;
                self.irq_flag = false;
            }
            0xE001 => self.irq_enabled = true,
            _ => {} // $A001: proteção da PRG-RAM, ignorada
        }
    }

    /// O bit 0 escolhe o espelhamento, como em quase todos os chips da Nintendo.
    fn mirror_bit(&self, ppu: &mut Ppu, v: u8) {
        let mode = if v & 1 != 0 {
            Mirror::Horizontal
        } else {
            Mirror::Vertical
        };
        self.mirroring(ppu, mode);
    }

    // ---- MMC2 (9) e MMC4 (10) ----
    /// Dois bancos de 4 KB para cada metade da CHR; a PPU troca de um para o outro ao buscar os
    /// tiles $FD e $FE ([`Ppu::latch_apply`]).
    fn mmc2_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        match addr >> 12 {
            0xA if self.id == 9 => self.prg_8k(0, i32::from(v & 0x0F)),
            0xA => self.prg_16k(0, i32::from(v & 0x0F)),
            r @ 0xB..=0xE => {
                let r = usize::from(r - 0xB);
                let bank = usize::from(v & 0x1F) * 0x1000 % ppu.chr_rom.len().max(0x1000);
                ppu.latch_chr[r >> 1][r & 1] = bank as u32;
                ppu.latch_apply(r >> 1);
            }
            0xF => self.mirror_bit(ppu, v),
            _ => {}
        }
    }

    // ---- MMC5 (5) ----
    // shortcut: só o que o Castlevania III usa. Faltam a divisão vertical da tela ($5200), os
    // atributos estendidos da ExRAM (modo 1), a PRG-RAM em bancos ou em $8000-$DFFF, os bits
    // altos da CHR ($5130) e o som; completar quando entrar outro jogo de MMC5 na coleção.
    fn mmc5_prg(&mut self) {
        let bank = |i: usize| i32::from(self.reg[i] & 0x7F);
        let b = [bank(0), bank(1), bank(2), bank(3)];
        match self.control {
            0 => self.prg_32k(b[3] >> 2),
            1 => {
                self.prg_16k(0, b[1] >> 1);
                self.prg_16k(1, b[3] >> 1);
            }
            mode => {
                if mode == 2 {
                    self.prg_16k(0, b[1] >> 1);
                } else {
                    self.prg_8k(0, b[0]);
                    self.prg_8k(1, b[1]);
                }
                self.prg_8k(2, b[2]);
                self.prg_8k(3, b[3]);
            }
        }
    }

    /// Com sprites de 16 linhas, $5120-$5127 (`reg[4..12]`) valem para eles e $5128-$512B
    /// (`reg[12..]`) para o fundo; com sprites de 8, os primeiros valem para tudo. O sistema
    /// chama isto também quando o jogo escreve em $2000, que é onde o tamanho muda.
    pub fn mmc5_chr(&self, ppu: &mut Ppu) {
        let count = (ppu.chr_rom.len() / 0x400) as u32;
        if count == 0 {
            return;
        }
        // páginas de 1 KB por banco: 8, 4, 2 ou 1
        let size = 8usize >> self.chr_mode;
        let page = |bank: u8, slot: usize| {
            (u32::from(bank) * size as u32 + (slot % size) as u32) % count * 0x400
        };
        let large = ppu.ctrl & 0x20 != 0;
        for slot in 0..8 {
            let last = slot | (size - 1); // vale o registrador da última página do banco
            let sprite = page(self.reg[4 + last], slot);
            if large {
                ppu.set_chr(slot, page(self.reg[12 + (last & 3)], slot));
                ppu.set_spr_chr(slot, sprite);
            } else {
                ppu.set_chr(slot, sprite);
            }
        }
    }

    fn mmc5_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        match addr {
            0x5100 => {
                self.control = v & 3;
                self.mmc5_prg();
            }
            0x5101 => {
                self.chr_mode = v & 3;
                self.mmc5_chr(ppu);
            }
            0x5104 => self.ram_mode = v & 3,
            0x5105 => {
                for (i, nt) in ppu.nt.iter_mut().enumerate() {
                    *nt = NAMES + u16::from(v >> (i * 2) & 3) * 0x400;
                }
            }
            0x5106 | 0x5107 => {
                ppu.settle();
                let (tiles, atts) = ppu.vram[usize::from(NT_FILL)..][..0x400].split_at_mut(0x3C0);
                if addr == 0x5106 {
                    tiles.fill(v);
                } else {
                    atts.fill((v & 3) * 0x55);
                }
            }
            0x5114..=0x5117 => {
                self.reg[usize::from(addr - 0x5114)] = v;
                self.mmc5_prg();
            }
            0x5120..=0x512B => {
                self.reg[4 + usize::from(addr - 0x5120)] = v;
                self.mmc5_chr(ppu);
            }
            0x5203 => {
                ppu.line_target = u16::from(v);
                ppu.event_valid = false;
            }
            0x5204 => {
                self.irq_enabled = v & 0x80 != 0;
                self.irq_flag = self.irq_enabled && self.irq_pending;
            }
            0x5205 => self.factor[0] = v,
            0x5206 => self.factor[1] = v,
            0x5C00..=0x5FFF if self.ram_mode != 3 => {
                // nos modos em que a ExRAM é tabela de nomes, fora do desenho entra 0
                let open = self.ram_mode == 2 || ppu.line_count != 0;
                ppu.settle();
                ppu.vram[usize::from(NT_EXRAM + (addr & 0x3FF))] = if open { v } else { 0 };
            }
            _ => {}
        }
    }

    fn mmc5_read(&mut self, ppu: &Ppu, addr: u16) -> Option<u8> {
        let product = u16::from(self.factor[0]) * u16::from(self.factor[1]);
        match addr {
            0x5204 => {
                let v = u8::from(self.irq_pending) << 7 | u8::from(ppu.line_count != 0) << 6;
                self.irq_pending = false;
                self.irq_flag = false;
                Some(v)
            }
            0x5205 => Some(product as u8),
            0x5206 => Some((product >> 8) as u8),
            0x5C00..=0x5FFF if self.ram_mode >= 2 => {
                Some(ppu.vram[usize::from(NT_EXRAM + (addr & 0x3FF))])
            }
            _ => None,
        }
    }

    /// A PPU passou pela linha pedida (`hit`), ou o CPU está entrando na NMI (`nmi`): ler o vetor
    /// dela faz o chip esquecer a linha.
    pub fn mmc5_lines(&mut self, hit: bool, nmi: bool) {
        self.irq_pending = (self.irq_pending || hit) && !nmi;
        self.irq_flag = self.irq_enabled && self.irq_pending;
    }

    // ---- Namco 163 (19) ----
    // shortcut: sem o som do chip e sem a proteção da PRG-RAM ($F800); nenhum jogo da coleção
    // põe a CHR-ROM no lugar de uma tabela de nomes, nem o contrário, e isso também falta.
    fn namco_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        match addr & 0xF800 {
            0x4800 => {
                self.chip_ram[usize::from(self.chip_addr & 0x7F)] = v;
                self.chip_step();
            }
            0x5000 => {
                self.irq_counter16 = (self.irq_counter16 & 0xFF00) | u16::from(v);
                self.irq_flag = false;
            }
            0x5800 => {
                self.irq_counter16 = (self.irq_counter16 & 0x00FF) | u16::from(v) << 8;
                self.irq_flag = false;
            }
            r @ 0x8000..=0xB800 => {
                self.chr_1k(ppu, usize::from((r - 0x8000) >> 11), i32::from(v));
            }
            r @ 0xC000..=0xD800 => {
                ppu.nt[usize::from((r - 0xC000) >> 11)] = NT_A + u16::from(v & 1) * 0x400;
            }
            r @ 0xE000..=0xF000 => {
                self.prg_8k(usize::from((r - 0xE000) >> 11), i32::from(v & 0x3F));
            }
            0xF800 => self.chip_addr = v,
            _ => {}
        }
    }

    fn namco_read(&mut self, addr: u16) -> Option<u8> {
        match addr & 0xF800 {
            0x4800 => {
                let v = self.chip_ram[usize::from(self.chip_addr & 0x7F)];
                self.chip_step();
                Some(v)
            }
            0x5000 => Some(self.irq_counter16 as u8),
            0x5800 => Some((self.irq_counter16 >> 8) as u8),
            _ => None,
        }
    }

    /// Depois de um acesso à RAM do chip: o endereço avança se o bit 7 dele pede.
    fn chip_step(&mut self) {
        if self.chip_addr & 0x80 != 0 {
            self.chip_addr = 0x80 | (self.chip_addr.wrapping_add(1) & 0x7F);
        }
    }

    // ---- RAMBO-1 da Tengen (64) ----
    // shortcut: sem a IRQ. O único jogo da coleção (Shinobi) nunca a liga, e o vetor dele é um
    // RTI; outro jogo com o chip vai precisar do contador, por linha ou por ciclos.
    fn rambo1_prg(&mut self) {
        let order = if self.select & 0x40 != 0 {
            [15, 6, 7]
        } else {
            [6, 7, 15]
        };
        for (slot, i) in order.into_iter().enumerate() {
            self.prg_8k(slot, i32::from(self.reg[i]));
        }
        self.prg_8k(3, -1);
    }

    fn rambo1_update(&mut self, ppu: &mut Ppu) {
        self.rambo1_prg();
        let r = self.reg.map(i32::from);
        // dois bancos de 2 KB, ou quatro de 1 KB com o bit 5, e quatro de 1 KB na outra metade
        let odd = if self.select & 0x20 != 0 {
            [r[8], r[9]]
        } else {
            [r[0] + 1, r[1] + 1]
        };
        let inv = if self.select & 0x80 != 0 { 4 } else { 0 };
        let banks = [r[0], odd[0], r[1], odd[1], r[2], r[3], r[4], r[5]];
        for (slot, bank) in banks.into_iter().enumerate() {
            self.chr_1k(ppu, slot ^ inv, bank);
        }
    }

    fn rambo1_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        match addr & 0xE001 {
            0x8000 => self.select = v, // só vale no próximo $8001
            0x8001 => {
                let r = self.select & 0x0F;
                self.reg[usize::from(r)] = v;
                if matches!(r, 6 | 7 | 15) {
                    self.rambo1_prg();
                } else {
                    self.rambo1_update(ppu);
                }
            }
            0xA000 => self.mirror_bit(ppu, v),
            _ => {}
        }
    }

    // ---- GTROM (111) ----
    // shortcut: a gravação da própria flash (o save dos jogos desta placa) não existe aqui, e
    // $3000-$3EFF espelha $2000-$2EFF, que no cartucho é RAM à parte.
    fn gtrom_write(&mut self, ppu: &mut Ppu, v: u8) {
        self.prg_32k(i32::from(v & 0x0F));
        self.chr_8k(ppu, i32::from(v >> 4 & 1));
        let names = 0x4000 + u16::from(v >> 5 & 1) * 0x2000;
        ppu.nt = [names, names + 0x400, names + 0x800, names + 0xC00];
    }

    /// Quantas subidas de A12 (ou, no MMC5, passagens pela linha pedida) faltam para a IRQ
    /// ligar; 0 = não vai ligar. É o que a PPU usa para prever até onde pode andar sozinha.
    pub fn irq_need(&self) -> u32 {
        if !self.irq_enabled || self.irq_flag {
            0
        } else if self.id == 5 {
            1
        } else if self.irq_counter == 0 || self.irq_reload {
            u32::from(self.irq_latch) + 1
        } else {
            u32::from(self.irq_counter)
        }
    }

    /// Borda de subida de A12 na PPU (filtrada): o MMC3 conta uma linha.
    pub fn a12_rise(&mut self) {
        if self.irq_counter == 0 || self.irq_reload {
            self.irq_counter = self.irq_latch;
            self.irq_reload = false;
        } else {
            self.irq_counter -= 1;
        }
        if self.irq_counter == 0 && self.irq_enabled {
            self.irq_flag = true;
        }
    }

    // ---- Sunsoft FME-7 ----
    fn fme7_map_6000(&mut self) {
        let r = self.reg[8];
        let count = self.prg_size / 0x2000;
        for (i, page) in self.wram.iter_mut().enumerate() {
            *page = if r & 0x40 != 0 {
                if r & 0x80 != 0 {
                    Wram::Ram(i as u16 * 0x800)
                } else {
                    Wram::Open
                }
            } else {
                Wram::Rom(u32::from(r & 0x3F) % count * 0x2000 + i as u32 * 0x800)
            };
        }
    }

    fn fme7_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        if addr < 0x8000 {
            return; // $6000 em modo ROM: escrita sem efeito
        }
        if addr < 0xA000 {
            self.select = v & 0x0F;
            return;
        }
        if addr >= 0xC000 {
            return; // $C000-$FFFF: som 5B, ainda não implementado
        }
        match self.select {
            c @ 0..8 => self.chr_1k(ppu, usize::from(c), i32::from(v)),
            8 => {
                self.reg[8] = v;
                self.fme7_map_6000();
            }
            c @ 9..12 => self.prg_8k(usize::from(c - 9), i32::from(v & 0x3F)),
            12 => {
                const MIR: [Mirror; 4] = [
                    Mirror::Vertical,
                    Mirror::Horizontal,
                    Mirror::SingleA,
                    Mirror::SingleB,
                ];
                self.mirroring(ppu, MIR[usize::from(v & 3)]);
            }
            13 => {
                self.irq_enabled = v & 1 != 0;
                self.irq_count_enabled = v & 0x80 != 0;
                self.irq_flag = false;
            }
            14 => self.irq_counter16 = (self.irq_counter16 & 0xFF00) | u16::from(v),
            _ => self.irq_counter16 = (self.irq_counter16 & 0x00FF) | (u16::from(v) << 8),
        }
    }

    // ---- Konami VRC6 (24 = VRC6a, 26 = VRC6b com A0/A1 trocados) ----
    fn vrc6_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        if addr < 0x8000 {
            return;
        }
        let addr = if self.id == 26 {
            (addr & 0xFFFC) | ((addr & 1) << 1) | ((addr & 2) >> 1)
        } else {
            addr
        };
        match addr & 0xF003 {
            0x8000..=0x8003 => self.prg_16k(0, i32::from(v & 0x0F)),
            0xC000..=0xC003 => self.prg_8k(2, i32::from(v & 0x1F)),
            0xB003 => {
                // só o modo de CHR 0 (bancos de 1 KB), o que os jogos da Konami usam
                const MIR: [Mirror; 4] = [
                    Mirror::Vertical,
                    Mirror::Horizontal,
                    Mirror::SingleA,
                    Mirror::SingleB,
                ];
                self.mirroring(ppu, MIR[usize::from((v >> 2) & 3)]);
            }
            0xD000..=0xD003 => self.chr_1k(ppu, usize::from(addr & 3), i32::from(v)),
            0xE000..=0xE003 => self.chr_1k(ppu, 4 + usize::from(addr & 3), i32::from(v)),
            0xF000..=0xF002 => self.vrc_irq_write(addr & 3, v),
            _ => {} // $9000-$B002: o som do VRC6, que fica na APU
        }
    }

    /// Os registradores de IRQ dos VRC: `r` 0 = latch, 1 = controle, 2 = reconhecimento.
    fn vrc_irq_write(&mut self, r: u16, v: u8) {
        match r {
            0 => self.irq_latch = v,
            1 => {
                self.vrc_enable_after_ack = v & 1 != 0;
                self.irq_enabled = v & 2 != 0;
                self.vrc_cycle_mode = v & 4 != 0;
                if self.irq_enabled {
                    self.irq_counter = self.irq_latch;
                    self.vrc_prescaler = 341;
                }
                self.irq_flag = false;
            }
            _ => {
                self.irq_enabled = self.vrc_enable_after_ack;
                self.irq_flag = false;
            }
        }
    }

    // ---- Konami VRC2 e VRC4 (23 e 25) ----
    fn vrc4_prg(&mut self) {
        // o modo de PRG troca o banco de $8000 com o penúltimo
        let swap = usize::from(self.control) * 2;
        self.prg_8k(swap, i32::from(self.reg[0]));
        self.prg_8k(1, i32::from(self.reg[1]));
        self.prg_8k(2 - swap, -2);
        self.prg_8k(3, -1);
    }

    fn vrc4_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        if addr < 0x8000 {
            return;
        }
        // As linhas A0 e A1 do chip saem de linhas do endereço que mudam com a placa. Juntar as
        // duas ligações de cada mapper serve a todas, porque os jogos deixam em 0 as linhas que a
        // placa deles não usa (é o que o Mesen faz sem o banco de dados).
        let (a0, a1) = if self.id == 23 {
            ((addr | addr >> 2) & 1, (addr >> 1 | addr >> 3) & 1) // VRC2b e VRC4e
        } else {
            ((addr >> 1 | addr >> 3) & 1, (addr | addr >> 2) & 1) // VRC2c, VRC4b e VRC4d
        };
        let r = a1 << 1 | a0;
        match addr >> 12 {
            0x8 => {
                self.reg[0] = v & 0x1F;
                self.vrc4_prg();
            }
            0x9 if r < 2 => {
                const MIR: [Mirror; 4] = [
                    Mirror::Vertical,
                    Mirror::Horizontal,
                    Mirror::SingleA,
                    Mirror::SingleB,
                ];
                self.mirroring(ppu, MIR[usize::from(v & 3)]);
            }
            0x9 => {
                self.control = (v >> 1) & 1;
                self.vrc4_prg();
            }
            0xA => {
                self.reg[1] = v & 0x1F;
                self.vrc4_prg();
            }
            0xF if r < 2 => {
                // o latch chega em duas metades de 4 bits
                let shift = r * 4;
                self.irq_latch = (self.irq_latch & !(0x0F << shift)) | (v & 0x0F) << shift;
            }
            0xF => self.vrc_irq_write(r - 1, v),
            page => {
                // $B000-$E003: duas páginas de CHR por faixa, cada uma com dois registradores
                let slot = usize::from(page - 0xB) * 2 + usize::from(a1);
                let b = &mut self.bank[slot];
                *b = if a0 == 0 {
                    (*b & 0x1F0) | u16::from(v & 0x0F)
                } else {
                    (*b & 0x00F) | u16::from(v & 0x1F) << 4
                };
                let bank = i32::from(*b);
                self.chr_1k(ppu, slot, bank);
            }
        }
    }

    // ---- Bandai FCG (16) ----
    fn bandai_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        match addr & 0x0F {
            r @ 0..=7 => {
                if !ppu.chr_rom.is_empty() {
                    self.chr_1k(ppu, usize::from(r), i32::from(v));
                }
            }
            8 => self.prg_16k(0, i32::from(v & 0x0F)),
            9 => {
                const MIR: [Mirror; 4] = [
                    Mirror::Vertical,
                    Mirror::Horizontal,
                    Mirror::SingleA,
                    Mirror::SingleB,
                ];
                self.mirroring(ppu, MIR[usize::from(v & 3)]);
            }
            0xA => {
                // um bit só liga a contagem e a IRQ
                self.irq_enabled = v & 1 != 0;
                self.irq_count_enabled = self.irq_enabled;
                self.irq_counter16 = self.irq_latch16;
                self.irq_flag = false;
            }
            0xB => self.irq_latch16 = (self.irq_latch16 & 0xFF00) | u16::from(v),
            0xC => self.irq_latch16 = (self.irq_latch16 & 0x00FF) | u16::from(v) << 8,
            _ => {} // $xD: a EEPROM do save, que não existe aqui ([`Mapper::read`])
        }
    }

    // ---- mapper 91 (JY Company) ----
    fn m91_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        match addr & 0x7003 {
            r @ 0x6000..=0x6003 => self.chr_2k(ppu, usize::from(r & 3) * 2, i32::from(v)),
            0x7000 => self.prg_8k(0, i32::from(v & 0x0F)),
            0x7001 => self.prg_8k(1, i32::from(v & 0x0F)),
            0x7002 => {
                self.irq_enabled = false;
                self.irq_flag = false;
            }
            _ => {
                // o contador do MMC3, sempre de 8 em 8 linhas
                self.irq_latch = 7;
                self.irq_counter = 0;
                self.irq_reload = true;
                self.irq_enabled = true;
            }
        }
    }

    /// `k` clocks do contador do VRC: ao passar de $FF recarrega o latch e liga a IRQ.
    fn vrc_irq_clocks(&mut self, k: u32) {
        let s = 0x100 - u32::from(self.irq_counter); // clocks até o que recarrega
        if k >= s {
            self.irq_flag = true;
            let period = 0x100 - u32::from(self.irq_latch);
            self.irq_counter = self.irq_latch + ((k - s) % period) as u8;
        } else {
            self.irq_counter += k as u8;
        }
    }

    /// Esta escrita só mexe em bancos de PRG, ou no estado interno do chip: nada do que a PPU vê
    /// muda, nem a IRQ. O barramento a faz sem pôr a PPU em dia; é a troca de banco de toda
    /// chamada entre bancos, em alguns jogos centenas por quadro. Na dúvida, `false`.
    pub fn prg_only(&self, ppu: &Ppu, addr: u16, v: u8) -> bool {
        match (self.id, addr) {
            // só o 5º bit completa um registrador, e o bit 7 só muda o modo de PRG
            (1, 0x8000..) => v & 0x80 != 0 || self.shift_n < 4 || addr >= 0xE000,
            (2, 0x8000..) => true,
            (4 | 118, 0x8000..=0x9FFF) => match addr & 1 {
                0 => (v ^ self.select) & 0x80 == 0,
                _ => self.select & 7 >= 6,
            },
            (5, 0x5113..=0x5117) | (9 | 10, 0xA000..=0xAFFF) => true,
            (7, 0x8000..) => (v & 0x10 != 0) == (ppu.nt[0] == NT_B),
            (19, 0xE000..) => true,
            (23 | 25, 0x8000..=0x8FFF | 0xA000..=0xAFFF) => true,
            (24 | 26, 0x8000..=0x8FFF | 0xC000..=0xCFFF) => true,
            (34, 0x8000..) => true,
            (64, 0x8000..=0x9FFF) => addr & 1 == 0 || matches!(self.select & 0x0F, 6 | 7 | 15),
            (69, 0x8000..=0x9FFF) => true,
            (69, 0xA000..=0xBFFF) => matches!(self.select, 8..=11),
            _ => false,
        }
    }

    /// Escrita do CPU em $4020-$FFFF fora da RAM (e nela, com `sees_ram_writes`). `cycles` é o
    /// contador de ciclos do CPU (o MMC1 ignora a 2ª escrita de um read-modify-write).
    pub fn write(&mut self, ppu: &mut Ppu, addr: u16, v: u8, cycles: u32) {
        match self.id {
            1 if addr >= 0x8000 => self.mmc1_write(ppu, addr, v, cycles),
            2 if addr >= 0x8000 => self.prg_16k(0, i32::from(v & 0x0F)),
            3 if addr >= 0x8000 => self.chr_8k(ppu, i32::from(v & 3)),
            4 | 118 if addr >= 0x8000 => self.mmc3_write(ppu, addr, v),
            5 => self.mmc5_write(ppu, addr, v),
            7 if addr >= 0x8000 => {
                self.prg_32k(i32::from(v & 0x0F));
                let screen = if v & 0x10 != 0 {
                    Mirror::SingleB
                } else {
                    Mirror::SingleA
                };
                self.mirroring(ppu, screen);
            }
            9 | 10 => self.mmc2_write(ppu, addr, v),
            11 if addr >= 0x8000 => {
                self.prg_32k(i32::from(v & 0x0F));
                self.chr_8k(ppu, i32::from(v >> 4));
            }
            16 if addr >= 0x6000 => self.bandai_write(ppu, addr, v),
            19 => self.namco_write(ppu, addr, v),
            23 | 25 => self.vrc4_write(ppu, addr, v),
            24 | 26 => self.vrc6_write(ppu, addr, v),
            33 if addr >= 0x8000 => match addr & 0xA003 {
                0x8000 => {
                    self.prg_8k(0, i32::from(v & 0x3F));
                    let mode = if v & 0x40 != 0 {
                        Mirror::Horizontal
                    } else {
                        Mirror::Vertical
                    };
                    self.mirroring(ppu, mode);
                }
                0x8001 => self.prg_8k(1, i32::from(v & 0x3F)),
                0x8002 => self.chr_2k(ppu, 0, i32::from(v)),
                0x8003 => self.chr_2k(ppu, 2, i32::from(v)),
                r => self.chr_1k(ppu, 4 + usize::from(r & 3), i32::from(v)),
            },
            34 if self.bus_conflicts => {
                if addr >= 0x8000 {
                    self.prg_32k(i32::from(v));
                }
            }
            34 => match addr {
                0x7FFD => self.prg_32k(i32::from(v & 1)),
                0x7FFE => self.chr_4k(ppu, 0, i32::from(v & 0x0F)),
                0x7FFF => self.chr_4k(ppu, 4, i32::from(v & 0x0F)),
                // jogos de outros chips adaptados para o 34 trocam a PRG em $8000, como na
                // BNROM, e a CHR pelos registradores da NINA-001. O Mesen só aceita uma placa
                // de cada vez; o FCEUX aceita as duas juntas (boards/34.cpp), como aqui.
                0x8000.. => self.prg_32k(i32::from(v)),
                _ => {}
            },
            64 if addr >= 0x8000 => self.rambo1_write(ppu, addr, v),
            69 => self.fme7_write(ppu, addr, v),
            91 if (0x6000..0x8000).contains(&addr) => self.m91_write(ppu, addr, v),
            111 if addr & 0xD000 == 0x5000 => self.gtrom_write(ppu, v),
            _ => {}
        }
    }

    /// Leitura do CPU em $4020-$7FFF fora da RAM: `None` deixa o barramento aberto responder.
    pub fn read(&mut self, ppu: &Ppu, addr: u16, open_bus: u8) -> Option<u8> {
        match self.id {
            5 => self.mmc5_read(ppu, addr),
            19 => self.namco_read(addr),
            // Bandai: o bit 4 é a saída da EEPROM do save. shortcut: sem a EEPROM a linha fica
            // sempre em 0 (o jogo lê "aceito" e dados zerados, e roda sem save); para salvar,
            // emular a 24C01/24C02 aqui e na escrita de $800D
            16 if addr >= 0x6000 => Some(open_bus & 0xE7),
            _ => None,
        }
    }

    /// Um ciclo de CPU (só quando `has_cpu_cycle`).
    pub fn cpu_cycle(&mut self) {
        self.cpu_cycles(1);
    }

    /// `n` ciclos de CPU de uma vez: o mesmo que `cpu_cycle` chamado `n` vezes. O sistema só
    /// chama isto quando a IRQ prevista chega ou antes de uma escrita no mapper.
    pub fn cpu_cycles(&mut self, n: u32) {
        if n == 0 {
            return;
        }
        if matches!(self.id, 16 | 69) {
            if !self.irq_count_enabled {
                return;
            }
            // passa por 0 (e vira $FFFF) no tick em que o contador valia 0
            if n > u32::from(self.irq_counter16) && self.irq_enabled {
                self.irq_flag = true;
            }
            self.irq_counter16 = self.irq_counter16.wrapping_sub(n as u16);
        } else if self.id == 19 {
            // com o bit 15 ligado, conta até $7FFF, pede a IRQ e fica lá
            let left = u32::from(0x7FFF - (self.irq_counter16 & 0x7FFF));
            if self.irq_counter16 & 0x8000 != 0 && left != 0 {
                self.irq_counter16 += n.min(left) as u16;
                self.irq_flag |= n >= left;
            }
        } else if self.vrc_irq() {
            if !self.irq_enabled {
                return;
            }
            let k = if self.vrc_cycle_mode {
                n
            } else {
                // modo linha: o prescaler desce 3 por ciclo e soma 341 (um clock) ao chegar a <= 0
                let p = i64::from(self.vrc_prescaler);
                let d = 3 * i64::from(n);
                if d >= p {
                    let k = (d - p) / 341 + 1;
                    self.vrc_prescaler = (p - d + 341 * k) as i16;
                    k as u32
                } else {
                    self.vrc_prescaler = (p - d) as i16;
                    0
                }
            };
            if k > 0 {
                self.vrc_irq_clocks(k);
            }
        }
    }

    /// Em quantos ciclos (contando o próximo como 1) a IRQ do contador liga, se ligar.
    pub fn next_irq_in(&self) -> Option<u32> {
        if self.irq_flag {
            return None;
        }
        match self.id {
            16 | 69 if self.irq_count_enabled && self.irq_enabled => {
                Some(u32::from(self.irq_counter16) + 1)
            }
            19 if (0x8000..0xFFFF).contains(&self.irq_counter16) => {
                Some(u32::from(0xFFFF - self.irq_counter16))
            }
            23..=26 if self.irq_enabled => {
                let s = 0x100 - u32::from(self.irq_counter);
                if self.vrc_cycle_mode {
                    Some(s)
                } else {
                    let need = i64::from(self.vrc_prescaler) + 341 * (i64::from(s) - 1);
                    Some(((need + 2) / 3).max(1) as u32)
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Mapper, NT_A, NT_B, NT_EXRAM, NT_FILL};
    use crate::Ppu;

    /// 128 KB de CHR-ROM para os testes de banco
    static CHR: [u8; 0x20000] = [0; 0x20000];

    /// Mapper com 256 KB de PRG.
    fn mapper(id: u8, ppu: &mut Ppu) -> Mapper {
        Mapper::new(id, 0x40000, 0x2000, false, false, ppu)
    }

    /// AxROM, Color Dreams, Taito TC0190, mapper 91 e Bandai: cada bit no seu lugar.
    #[test]
    fn simple_boards_decode() {
        let mut ppu = Ppu::new(&CHR);
        let mut m = mapper(7, &mut ppu);
        m.write(&mut ppu, 0x8000, 0x13, 0);
        assert_eq!((m.prg[0], ppu.nt), (3 * 0x8000, [NT_B; 4]));

        let mut m = mapper(11, &mut ppu);
        m.write(&mut ppu, 0xFFFF, 0x52, 0);
        assert_eq!((m.prg[0], ppu.chr[0]), (2 * 0x8000, 5 * 0x2000));

        let mut m = mapper(33, &mut ppu);
        m.write(&mut ppu, 0x8000, 0x45, 0); // PRG 5 e espelhamento horizontal
        m.write(&mut ppu, 0x8002, 3, 0); // 2 KB de CHR em $0000
        m.write(&mut ppu, 0xA003, 9, 0); // 1 KB de CHR em $1C00
        assert_eq!(
            (m.prg[0], ppu.nt, ppu.chr[1], ppu.chr[7]),
            (5 * 0x2000, [NT_A, NT_A, NT_B, NT_B], 7 * 0x400, 9 * 0x400)
        );

        let mut m = mapper(91, &mut ppu);
        m.write(&mut ppu, 0x6002, 4, 0);
        m.write(&mut ppu, 0x7001, 9, 0);
        m.write(&mut ppu, 0x7003, 0, 0);
        assert_eq!(
            (ppu.chr[5], m.prg[1], m.irq_enabled, m.irq_latch),
            (9 * 0x400, 9 * 0x2000, true, 7)
        );

        let mut m = mapper(16, &mut ppu);
        m.write(&mut ppu, 0x800B, 0x10, 0);
        m.write(&mut ppu, 0x600A, 1, 0); // os registradores também respondem em $6000
        m.write(&mut ppu, 0x8008, 3, 0);
        assert_eq!((m.next_irq_in(), m.prg[0]), (Some(0x11), 3 * 0x4000));
    }

    /// O que `prg_only` promete, em todo chip e com escritas sorteadas: bancos de CHR, tabelas de
    /// nomes e IRQ ficam como estavam.
    #[test]
    fn prg_only_leaves_ppu_and_irq_alone() {
        let mut seed = 0x1234_5678u32;
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let seen = |m: &Mapper, ppu: &Ppu| {
            let irq = (m.irq_flag, m.irq_need(), m.next_irq_in(), m.irq_counter16);
            (ppu.chr, ppu.nt, ppu.latch_chr, irq)
        };
        let mut ids = 0;
        for id in (0..=255).filter(|&i| Mapper::supported(i)) {
            let mut ppu = Ppu::new(&CHR);
            let mut m = mapper(id, &mut ppu);
            let mut hits = 0;
            for n in 0..20_000u32 {
                let r = rand();
                let low = if r & 0x100 != 0 { 0x5000 } else { 0x8000 };
                let addr = low | (r >> 16) as u16 & 0x7FFF;
                let v = r as u8 & if r & 0x200 != 0 { 0xFF } else { 0x7F };
                let quiet = m.prg_only(&ppu, addr, v);
                let before = seen(&m, &ppu);
                m.write(&mut ppu, addr, v, n * 3);
                if quiet {
                    hits += 1;
                    assert!(
                        before == seen(&m, &ppu),
                        "mapper {id}: ${addr:04X} = {v:02X}"
                    );
                }
            }
            ids += u32::from(hits != 0);
        }
        assert!(ids >= 12, "só {ids} chips têm escrita que não mexe na PPU");
    }

    /// VRC2 e VRC4: as duas ligações de A0 e A1 de cada mapper chegam ao mesmo registrador, e
    /// $9002 troca o banco de $8000 com o penúltimo.
    #[test]
    fn vrc4_address_lines() {
        let mut ppu = Ppu::new(&CHR);
        // mapper, a metade alta do banco 0 e a baixa do banco 1 (A0 e A1 em cada ligação)
        for (id, a0, a1) in [
            (23u8, 0xB001u16, 0xB002u16),
            (23, 0xB004, 0xB008),
            (25, 0xB002, 0xB001),
            (25, 0xB008, 0xB004),
        ] {
            let mut m = mapper(id, &mut ppu);
            m.write(&mut ppu, 0xB000, 0x05, 0);
            m.write(&mut ppu, a0, 0x12, 0);
            m.write(&mut ppu, a1, 0x07, 0);
            assert_eq!((m.bank[0], m.bank[1]), (0x125, 7), "mapper {id}, ${a0:04X}");
            assert_eq!(ppu.chr[0], 0x25 * 0x400, "128 páginas de CHR");

            m.write(&mut ppu, 0x8000, 3, 0);
            assert_eq!((m.prg[0], m.prg[2]), (3 * 0x2000, 30 * 0x2000));
            m.write(&mut ppu, 0x9000 | (a1 & 0xF), 2, 0);
            assert_eq!(
                (m.prg[0], m.prg[2]),
                (30 * 0x2000, 3 * 0x2000),
                "mapper {id}"
            );
        }
    }

    /// SUROM: com 512 KB de PRG, o bit 4 do banco de CHR escrito por último escolhe a metade,
    /// inclusive a do banco "fixo" de $C000.
    #[test]
    fn mmc1_512k() {
        let mut ppu = Ppu::new(&[]);
        let mut m = Mapper::new(1, 0x80000, 0x2000, false, false, &mut ppu);
        assert_eq!((m.prg[0], m.prg[2]), (0, 0xF * 0x4000));
        let mut cycles = 0;
        let mut serial = |m: &mut Mapper, addr, v: u8| {
            for bit in 0..5 {
                cycles += 10;
                m.write(&mut ppu, addr, v >> bit & 1, cycles);
            }
        };
        serial(&mut m, 0xE000, 3);
        serial(&mut m, 0xA000, 0x10);
        assert_eq!((m.prg[0], m.prg[2]), (0x13 * 0x4000, 0x1F * 0x4000));
        // em $C000 só conta com a CHR em dois bancos de 4 KB
        serial(&mut m, 0xC000, 0);
        assert_eq!(m.prg[0], 0x13 * 0x4000);
        serial(&mut m, 0x8000, 0x1C);
        assert_eq!((m.prg[0], m.prg[2]), (3 * 0x4000, 0xF * 0x4000));
    }

    /// TxSROM: o bit 7 dos bancos de CHR escolhe as tabelas de nomes, e $A000 não espelha.
    #[test]
    fn txsrom_nametables() {
        let mut ppu = Ppu::new(&CHR);
        let mut m = mapper(118, &mut ppu);
        for (select, bank, nt) in [
            (0u8, 0x80u8, [NT_B, NT_B, NT_B, NT_B]), // R0, de 2 KB: tabelas 0 e 1
            (1, 0x00, [NT_B, NT_B, NT_A, NT_A]),     // R1: tabelas 2 e 3
            (0x82, 0x00, [NT_A, NT_B, NT_A, NT_A]),  // CHR trocada: R2 a R5, uma cada
            (0x85, 0x80, [NT_A, NT_B, NT_A, NT_B]),
            (0x80, 0x00, [NT_A, NT_B, NT_A, NT_B]), // e aí R0 não mexe nelas
        ] {
            m.write(&mut ppu, 0x8000, select, 0);
            m.write(&mut ppu, 0x8001, bank, 0);
            assert_eq!(ppu.nt, nt, "registrador {select:02X}");
        }
        m.write(&mut ppu, 0xA000, 1, 0);
        assert_eq!(ppu.nt, [NT_A, NT_B, NT_A, NT_B]);
    }

    /// MMC2 e MMC4: buscar o tile $FD ou $FE troca o banco da metade dele, e só dela.
    #[test]
    fn mmc2_latches() {
        for id in [9u8, 10] {
            let mut ppu = Ppu::new(&CHR);
            let mut m = mapper(id, &mut ppu);
            for (reg, bank) in [(0xB000, 1), (0xC000, 2), (0xD000, 3), (0xE000, 4)] {
                m.write(&mut ppu, reg, bank, 0);
            }
            // ligado, o banco à vista é o do tile $FE
            assert_eq!((ppu.chr[0], ppu.chr[7]), (0x2000, 0x4C00));
            let fetch = |ppu: &mut Ppu, addr: u16| {
                // uma leitura de $2007 põe o endereço no barramento como uma busca
                ppu.v = addr;
                ppu.read_reg(0x2007);
            };
            fetch(&mut ppu, 0x1FDB);
            assert_eq!((ppu.chr[0], ppu.chr[7]), (0x2000, 0x3C00), "mapper {id}");
            fetch(&mut ppu, 0x0FD8);
            assert_eq!((ppu.chr[0], ppu.chr[7]), (0x1000, 0x3C00), "mapper {id}");
            // no MMC2, a metade de baixo só olha a linha 0 do tile
            fetch(&mut ppu, 0x0FEC);
            let low = if id == 9 { 0x1000 } else { 0x2000 };
            assert_eq!((ppu.chr[0], ppu.chr[7]), (low, 0x3C00), "mapper {id}");
        }
    }

    /// MMC5 como o Castlevania III o usa: PRG de 16 + 8 + 8 KB, CHR à parte para os sprites de 16
    /// linhas, as quatro origens das tabelas de nomes e $5204.
    #[test]
    fn mmc5_banks_and_tables() {
        let mut ppu = Ppu::new(&CHR);
        let mut m = mapper(5, &mut ppu);
        assert_eq!(m.prg[3], 0x3E000, "ligado, o último banco está em $E000");
        for (addr, v) in [(0x5100, 2), (0x5115, 0x84), (0x5116, 0x87), (0x5101, 3)] {
            m.write(&mut ppu, addr, v, 0);
        }
        assert_eq!((m.prg[0], m.prg[2], m.prg[3]), (0x8000, 0xE000, 0x3E000));

        m.write(&mut ppu, 0x5121, 5, 0);
        m.write(&mut ppu, 0x5129, 9, 0);
        assert_eq!(ppu.chr[1], 5 * 0x400, "sprites de 8 linhas: um conjunto só");
        ppu.ctrl = 0x20;
        m.mmc5_chr(&mut ppu);
        assert_eq!((ppu.chr[1], ppu.chr[5]), (9 * 0x400, 9 * 0x400));

        m.write(&mut ppu, 0x5105, 0b11_10_01_00, 0);
        assert_eq!(ppu.nt, [NT_A, NT_B, NT_EXRAM, NT_FILL]);
        m.write(&mut ppu, 0x5106, 0x77, 0);
        m.write(&mut ppu, 0x5107, 2, 0);
        ppu.v = 0x2C05;
        ppu.write_reg(0x2007, 0x11); // a tabela de preenchimento não aceita escrita
        let fill = usize::from(NT_FILL);
        assert_eq!((ppu.vram[fill + 5], ppu.vram[fill + 0x3C0]), (0x77, 0xAA));
        // a ExRAM, com a PPU fora do desenho, só recebe 0
        m.write(&mut ppu, 0x5C01, 0x33, 0);
        ppu.line_count = 1;
        m.write(&mut ppu, 0x5C02, 0x44, 0);
        let exram = usize::from(NT_EXRAM);
        assert_eq!((ppu.vram[exram + 1], ppu.vram[exram + 2]), (0, 0x44));

        m.write(&mut ppu, 0x5204, 0x80, 0);
        m.mmc5_lines(true, false);
        assert!(m.irq_flag);
        assert_eq!(m.read(&ppu, 0x5204, 0), Some(0xC0));
        assert_eq!((m.irq_flag, m.read(&ppu, 0x5204, 0)), (false, Some(0x40)));
        m.write(&mut ppu, 0x5205, 200, 0);
        m.write(&mut ppu, 0x5206, 100, 0);
        assert_eq!(
            (m.read(&ppu, 0x5205, 0), m.read(&ppu, 0x5206, 0)),
            (Some(0x20), Some(0x4E))
        );
    }

    /// Namco 163, RAMBO-1 e GTROM: cada registrador no seu lugar.
    #[test]
    fn namco_rambo_and_gtrom_decode() {
        let mut ppu = Ppu::new(&CHR);
        let mut m = mapper(19, &mut ppu);
        for (addr, v) in [(0x8800, 9), (0xD800, 0xE1), (0xE800, 0xC3), (0xF800, 0xFF)] {
            m.write(&mut ppu, addr, v, 0);
        }
        assert_eq!((ppu.chr[1], ppu.nt[3], m.prg[1]), (9 * 0x400, NT_B, 0x6000));
        // a RAM do chip, com o endereço dando a volta de $7F para 0
        m.write(&mut ppu, 0x4800, 0x12, 0);
        m.write(&mut ppu, 0x4800, 0x34, 0);
        m.write(&mut ppu, 0xF800, 0x7F, 0);
        assert_eq!(m.read(&ppu, 0x4800, 0), Some(0x12));
        assert_eq!(m.read(&ppu, 0x4800, 0), Some(0x12), "sem o bit 7, não anda");
        m.write(&mut ppu, 0x5000, 0xF0, 0);
        m.write(&mut ppu, 0x5800, 0xFF, 0);
        assert_eq!(m.next_irq_in(), Some(15));
        m.cpu_cycles(20);
        assert_eq!((m.irq_flag, m.read(&ppu, 0x5000, 0)), (true, Some(0xFF)));

        let mut m = mapper(64, &mut ppu);
        for (r, v) in [
            (0u8, 4u8),
            (1, 6),
            (2, 20),
            (6, 1),
            (7, 2),
            (15, 3),
            (8, 31),
        ] {
            m.write(&mut ppu, 0x8000, r, 0);
            m.write(&mut ppu, 0x8001, v, 0);
        }
        assert_eq!((m.prg[0], m.prg[1], m.prg[2]), (0x2000, 0x4000, 0x6000));
        assert_eq!((ppu.chr[1], ppu.chr[4]), (5 * 0x400, 20 * 0x400));
        // PRG rodada, metades da CHR trocadas e bancos de 1 KB
        m.write(&mut ppu, 0x8000, 0xE0 | 9, 0);
        m.write(&mut ppu, 0x8001, 33, 0);
        assert_eq!((m.prg[0], m.prg[1], m.prg[2]), (0x6000, 0x2000, 0x4000));
        assert_eq!(
            (ppu.chr[5], ppu.chr[7], ppu.chr[0]),
            (31 * 0x400, 33 * 0x400, 20 * 0x400)
        );

        let mut ppu = Ppu::new(&[]);
        let mut m = mapper(111, &mut ppu);
        assert_eq!(ppu.nt, [0x4000, 0x4400, 0x4800, 0x4C00]);
        m.write(&mut ppu, 0x5000, 0x33, 0);
        assert_eq!(
            (m.prg[0], ppu.chr[0], ppu.nt[1]),
            (3 * 0x8000, 0x2000, 0x6400)
        );
        m.write(&mut ppu, 0x6000, 0, 0);
        m.write(&mut ppu, 0x8000, 0, 0);
        assert_eq!(
            m.prg[0],
            3 * 0x8000,
            "só $5000 e $7000 chegam ao registrador"
        );
    }

    /// Mapper 34 com CHR-ROM: os registradores da NINA-001 e também a PRG em $8000.
    #[test]
    fn mapper_34_takes_both_boards() {
        let mut ppu = Ppu::new(&CHR);
        let mut m = mapper(34, &mut ppu);
        assert!(m.sees_ram_writes && !m.bus_conflicts);
        m.write(&mut ppu, 0x7FFE, 3, 0);
        m.write(&mut ppu, 0x7FFF, 5, 0);
        m.write(&mut ppu, 0x8000, 2, 0);
        assert_eq!(
            (ppu.chr[0], ppu.chr[4], m.prg[0]),
            (3 * 0x1000, 5 * 0x1000, 2 * 0x8000)
        );
        // sem CHR-ROM é a BNROM, com conflito de barramento
        let mut ppu = Ppu::new(&[]);
        assert!(mapper(34, &mut ppu).bus_conflicts);
    }

    /// `cpu_cycles(n)` tem que dar o mesmo que `n` vezes `cpu_cycle`, e `next_irq_in` tem que
    /// acertar o ciclo em que a IRQ liga, para VRC6 e FME-7 em estados variados.
    #[test]
    fn irq_batch_matches_per_cycle() {
        let mut x = 12345u32;
        let mut rnd = || {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            x >> 16
        };
        let mut ppu = Ppu::new(&[]);
        for id in [16u8, 19, 23, 24, 69] {
            for _ in 0..2000 {
                let mut a = Mapper::new(id, 0x20000, 0x2000, false, false, &mut ppu);
                a.irq_latch = rnd() as u8;
                a.irq_counter = rnd() as u8;
                a.irq_enabled = rnd() % 4 != 0;
                a.irq_count_enabled = rnd() % 4 != 0;
                a.vrc_cycle_mode = rnd() % 3 == 0;
                a.vrc_prescaler = (rnd() % 342) as i16;
                a.irq_counter16 = (rnd() % 3000) as u16;
                if id == 19 {
                    a.irq_counter16 |= 0xF000; // perto do fim da contagem, com ela ligada
                }
                let mut b = a.clone();
                let n = rnd() % 5000;
                let predicted = a.next_irq_in();
                let mut first = None;
                for i in 1..=n {
                    b.cpu_cycle();
                    if b.irq_flag && first.is_none() {
                        first = Some(i);
                    }
                }
                a.cpu_cycles(n);
                assert_eq!(
                    (a.irq_flag, a.irq_counter, a.vrc_prescaler, a.irq_counter16),
                    (b.irq_flag, b.irq_counter, b.vrc_prescaler, b.irq_counter16),
                    "mapper {id}, {n} ciclos"
                );
                if let Some(f) = first {
                    assert_eq!(predicted, Some(f), "mapper {id}: previsão da IRQ");
                }
            }
        }
    }
}
