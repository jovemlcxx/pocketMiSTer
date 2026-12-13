//! Mappers 0 (NROM), 1 (MMC1), 2 (UxROM), 3 (CNROM), 4 (MMC3), 7 (AxROM), 11 (Color Dreams),
//! 16 (Bandai FCG), 23/25 (VRC2 e VRC4), 24/26 (VRC6), 33 (Taito TC0190), 34 (BNROM e
//! NINA-001), 69 (Sunsoft FME-7), 91 e 118 (TxSROM). Referências: NESdev Wiki e os mappers do
//! Mesen.
//! Porte de `firmware/src/nes/mapper.c`. Diferenças de forma, sem mudar o comportamento:
//! - as páginas do CPU de $6000-$FFFF ficam aqui como deslocamentos ([`Mapper::prg`],
//!   [`Mapper::wram`]) em vez de ponteiros na tabela do sistema;
//! - a linha de IRQ do CPU é sempre igual a [`Mapper::irq_flag`] no C (toda mudança de uma
//!   acompanha a outra), então o sistema copia a flag depois de cada chamada.

use crate::Ppu;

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
    /// deslocamento na PRG-ROM de cada página de 2 KB de $8000-$FFFF
    pub prg: [u32; 16],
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
            0 | 1 | 2 | 3 | 4 | 7 | 11 | 16 | 23 | 24 | 25 | 26 | 33 | 34 | 69 | 91 | 118 | 159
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
            prg: [0; 16],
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
            has_cpu_cycle: matches!(id, 16 | 23..=26 | 69),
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
        // 159 é a placa do 16 com outra EEPROM, e a EEPROM não é emulada ([`Mapper::read`])
        let id = if id == 159 { 16 } else { id };
        let mut m = Self::raw(id, prg_size, chr_ram_size, vertical_mirroring, four_screen);
        ppu.chr_writable = ppu.chr_rom.is_empty();
        ppu.a12_hook = false;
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
                ppu.a12_hook = true;
            }
            7 => {
                m.prg_32k(0);
                m.mirroring(ppu, Mirror::SingleA);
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
            23 | 25 => m.vrc4_update(ppu),
            34 => {
                m.prg_32k(0);
                // sem CHR-ROM é a BNROM; com ela, a NINA-001, de registradores em $7FFD-$7FFF
                m.bus_conflicts = ppu.chr_rom.is_empty();
                m.sees_ram_writes = !m.bus_conflicts;
            }
            69 => m.prg_8k(3, -1),
            91 => {
                m.wram = [Wram::Open; 4];
                ppu.a12_hook = true;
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
        let base = (bank % count) as u32 * 0x2000;
        for i in 0..4 {
            self.prg[slot * 4 + i] = base + i as u32 * 0x800;
        }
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

    fn mirroring(&self, ppu: &mut Ppu, mode: Mirror) {
        ppu.nt = match mode {
            Mirror::Vertical => [0, 0x400, 0, 0x400],
            Mirror::Horizontal => [0, 0, 0x400, 0x400],
            Mirror::SingleA => [0; 4],
            Mirror::SingleB => [0x400; 4],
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
        if self.control & 0x10 != 0 {
            self.chr_4k(ppu, 0, i32::from(self.reg[0]));
            self.chr_4k(ppu, 4, i32::from(self.reg[1]));
        } else {
            self.chr_8k(ppu, i32::from(self.reg[0] >> 1));
        }
    }

    fn mmc1_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8, cycles: u32) {
        let consecutive = cycles.wrapping_sub(self.last_write_cycle) < 2; // escritas duplas de RMW: só a primeira vale
        self.last_write_cycle = cycles;
        if v & 0x80 != 0 {
            self.shift = 0;
            self.shift_n = 0;
            self.control |= 0x0C;
            self.mmc1_update(ppu);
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
        match (addr >> 13) & 3 {
            0 => self.control = self.shift,
            r => {
                self.reg[usize::from(r) - 1] = self.shift;
                if r < 3 {
                    self.select = (r - 1) as u8;
                }
            }
        }
        self.shift = 0;
        self.shift_n = 0;
        self.mmc1_update(ppu);
    }

    // ---- MMC3 ----
    fn mmc3_update(&mut self, ppu: &mut Ppu) {
        if self.select & 0x40 != 0 {
            self.prg_8k(0, -2);
            self.prg_8k(2, i32::from(self.reg[6]));
        } else {
            self.prg_8k(0, i32::from(self.reg[6]));
            self.prg_8k(2, -2);
        }
        self.prg_8k(1, i32::from(self.reg[7]));
        self.prg_8k(3, -1);
        let inv = if self.select & 0x80 != 0 { 4 } else { 0 }; // inversão de A12: troca as metades da CHR
        self.chr_2k(ppu, inv, i32::from(self.reg[0] >> 1));
        self.chr_2k(ppu, 2 ^ inv, i32::from(self.reg[1] >> 1));
        for i in 0..4 {
            self.chr_1k(ppu, (4 + i) ^ inv, i32::from(self.reg[2 + i]));
        }
    }

    fn mmc3_write(&mut self, ppu: &mut Ppu, addr: u16, v: u8) {
        match addr & 0xE001 {
            0x8000 => {
                self.select = v;
                self.mmc3_update(ppu);
            }
            0x8001 => {
                let r = usize::from(self.select & 7);
                if self.id == 118 {
                    // TxSROM: o bit 7 do banco de CHR escolhe a tabela de nomes. Os bancos de
                    // 2 KB valem por duas tabelas; com as metades da CHR trocadas, são os de 1 KB
                    let table = u16::from(v >> 7) * 0x400;
                    match (self.select & 0x80 != 0, r) {
                        (false, 0) => ppu.nt[..2].fill(table),
                        (false, 1) => ppu.nt[2..].fill(table),
                        (true, 2..=5) => ppu.nt[r - 2] = table,
                        _ => {}
                    }
                }
                self.reg[r] = v;
                self.mmc3_update(ppu);
            }
            0xA000 => {
                if !self.four_screen && self.id != 118 {
                    self.mirroring(
                        ppu,
                        if v & 1 != 0 {
                            Mirror::Horizontal
                        } else {
                            Mirror::Vertical
                        },
                    );
                }
            }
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
    fn vrc4_update(&mut self, ppu: &mut Ppu) {
        for (i, &b) in self.bank.iter().enumerate() {
            self.chr_1k(ppu, i, i32::from(b));
        }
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
            0x8 => self.reg[0] = v & 0x1F,
            0x9 if r < 2 => {
                const MIR: [Mirror; 4] = [
                    Mirror::Vertical,
                    Mirror::Horizontal,
                    Mirror::SingleA,
                    Mirror::SingleB,
                ];
                self.mirroring(ppu, MIR[usize::from(v & 3)]);
            }
            0x9 => self.control = (v >> 1) & 1,
            0xA => self.reg[1] = v & 0x1F,
            0xF if r < 2 => {
                // o latch chega em duas metades de 4 bits
                let shift = r * 4;
                self.irq_latch = (self.irq_latch & !(0x0F << shift)) | (v & 0x0F) << shift;
            }
            0xF => self.vrc_irq_write(r - 1, v),
            page => {
                // $B000-$E003: duas páginas de CHR por faixa, cada uma com dois registradores
                let b = &mut self.bank[usize::from(page - 0xB) * 2 + usize::from(a1)];
                *b = if a0 == 0 {
                    (*b & 0x1F0) | u16::from(v & 0x0F)
                } else {
                    (*b & 0x00F) | u16::from(v & 0x1F) << 4
                };
            }
        }
        self.vrc4_update(ppu);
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

    /// Escrita do CPU em $4020-$FFFF fora da RAM (e nela, com `sees_ram_writes`). `cycles` é o
    /// contador de ciclos do CPU (o MMC1 ignora a 2ª escrita de um read-modify-write).
    pub fn write(&mut self, ppu: &mut Ppu, addr: u16, v: u8, cycles: u32) {
        match self.id {
            1 if addr >= 0x8000 => self.mmc1_write(ppu, addr, v, cycles),
            2 if addr >= 0x8000 => self.prg_16k(0, i32::from(v & 0x0F)),
            3 if addr >= 0x8000 => self.chr_8k(ppu, i32::from(v & 3)),
            4 | 118 if addr >= 0x8000 => self.mmc3_write(ppu, addr, v),
            7 if addr >= 0x8000 => {
                self.prg_32k(i32::from(v & 0x0F));
                let screen = if v & 0x10 != 0 {
                    Mirror::SingleB
                } else {
                    Mirror::SingleA
                };
                self.mirroring(ppu, screen);
            }
            11 if addr >= 0x8000 => {
                self.prg_32k(i32::from(v & 0x0F));
                self.chr_8k(ppu, i32::from(v >> 4));
            }
            16 if addr >= 0x6000 => self.bandai_write(ppu, addr, v),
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
            69 => self.fme7_write(ppu, addr, v),
            91 if (0x6000..0x8000).contains(&addr) => self.m91_write(ppu, addr, v),
            _ => {}
        }
    }

    /// Leitura do CPU em $4020-$7FFF fora da RAM: `None` deixa o barramento aberto responder.
    pub fn read(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        match self.id {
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
    use super::Mapper;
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
        assert_eq!((m.prg[0], ppu.nt), (3 * 0x8000, [0x400; 4]));

        let mut m = mapper(11, &mut ppu);
        m.write(&mut ppu, 0xFFFF, 0x52, 0);
        assert_eq!((m.prg[0], ppu.chr[0]), (2 * 0x8000, 5 * 0x2000));

        let mut m = mapper(33, &mut ppu);
        m.write(&mut ppu, 0x8000, 0x45, 0); // PRG 5 e espelhamento horizontal
        m.write(&mut ppu, 0x8002, 3, 0); // 2 KB de CHR em $0000
        m.write(&mut ppu, 0xA003, 9, 0); // 1 KB de CHR em $1C00
        assert_eq!(
            (m.prg[0], ppu.nt, ppu.chr[1], ppu.chr[7]),
            (5 * 0x2000, [0, 0, 0x400, 0x400], 7 * 0x400, 9 * 0x400)
        );

        let mut m = mapper(91, &mut ppu);
        m.write(&mut ppu, 0x6002, 4, 0);
        m.write(&mut ppu, 0x7001, 9, 0);
        m.write(&mut ppu, 0x7003, 0, 0);
        assert_eq!(
            (ppu.chr[5], m.prg[4], m.irq_enabled, m.irq_latch),
            (9 * 0x400, 9 * 0x2000, true, 7)
        );

        let mut m = mapper(16, &mut ppu);
        m.write(&mut ppu, 0x800B, 0x10, 0);
        m.write(&mut ppu, 0x600A, 1, 0); // os registradores também respondem em $6000
        m.write(&mut ppu, 0x8008, 3, 0);
        assert_eq!((m.next_irq_in(), m.prg[0]), (Some(0x11), 3 * 0x4000));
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
            assert_eq!((m.prg[0], m.prg[8]), (3 * 0x2000, 30 * 0x2000));
            m.write(&mut ppu, 0x9000 | (a1 & 0xF), 2, 0);
            assert_eq!(
                (m.prg[0], m.prg[8]),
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
        assert_eq!((m.prg[0], m.prg[8]), (0, 0xF * 0x4000));
        let mut cycles = 0;
        let mut serial = |m: &mut Mapper, addr, v: u8| {
            for bit in 0..5 {
                cycles += 10;
                m.write(&mut ppu, addr, v >> bit & 1, cycles);
            }
        };
        serial(&mut m, 0xE000, 3);
        serial(&mut m, 0xA000, 0x10);
        assert_eq!((m.prg[0], m.prg[8]), (0x13 * 0x4000, 0x1F * 0x4000));
        // em $C000 só conta com a CHR em dois bancos de 4 KB
        serial(&mut m, 0xC000, 0);
        assert_eq!(m.prg[0], 0x13 * 0x4000);
        serial(&mut m, 0x8000, 0x1C);
        assert_eq!((m.prg[0], m.prg[8]), (3 * 0x4000, 0xF * 0x4000));
    }

    /// TxSROM: o bit 7 dos bancos de CHR escolhe as tabelas de nomes, e $A000 não espelha.
    #[test]
    fn txsrom_nametables() {
        let mut ppu = Ppu::new(&CHR);
        let mut m = mapper(118, &mut ppu);
        for (select, bank, nt) in [
            (0u8, 0x80u8, [0x400, 0x400, 0x400, 0x400]), // R0, de 2 KB: tabelas 0 e 1
            (1, 0x00, [0x400, 0x400, 0, 0]),             // R1: tabelas 2 e 3
            (0x82, 0x00, [0, 0x400, 0, 0]),              // CHR trocada: R2 a R5, uma cada
            (0x85, 0x80, [0, 0x400, 0, 0x400]),
            (0x80, 0x00, [0, 0x400, 0, 0x400]), // e aí R0 não mexe nelas
        ] {
            m.write(&mut ppu, 0x8000, select, 0);
            m.write(&mut ppu, 0x8001, bank, 0);
            assert_eq!(ppu.nt, nt, "registrador {select:02X}");
        }
        m.write(&mut ppu, 0xA000, 1, 0);
        assert_eq!(ppu.nt, [0, 0x400, 0, 0x400]);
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
        for id in [16u8, 23, 24, 69] {
            for _ in 0..2000 {
                let mut a = Mapper::new(id, 0x20000, 0x2000, false, false, &mut ppu);
                a.irq_latch = rnd() as u8;
                a.irq_counter = rnd() as u8;
                a.irq_enabled = rnd() % 4 != 0;
                a.irq_count_enabled = rnd() % 4 != 0;
                a.vrc_cycle_mode = rnd() % 3 == 0;
                a.vrc_prescaler = (rnd() % 342) as i16;
                a.irq_counter16 = (rnd() % 3000) as u16;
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
