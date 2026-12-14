//! Sistema NES: barramento do CPU, RAM, PPU, controles, DMA de sprites e cartucho.
//! Porte de `firmware/src/nes/nes.c`.
//!
//! Relógio-mestre (modelo do Mesen): cada ciclo de CPU tem 12 ticks. A leitura acontece depois
//! de 5 ticks e a escrita depois de 7; a PPU anda até ali antes do acesso e até o fim do ciclo
//! depois dele. No fim do ciclo o CPU amostra a linha NMI.
//!
//! `REFERENCIA = true` é o `PPU_REFERENCE` do C: a PPU anda ponto a ponto até o fim de cada
//! ciclo, sem previsão de eventos. O normal é a sincronização preguiçosa: a PPU só é posta em
//! dia quando o CPU mexe nela, num evento previsto (vblank, A12 do MMC3) ou numa escrita no
//! mapper.

use crate::apu::{Apu, Dma};
use crate::mapper::{Mapper, Wram};
use crate::{Bus, Cpu, Ppu};

const PPU_DIV: u32 = 4;
const PPU_OFFSET: u32 = 1;
/// o relógio-mestre ao ligar (ver [`Nes::restart`])
const POWER_ON_TICKS: u32 = 24;

/// banco vazio para `prg_page` num console ainda sem cartucho ([`Nes::blank`])
static NO_PRG: [u8; 0x2000] = [0; 0x2000];

/// bits do controle, na ordem em que o NES lê
pub mod pad {
    pub const A: u8 = 1;
    pub const B: u8 = 2;
    pub const SELECT: u8 = 4;
    pub const START: u8 = 8;
    pub const UP: u8 = 16;
    pub const DOWN: u8 = 32;
    pub const LEFT: u8 = 64;
    pub const RIGHT: u8 = 128;
}

/// Por que uma imagem iNES não carregou (os códigos do C entre parênteses).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// não é iNES (-1)
    NotInes,
    /// arquivo menor que o cabeçalho diz, ou sem PRG (-2)
    Truncated,
    /// mapper não suportado (-3)
    Mapper(u16),
}

/// O número do mapper no cabeçalho, pela regra do Mesen: os bits 2 e 3 do byte 7 dizem o
/// formato. Em 0 é iNES e em 2 é NES 2.0, com mais 4 bits no byte 8. Qualquer outro valor é um
/// cabeçalho antigo, com o nome do programa que gerou o arquivo ("DiskDude!") escrito por cima
/// dos bytes 7 a 15: ali só o byte 6 vale.
fn mapper_id(header: &[u8]) -> u16 {
    let low = u16::from(header[6] >> 4);
    match header[7] & 0x0C {
        0x00 => low | u16::from(header[7] & 0xF0),
        0x08 => low | u16::from(header[7] & 0xF0) | u16::from(header[8] & 0x0F) << 8,
        _ => low,
    }
}

impl LoadError {
    pub fn code(self) -> i32 {
        match self {
            LoadError::NotInes => -1,
            LoadError::Truncated => -2,
            LoadError::Mapper(_) => -3,
        }
    }
}

/// Tudo o que o CPU enxerga. `repr(C)` com os campos de todo ciclo primeiro: deslocamentos
/// pequenos cabem no imediato das instruções de carga do M33.
#[repr(C)]
pub struct Board<'a, const REFERENCIA: bool = false> {
    /// Relógio-mestre NTSC: 12 ticks por ciclo de CPU, 4 por ponto da PPU. Só está em dia
    /// dentro de um ciclo completo e no fim do quadro: os ciclos que fazem só o acesso não o
    /// tocam, e [`Board::sync_master`] o refaz de `tick0` quando alguém vai usá-lo.
    pub master: u32,
    /// o relógio-mestre vale sempre `tick0 + 12 x ciclos do CPU`
    tick0: u32,
    /// tempo-mestre do próximo evento da PPU (vblank, A12)
    pub sync_at: u32,
    pub ppu_master: u32,
    /// ciclo a partir do qual a APU precisa rodar (ver `Apu::next_exec`)
    apu_next: u32,
    /// ciclo em que a IRQ prevista do contador do mapper (VRC6, FME-7) liga
    map_next: u32,
    /// até que ciclo os contadores do mapper andaram
    map_prev: u32,
    /// antes deste ciclo, um acesso aos registradores da PPU pode ir com ela atrasada (ver
    /// [`Board::late_plan`])
    late_due: u32,
    /// ciclo da última leitura de $2007 que a PPU atendeu (ver [`Board::vram_busy`])
    vram_read_at: u32,
    pub open_bus: u8,
    pub has_cpu_cycle: bool,
    map_event: bool,
    /// estado atual dos botões, preenchido pela plataforma
    pub pad: [u8; 2],
    pub pad_shift: [u8; 2],
    pub pad_strobe: bool,
    /// as 16 páginas de 2 KB de $8000-$FFFF, como a tabela de ponteiros do C: o tamanho fixo
    /// dispensa a checagem de limite na leitura
    prg_page: [&'a [u8; 0x2000]; 4],
    pub ram: [u8; 0x800],
    /// na placa: na PSRAM
    pub prg: &'a [u8],
    pub map: Mapper,
    /// DMA de sprites e de amostras do DMC (o CPU para na próxima leitura)
    pub dma: Dma,
    pub apu: Apu,
    pub ppu: Ppu<'a>,
    /// $6000-$7FFF
    pub prg_ram: [u8; 0x2000],
}

/// `repr(C)` com o CPU primeiro, como no C: registradores e flags a deslocamento pequeno.
#[repr(C)]
pub struct Nes<'a, const REFERENCIA: bool = false> {
    pub cpu: Cpu,
    pub bus: Board<'a, REFERENCIA>,
    /// o cartucho tem bateria: `bus.prg_ram` ($6000-$7FFF) é o save, a plataforma carrega e grava
    pub battery: bool,
}

/// O próximo ciclo não tem nada a conferir além do acesso ([`Cpu::due`]).
#[inline(always)]
fn before_due(cpu: &Cpu) -> bool {
    (cpu.cycles.wrapping_add(1).wrapping_sub(cpu.due) as i32) < 0
}

impl<'a, const R: bool> Board<'a, R> {
    /// Refaz a tabela de páginas depois que o mapper trocou bancos.
    fn map_prg(&mut self) {
        let prg = self.prg;
        for (page, &o) in self.prg_page.iter_mut().zip(&self.map.prg) {
            let o = o as usize;
            // INFALLIBLE: o mapper só gera deslocamentos de bancos que existem (banco % total)
            *page = prg[o..o + 0x2000]
                .try_into()
                .expect("banco de PRG fora da ROM");
        }
    }

    /// O byte da PRG-ROM que o CPU vê em `addr` ($8000-$FFFF).
    #[inline(always)]
    fn prg_at(&self, addr: u16) -> u8 {
        self.prg_page[usize::from(addr >> 13) & 3][usize::from(addr & 0x1FFF)]
    }

    /// O valor que o cartucho recebe numa escrita: em algumas placas a ROM também responde.
    #[inline(always)]
    fn bus_value(&self, addr: u16, v: u8) -> u8 {
        if self.map.bus_conflicts && addr >= 0x8000 {
            v & self.prg_at(addr)
        } else {
            v
        }
    }

    /// Uma escrita que só troca banco de PRG ([`Mapper::prg_only`]), sem pôr nada em dia.
    /// Devolve `false`, sem fazer nada, se a escrita não é dessas.
    fn prg_write(&mut self, cpu: &Cpu, addr: u16, v: u8) -> bool {
        let v = self.bus_value(addr, v);
        if R || !self.map.prg_only(&self.ppu, addr, v) {
            return false;
        }
        self.map.write(&mut self.ppu, addr, v, cpu.cycles);
        self.map_prg();
        true
    }

    /// O cartucho conta o que a PPU viu: as subidas de A12 (MMC3) ou a linha pedida (MMC5). A
    /// linha de IRQ acompanha a flag do mapper.
    #[inline(always)]
    fn drain_ppu(&mut self) {
        for _ in 0..self.ppu.take_a12_rises() {
            self.map.a12_rise();
        }
        if self.ppu.line_hook && (self.ppu.line_hit || self.ppu.nmi_out) {
            self.map.mmc5_lines(self.ppu.line_hit, self.ppu.nmi_out);
            self.ppu.line_hit = false;
        }
    }

    #[inline(always)]
    fn ppu_run_to(&mut self, t: u32) {
        while self.ppu_master + PPU_DIV <= t {
            self.ppu.step();
            self.ppu_master += PPU_DIV;
        }
        self.drain_ppu();
    }

    fn ppu_catch_up(&mut self) {
        let t = self.master.wrapping_sub(PPU_OFFSET);
        if R {
            self.ppu_run_to(t);
        } else {
            if self.ppu_master + PPU_DIV <= t {
                let n = (t - self.ppu_master) >> 2;
                self.ppu.run(n);
                self.ppu_master += n * PPU_DIV;
            }
            // também as subidas de $2006/$2007, que vêm antes desta sincronização
            self.drain_ppu();
        }
    }

    fn ppu_sync(&mut self) {
        self.ppu_catch_up();
        self.ppu_plan();
    }

    /// Com a PPU em dia, até onde ela pode andar sozinha: o próximo vblank ou a próxima IRQ do
    /// cartucho.
    fn ppu_plan(&mut self) {
        if !R {
            self.ppu.irq_need = self.map.irq_need();
            // com outro núcleo desenhando, a PPU anda de 16 em 16 linhas: o desenho sai ao longo
            // do quadro, e não todo no fim, com este núcleo esperando
            let lines = if self.ppu.queue.shared { 16 } else { 262 };
            // o k-ésimo ponto futuro roda quando master - 1 >= ppu_master + 4k
            let k = self.ppu.dots_to_event(lines * 341);
            self.sync_at = self.ppu_master.wrapping_add(PPU_DIV * k + PPU_OFFSET);
        }
    }

    /// Põe o relógio-mestre em dia para `cycles` ciclos de CPU já feitos.
    #[inline(always)]
    fn sync_master(&mut self, cycles: u32) {
        self.master = self.tick0.wrapping_add(cycles.wrapping_mul(12));
    }

    #[inline(never)]
    fn cycle_slow(&mut self, c: u32) {
        if self.master >= self.sync_at {
            self.ppu_sync();
        }
        if self.map_due(c) {
            self.map_catch_up(c);
        }
    }

    #[inline(always)]
    fn map_due(&self, c: u32) -> bool {
        self.map_event && (c.wrapping_sub(self.map_next) as i32) >= 0
    }

    /// Anda os contadores de IRQ do mapper até o fim do ciclo `c` e prevê a próxima IRQ.
    fn map_catch_up(&mut self, c: u32) {
        if !self.has_cpu_cycle {
            return;
        }
        self.map.cpu_cycles(c.wrapping_sub(self.map_prev));
        self.map_prev = c;
        match self.map.next_irq_in() {
            Some(n) => {
                self.map_event = true;
                self.map_next = c.wrapping_add(n);
            }
            None => self.map_event = false,
        }
    }

    /// A linha de IRQ do CPU junta a do mapper (ver `mapper.rs`) e as da APU. Elas só mudam
    /// nos caminhos lentos (sincronização da PPU, mapper, APU, DMA), que chamam isto antes do
    /// fim do ciclo.
    #[inline(always)]
    fn irq_to(&self, cpu: &mut Cpu) {
        cpu.irq_line = self.map.irq_flag || self.apu.irq();
    }

    /// Começo de um ciclo de CPU: a APU roda aqui quando precisa (o `Exec` do Mesen vem no
    /// começo do ciclo, antes do acesso).
    #[inline(always)]
    fn start_cycle(&mut self, cpu: &mut Cpu) {
        let c = cpu.cycles.wrapping_add(1);
        if (c.wrapping_sub(self.apu_next) as i32) >= 0 {
            self.apu_exec(cpu, c);
        }
    }

    #[inline(never)]
    fn apu_exec(&mut self, cpu: &mut Cpu, c: u32) {
        self.apu.exec(c, &mut self.dma);
        self.apu_after(cpu, c);
    }

    /// Depois de mexer na APU: quando ela precisa rodar de novo e a linha de IRQ.
    #[inline(always)]
    fn apu_after(&mut self, cpu: &mut Cpu, c: u32) {
        self.apu_next = self.apu.next_exec(c);
        self.irq_to(cpu);
    }

    #[inline(always)]
    fn cycle_end(&mut self, cpu: &mut Cpu) {
        cpu.cycles = cpu.cycles.wrapping_add(1);
        self.master = self.master.wrapping_add(12);
        if R {
            // referência: o contador do mapper anda ciclo a ciclo
            self.ppu_run_to(self.master.wrapping_sub(PPU_OFFSET));
            self.map_catch_up(cpu.cycles);
            self.irq_to(cpu);
        } else if self.master >= self.sync_at || self.map_due(cpu.cycles) {
            self.cycle_slow(cpu.cycles);
            self.irq_to(cpu);
        }
        cpu.end_cycle(self.ppu.nmi_out);
    }

    /// A PPU posta em dia até `ticks` depois do começo do ciclo (5 = leitura, 7 = escrita).
    #[inline(always)]
    fn catch_up_at(&mut self, ticks: u32) {
        self.master = self.master.wrapping_add(ticks);
        self.ppu_catch_up();
        self.master = self.master.wrapping_sub(ticks);
    }

    /// Como `catch_up_at(5)`, para a leitura de $2002: a PPU pode deixar para depois os pontos
    /// que não mudam o que a leitura devolve (ver [`Ppu::run_for_status`]).
    fn catch_up_for_status(&mut self) {
        let t = self.master.wrapping_add(5).wrapping_sub(PPU_OFFSET);
        if self.ppu_master + PPU_DIV <= t {
            let ran = self.ppu.run_for_status((t - self.ppu_master) >> 2);
            self.ppu_master += ran * PPU_DIV;
        }
        self.drain_ppu();
    }

    fn io_read(&mut self, cpu: &mut Cpu, addr: u16) -> u8 {
        if addr < 0x4000 {
            if addr & 7 == 7 && self.vram_busy(cpu) {
                return self.ppu.io_db;
            }
            if !R && addr & 7 == 2 {
                self.catch_up_for_status();
            } else {
                self.catch_up_at(5);
            }
            let v = self.ppu.read_reg(addr);
            if addr & 7 == 7 {
                self.ppu_sync();
            }
            return v;
        }
        if addr == 0x4016 || addr == 0x4017 {
            let n = usize::from(addr & 1);
            let bit = if self.pad_strobe {
                self.pad[n] & 1
            } else {
                self.pad_shift[n] & 1
            };
            if !self.pad_strobe {
                self.pad_shift[n] = (self.pad_shift[n] >> 1) | 0x80;
            }
            return (self.open_bus & 0xE0) | bit;
        }
        if addr == 0x4015 {
            let c = cpu.cycles.wrapping_add(1);
            let v = self.apu.read_status(c, self.open_bus, &mut self.dma);
            self.apu_after(cpu, c);
            return v;
        }
        if addr >= 0x4020 {
            // registradores do cartucho: o contador dele anda no começo do ciclo, antes do
            // acesso (o `ProcessCpuClock` do Mesen)
            self.map_catch_up(cpu.cycles.wrapping_add(1));
            if self.ppu.line_hook {
                self.catch_up_at(5); // $5204 do MMC5 diz em que ponto da tela a PPU está
            }
            if let Some(v) = self.map.read(&self.ppu, addr, self.open_bus) {
                return v;
            }
        }
        self.open_bus // registradores só de escrita e área de expansão
    }

    fn io_write(&mut self, cpu: &mut Cpu, addr: u16, v: u8) {
        if addr < 0x4000 {
            self.catch_up_at(7);
            self.ppu.write_reg(addr, v);
            if addr & 7 == 0 && self.ppu.line_hook {
                self.map.mmc5_chr(&mut self.ppu); // o tamanho dos sprites muda os bancos
            }
            // Escrita na OAM durante o vblank (o DMA de sprites de todo quadro são 256): o
            // próximo evento continua sendo o fim do vblank, qualquer que seja a OAM, e
            // `sync_at` segue valendo. A previsão é refeita quando ele chegar.
            if R || addr & 7 != 4 || !self.ppu.in_vblank() {
                self.ppu_sync();
            }
        } else if addr == 0x4014 {
            // DMA de sprites: o CPU para na próxima leitura
            self.dma.sprite = true;
            self.dma.sprite_page = v;
            self.dma.need_halt = true;
        } else if matches!(addr, 0x4000..=0x4013 | 0x4015 | 0x4017) {
            let c = cpu.cycles.wrapping_add(1);
            self.apu.write(c, addr, v, &mut self.dma);
            self.apu_after(cpu, c);
        } else if addr == 0x4016 {
            // com o sinal alto o controle recarrega; ficam os botões do instante em que ele desce
            if self.pad_strobe {
                self.pad_shift = self.pad;
            }
            self.pad_strobe = v & 1 != 0;
        } else if addr >= 0x4020 && !self.prg_write(cpu, addr, v) {
            // troca de banco/espelhamento muda o que a PPU desenha a partir de agora
            self.master = self.master.wrapping_add(7);
            self.ppu_sync();
            self.master = self.master.wrapping_sub(7);
            // o contador do cartucho anda no começo do ciclo, antes da escrita (o
            // `ProcessCpuClock` do Mesen): um valor escrito agora só conta do próximo ciclo
            let c = cpu.cycles.wrapping_add(1);
            self.map_catch_up(c);
            let v = self.bus_value(addr, v);
            let need = self.map.irq_need();
            self.map.write(&mut self.ppu, addr, v, cpu.cycles);
            self.map_catch_up(c);
            self.map_prg();
            if self.map.irq_need() != need {
                self.ppu.event_valid = false;
            }
            if !self.ppu.event_valid {
                self.ppu_plan(); // o cartucho mudou de ideia sobre a IRQ
            }
            if addr >= 0x9000 {
                self.apu.expansion_write(c, addr, v, &mut self.dma);
            }
        }
    }

    /// A memória do cartucho em $6000-$7FFF (`None` = nenhuma ali).
    #[inline(always)]
    fn wram_read(&self, addr: u16) -> Option<u8> {
        let off = usize::from(addr & 0x7FF);
        match self.map.wram[usize::from(addr >> 11) & 3] {
            Wram::Ram(o) => Some(self.prg_ram[usize::from(o) + off]),
            Wram::Rom(o) => Some(self.prg[o as usize + off]),
            Wram::Open => None,
        }
    }

    /// Escrita na RAM do cartucho em $6000-$7FFF. Devolve `false` se não há RAM ali.
    #[inline(always)]
    fn wram_write(&mut self, addr: u16, v: u8) -> bool {
        let Wram::Ram(o) = self.map.wram[usize::from(addr >> 11) & 3] else {
            return false;
        };
        self.prg_ram[usize::from(o) + usize::from(addr & 0x7FF)] = v;
        true
    }

    /// Escrita em $6000-$FFFF que não mexe em nada além do cartucho: na RAM dele, ou uma troca
    /// de banco de PRG. Devolve `false`, sem fazer nada, se não é uma dessas.
    fn cart_write(&mut self, cpu: &Cpu, addr: u16, v: u8) -> bool {
        if addr >= 0x8000 {
            self.prg_write(cpu, addr, v)
        } else {
            !R && !self.map.sees_ram_writes && self.wram_write(addr, v)
        }
    }

    /// $2000-$7FFF: registradores e a área de $6000 (fora da linha: o caminho quente é RAM e PRG).
    #[inline(never)]
    fn read_slow(&mut self, cpu: &mut Cpu, addr: u16) -> u8 {
        let v = if addr >= 0x6000
            && let Some(v) = self.wram_read(addr)
        {
            v
        } else {
            self.io_read(cpu, addr)
        };
        self.irq_to(cpu);
        v
    }

    #[inline(always)]
    fn raw_read(&mut self, cpu: &mut Cpu, addr: u16) -> u8 {
        let v = if addr >= 0x8000 {
            self.prg_at(addr)
        } else if addr < 0x2000 {
            self.ram[usize::from(addr & 0x7FF)]
        } else {
            self.read_slow(cpu, addr)
        };
        self.open_bus = v;
        v
    }

    #[inline(never)]
    fn write_slow(&mut self, cpu: &mut Cpu, addr: u16, v: u8) {
        if (0x6000..0x8000).contains(&addr) && self.wram_write(addr, v) && !self.map.sees_ram_writes
        {
            return;
        }
        self.io_write(cpu, addr, v);
        self.irq_to(cpu);
    }

    /// Ciclo de DMA: os pedidos de parada e de leitura fantasma do DMC são consumidos aqui (o
    /// `processCycle` do Mesen).
    fn dma_cycle_start(&mut self, cpu: &mut Cpu) {
        let d = &mut self.dma;
        if d.abort_dmc {
            d.dmc_running = false;
            d.abort_dmc = false;
            d.need_dummy_read = false;
            d.need_halt = false;
        } else if d.need_halt {
            d.need_halt = false;
        } else if d.need_dummy_read {
            d.need_dummy_read = false;
        }
        self.start_cycle(cpu);
    }

    /// Leitura do DMA. Se o CPU parou lendo $4000-$401F, o 2A03 também lê os registradores
    /// internos ($4015-$4017) junto com o endereço do DMA (bug do chip, ver o Mesen).
    fn dma_read(&mut self, cpu: &mut Cpu, addr: u16, prev: &mut u16, internal: bool) -> u8 {
        if !internal {
            *prev = addr;
            return if (0x4000..=0x401F).contains(&addr) {
                self.open_bus
            } else {
                self.raw_read(cpu, addr)
            };
        }
        let ia = 0x4000 | (addr & 0x1F);
        let same = ia == addr;
        let v = match ia {
            0x4015 => {
                let v = self.raw_read(cpu, 0x4015);
                if !same {
                    self.raw_read(cpu, addr);
                }
                v
            }
            0x4016 | 0x4017 => {
                // o mesmo registrador de controle duas vezes seguidas: o controle não vê a 2ª
                let mut v = if *prev == ia {
                    self.open_bus
                } else {
                    self.raw_read(cpu, ia)
                };
                if !same {
                    // conflito no barramento: bits abertos vêm de fora, o resto é E dos dois
                    const OB: u8 = 0xE0;
                    let ext = self.raw_read(cpu, addr);
                    v = (ext & OB) | ((v & !OB) & (ext & !OB));
                }
                v
            }
            _ => self.raw_read(cpu, addr),
        };
        *prev = ia;
        v
    }

    /// O CPU parou para DMA na leitura de `addr` (o `ProcessPendingDma` do Mesen): ciclo de
    /// parada, ciclos de alinhamento e as leituras do DMC e/ou os 256 pares do DMA de sprites.
    #[inline(never)]
    fn process_pending_dma(&mut self, cpu: &mut Cpu, addr: u16) {
        let mut prev = addr;
        let internal = addr & 0xFFE0 == 0x4000;
        let pad_addr = addr == 0x4016 || addr == 0x4017;
        // o DMC lendo o mesmo endereço esconde a leitura dos controles (/OE fica ativo)
        let skip_first = internal
            && self.dma.dmc_running
            && pad_addr
            && (self.apu.dmc_addr() & 0x1F) == (addr & 0x1F);
        // no NES (não no Famicom) só a 1ª leitura fantasma de $4016/$4017 tem efeito
        let skip_dummy = pad_addr;
        self.dma.need_halt = false;

        self.start_cycle(cpu);
        if !(self.dma.abort_dmc && pad_addr) && !skip_first {
            self.raw_read(cpu, addr);
        }
        self.cycle_end(cpu);
        if self.dma.abort_dmc {
            self.dma.dmc_running = false;
            self.dma.abort_dmc = false;
            if !self.dma.sprite {
                self.dma.need_dummy_read = false;
                return;
            }
        }

        let (mut count, mut spr, mut value) = (0u16, 0u8, 0u8);
        while self.dma.dmc_running || self.dma.sprite {
            let pairs = self.sprite_dma_batch(cpu, internal, count);
            if pairs != 0 {
                let page = usize::from(self.dma.sprite_page) << 8;
                for _ in 0..pairs {
                    let a = page | usize::from(spr);
                    value = if a >= 0x8000 {
                        self.prg_at(a as u16)
                    } else {
                        self.ram[a & 0x7FF]
                    };
                    self.ppu.oam_dma_byte(value);
                    spr = spr.wrapping_add(1);
                }
                // como depois da última escrita do lote
                self.ppu.oam_changed();
                self.ppu.event_valid = false;
                prev = (page | usize::from(spr.wrapping_sub(1))) as u16;
                self.open_bus = value;
                count += pairs * 2;
                cpu.cycles = cpu.cycles.wrapping_add(u32::from(pairs) * 2);
                self.master = self.master.wrapping_add(u32::from(pairs) * 24);
                continue;
            }
            if cpu.cycles & 1 == 0 {
                if self.dma.dmc_running && !self.dma.need_halt && !self.dma.need_dummy_read {
                    // DMC pronto para ler (parada e leitura fantasma já feitas)
                    self.dma_cycle_start(cpu);
                    value = self.dma_read(cpu, self.apu.dmc_addr(), &mut prev, internal);
                    self.cycle_end(cpu);
                    self.dma.dmc_running = false;
                    self.dma.abort_dmc = false;
                    self.apu.dmc_set_buffer(value, &mut self.dma);
                    let c = cpu.cycles;
                    self.apu_after(cpu, c);
                } else if self.dma.sprite {
                    self.dma_cycle_start(cpu);
                    let a = u16::from(self.dma.sprite_page) << 8 | u16::from(spr);
                    value = self.dma_read(cpu, a, &mut prev, internal);
                    self.cycle_end(cpu);
                    spr = spr.wrapping_add(1);
                    count += 1;
                } else {
                    // DMC esperando a parada/leitura fantasma e sem DMA de sprite: ciclo parado
                    self.dma_cycle_start(cpu);
                    if !skip_dummy {
                        self.raw_read(cpu, addr);
                    }
                    self.cycle_end(cpu);
                }
            } else if self.dma.sprite && count & 1 != 0 {
                // escrita do DMA de sprites (depois de uma leitura)
                self.dma_cycle_start(cpu);
                self.open_bus = value;
                self.write_slow(cpu, 0x2004, value);
                self.cycle_end(cpu);
                count += 1;
                if count == 0x200 {
                    self.dma.sprite = false;
                }
            } else {
                // alinhamento até o ciclo de leitura
                self.dma_cycle_start(cpu);
                if !skip_dummy {
                    self.raw_read(cpu, addr);
                }
                self.cycle_end(cpu);
            }
        }
    }
}

impl<const R: bool> Board<'_, R> {
    /// Um ciclo de leitura com todas as conferências: DMA, APU, o acesso, PPU, mapper e
    /// interrupções.
    #[inline(never)]
    fn read_cycle(&mut self, cpu: &mut Cpu, addr: u16) -> u8 {
        if (0x6000..0x8000).contains(&addr)
            && before_due(cpu)
            && let Some(v) = self.wram_read(addr)
        {
            self.open_bus = v;
            cpu.cycles = cpu.cycles.wrapping_add(1);
            return v;
        }
        let reg = !R && addr & 0xE000 == 0x2000;
        let watched = cpu.watching();
        cpu.stir();
        if reg
            && self.before_late_due(cpu)
            && !(addr & 7 == 7 && self.vram_busy(cpu))
            && let Some(v) = self.ppu.late_read(addr)
        {
            if addr & 7 == 2 && self.ppu.quiet_poll {
                cpu.polled(watched, true);
            }
            self.open_bus = v;
            cpu.cycles = cpu.cycles.wrapping_add(1);
            return v;
        }
        self.sync_master(cpu.cycles);
        let halted = self.dma.need_halt;
        if halted {
            self.process_pending_dma(cpu, addr);
        }
        self.start_cycle(cpu);
        let v = self.raw_read(cpu, addr);
        if !R && !halted {
            if addr & 0xE007 == 0x2002 && self.ppu.quiet_poll {
                cpu.polled(watched, true);
            } else if addr == 0x4015 {
                // ler só apaga a flag da IRQ de quadro, e na volta seguinte ela já está apagada
                cpu.polled(watched, false);
            }
        }
        self.cycle_end(cpu);
        self.plan(cpu);
        if reg {
            self.late_plan(cpu);
        }
        v
    }

    /// Um ciclo de escrita com todas as conferências.
    #[inline(never)]
    fn write_cycle(&mut self, cpu: &mut Cpu, addr: u16, v: u8) {
        cpu.stir();
        let reg = !R && addr & 0xE000 == 0x2000;
        if addr >= 0x6000 && before_due(cpu) && self.cart_write(cpu, addr, v)
            || reg && self.before_late_due(cpu) && self.ppu.late_write(addr, v)
        {
            self.open_bus = v;
            cpu.cycles = cpu.cycles.wrapping_add(1);
            return;
        }
        self.sync_master(cpu.cycles);
        self.start_cycle(cpu);
        self.open_bus = v;
        if addr < 0x2000 {
            self.ram[usize::from(addr & 0x7FF)] = v;
        } else {
            self.write_slow(cpu, addr, v);
        }
        self.cycle_end(cpu);
        self.plan(cpu);
        if reg {
            self.late_plan(cpu);
        }
    }

    /// O próximo ciclo ainda está no prazo de [`Board::late_plan`].
    #[inline(always)]
    fn before_late_due(&self, cpu: &Cpu) -> bool {
        (cpu.cycles.wrapping_add(1).wrapping_sub(self.late_due) as i32) < 0
    }

    /// Uma leitura de $2007 no ciclo seguinte a outra: a PPU ainda está atendendo a primeira, e a
    /// segunda devolve o mesmo byte sem andar o endereço. Acontece com a leitura fantasma de um
    /// índice que vira a página e com o DMC parando o CPU em cima da leitura.
    #[inline(always)]
    fn vram_busy(&mut self, cpu: &Cpu) -> bool {
        let busy = cpu.cycles == self.vram_read_at.wrapping_add(1);
        if !busy {
            self.vram_read_at = cpu.cycles;
        }
        busy
    }

    /// Depois de um acesso completo aos registradores da PPU: até que ciclo os próximos podem ir
    /// com ela atrasada. Uma tela montada com a renderização desligada são mais de mil escritas
    /// seguidas, e há jogo que espera o console esquentar escrevendo em $2000 e $2001 sem parar.
    /// Qualquer outro ciclo completo no meio acaba com o prazo ([`Board::plan`]), e o próximo
    /// evento também.
    fn late_plan(&mut self, cpu: &Cpu) {
        let room = self.ppu.late_room();
        if room == 0 {
            return;
        }
        // a escrita vê a PPU posta em dia até 7 ticks depois do começo do ciclo dela
        let until =
            (self.ppu_master + PPU_DIV * (room + 1) + PPU_OFFSET).saturating_sub(self.master + 7);
        let due = cpu.cycles.wrapping_add(until.div_ceil(12) + 1);
        self.late_due = if (due.wrapping_sub(cpu.due) as i32) < 0 {
            due
        } else {
            cpu.due
        };
    }

    /// Depois de um ciclo completo: até que ciclo o barramento pode fazer só o acesso
    /// (`Cpu::due`). Os ciclos pulados são os em que nada do que [`Board::read_cycle`] confere
    /// aconteceria, desde que o acesso seja à RAM ou à ROM (um registrador pode mudar tudo isto):
    ///
    /// - DMA: nenhum pedido de parada;
    /// - APU: ainda não chegou o ciclo em que ela precisa rodar (`apu_next`);
    /// - PPU: o relógio-mestre ainda não alcançou o próximo evento (`sync_at`);
    /// - mapper: a IRQ prevista ainda não venceu (`map_next`);
    /// - interrupções: [`Cpu::end_cycle`] deixaria tudo como está. É o caso com as flags de
    ///   pedido baixas, a linha NMI no nível já visto e a linha IRQ baixa ou barrada pelo I. As
    ///   linhas só mudam em ciclo completo, e o CPU avisa quando mexe no I.
    fn plan(&mut self, cpu: &mut Cpu) {
        let done = cpu.cycles;
        self.late_due = done;
        cpu.due = if R || !self.quiet(cpu) || self.dma.need_halt {
            // o próximo ciclo também é completo
            done
        } else {
            self.next_event(done)
        };
    }

    /// As interrupções estão quietas: [`Cpu::end_cycle`] deixaria tudo como está.
    #[inline(always)]
    fn quiet(&self, cpu: &Cpu) -> bool {
        !(cpu.need_nmi || cpu.prev_need_nmi || cpu.run_irq || cpu.prev_run_irq)
            && cpu.nmi_level == self.ppu.nmi_out
            && (!cpu.irq_line || cpu.i)
    }

    /// O primeiro ciclo, com `done` já feitos e o relógio-mestre em dia, em que a APU, a PPU ou
    /// o mapper têm algo a fazer.
    fn next_event(&self, done: u32) -> u32 {
        // o 1º fim de ciclo com o relógio-mestre em `sync_at` ou depois (12 ticks por ciclo)
        let ahead = if self.sync_at > self.master {
            (self.sync_at - self.master).div_ceil(12)
        } else {
            1
        };
        let mut due = done.wrapping_add(ahead);
        if self.map_event && (self.map_next.wrapping_sub(due) as i32) < 0 {
            due = self.map_next;
        }
        if (self.apu_next.wrapping_sub(due) as i32) < 0 {
            due = self.apu_next;
        }
        due
    }

    /// Quantos pares de leitura e escrita do DMA de sprites podem sair de uma vez a partir de
    /// agora (0 = nenhum). É o caso de todo quadro: o jogo copia os sprites no vblank, da RAM,
    /// com o DMC parado. Aí cada par só passa um byte para a OAM e conta dois ciclos: a PPU não
    /// desenha nada no vblank, e até o próximo evento nem APU, nem mapper, nem as interrupções
    /// mudam. O lote para antes desse evento: o ciclo dele vai pelo caminho completo e depois
    /// vem outro lote (com o DMC tocando ou a IRQ do mapper ligada há eventos no meio do DMA).
    /// O último par também fica de fora: é a escrita dele que deixa o barramento interno da PPU
    /// como estaria.
    fn sprite_dma_batch(&mut self, cpu: &Cpu, internal: bool, count: u16) -> u16 {
        let d = &self.dma;
        let page = d.sprite_page;
        if R || internal
            || !d.sprite
            || d.dmc_running
            || d.abort_dmc
            || d.need_halt
            || d.need_dummy_read
            || count & 1 != 0
            || cpu.cycles & 1 != 0
            || (0x20..0x80).contains(&page)
            || !self.quiet(cpu)
        {
            return 0;
        }
        // só cabem os pares que terminam antes do ciclo do evento
        let left = i32::from((0x200 - count) / 2) - 1;
        let room = self.next_event(cpu.cycles).wrapping_sub(cpu.cycles) as i32;
        let pairs = left.min((room - 1) / 2);
        if pairs <= 0 {
            return 0;
        }
        self.ppu_catch_up();
        if !self.ppu.in_vblank() {
            return 0;
        }
        pairs as u16
    }
}

impl<const R: bool> Bus for Board<'_, R> {
    /// A referência faz todo ciclo completo: não teria volta nenhuma para contar.
    const IDLE: bool = !R;

    fn status_room(&mut self, cpu: &Cpu) -> u32 {
        self.sync_master(cpu.cycles);
        let until = self.ppu_master + PPU_DIV * self.ppu.status_room();
        until.saturating_sub(self.master) / 12
    }

    #[inline(always)]
    fn read(&mut self, cpu: &mut Cpu, addr: u16) -> u8 {
        let c = cpu.cycles.wrapping_add(1);
        // ciclo sem nada a conferir e memória comum: só o acesso e a contagem
        if before_due(cpu) {
            let v = if addr >= 0x8000 {
                self.prg_at(addr)
            } else if addr < 0x2000 {
                self.ram[usize::from(addr & 0x7FF)]
            } else {
                return self.read_cycle(cpu, addr);
            };
            self.open_bus = v;
            cpu.cycles = c;
            return v;
        }
        self.read_cycle(cpu, addr)
    }

    #[inline(always)]
    fn write(&mut self, cpu: &mut Cpu, addr: u16, v: u8) {
        let c = cpu.cycles.wrapping_add(1);
        if before_due(cpu) && addr < 0x2000 {
            self.open_bus = v;
            self.ram[usize::from(addr & 0x7FF)] = v;
            cpu.cycles = c;
            cpu.stir();
            return;
        }
        self.write_cycle(cpu, addr, v);
    }
}

impl<'a, const R: bool> Nes<'a, R> {
    /// Console desligado e sem cartucho: só serve de ponto de partida para [`Nes::restart`]. É
    /// `const` para o firmware guardar o console num `static` sem montá-lo na pilha (são 110 KB,
    /// e a placa tem 512 KB de RAM para tudo).
    pub const fn blank() -> Self {
        Nes {
            cpu: Cpu::BLANK,
            bus: Board {
                master: 0,
                tick0: 0,
                sync_at: 0,
                ppu_master: 0,
                apu_next: 0,
                map_next: 0,
                map_prev: 0,
                late_due: 0,
                vram_read_at: 0,
                open_bus: 0,
                has_cpu_cycle: false,
                map_event: false,
                pad: [0; 2],
                pad_shift: [0; 2],
                pad_strobe: false,
                prg_page: [&NO_PRG; 4],
                ram: [0; 0x800],
                prg: &[],
                map: Mapper::blank(),
                dma: Dma::BLANK,
                apu: Apu::blank(),
                ppu: Ppu::new(&[]),
                prg_ram: [0; 0x2000],
            },
            battery: false,
        }
    }

    /// Carrega uma imagem iNES (só lê o buffer, não copia a PRG nem a CHR) e liga o console.
    pub fn new(rom: &'a [u8]) -> Result<Self, LoadError> {
        let mut nes = Self::blank();
        nes.restart(rom)?;
        Ok(nes)
    }

    /// Troca o cartucho e liga de novo, tudo no lugar: o estado fica igual ao de [`Nes::new`], sem
    /// montar outro console na pilha. Se a imagem não serve, devolve o erro e não mexe em nada.
    pub fn restart(&mut self, rom: &'a [u8]) -> Result<(), LoadError> {
        if rom.len() < 16 || &rom[..4] != b"NES\x1A" {
            return Err(LoadError::NotInes);
        }
        let prg = usize::from(rom[4]) * 0x4000;
        let chr = usize::from(rom[5]) * 0x2000;
        let off = 16 + if rom[6] & 0x04 != 0 { 512 } else { 0 };
        if off + prg + chr > rom.len() || prg == 0 {
            return Err(LoadError::Truncated);
        }
        let id = mapper_id(rom);
        let Some(id) = u8::try_from(id).ok().filter(|&i| Mapper::supported(i)) else {
            return Err(LoadError::Mapper(id));
        };
        let mut chr_ram_size = 0x2000u32;
        if rom[7] & 0x0C == 0x08 && rom[11] & 0x0F != 0 {
            // NES 2.0: tamanho da CHR-RAM = 64 << n
            chr_ram_size = (64u32 << (rom[11] & 0x0F)).min(0x8000);
        }
        let vertical = rom[6] & 1 != 0;
        let battery = rom[6] & 2 != 0;
        let four_screen = rom[6] & 8 != 0;

        self.bus.ppu.restart(&rom[off + prg..off + prg + chr]);
        self.bus.ppu.power();
        let map = Mapper::new(
            id,
            prg as u32,
            chr_ram_size,
            vertical,
            four_screen,
            &mut self.bus.ppu,
        );
        let prg = &rom[off..off + prg];
        // INFALLIBLE: a PRG tem pelo menos 16 KB (conferido acima)
        let first: &[u8; 0x2000] = prg[..0x2000].try_into().expect("PRG vazia");
        self.cpu = Cpu::BLANK;
        // sem `..`: o compilador cobra aqui todo campo novo do barramento (a PPU já foi acima)
        let Board {
            master,
            tick0,
            sync_at,
            ppu_master,
            apu_next,
            map_next,
            map_prev,
            late_due,
            vram_read_at,
            open_bus,
            has_cpu_cycle,
            map_event,
            pad,
            pad_shift,
            pad_strobe,
            prg_page,
            ram,
            prg: prg_rom,
            map: mapper,
            dma,
            apu,
            ppu: _,
            prg_ram,
        } = &mut self.bus;
        for r in [
            sync_at,
            ppu_master,
            apu_next,
            map_next,
            map_prev,
            late_due,
            vram_read_at,
        ] {
            *r = 0;
        }
        // O Mesen liga com o relógio-mestre um ciclo adiantado e o CPU dele gasta 8 ciclos na
        // partida, um a mais que aqui: com dois ciclos de vantagem a PPU fica nos mesmos 6
        // pontos à frente, e cada escrita do jogo cai no mesmo ponto da tela que lá.
        *master = POWER_ON_TICKS;
        *tick0 = POWER_ON_TICKS;
        *open_bus = 0;
        *has_cpu_cycle = map.has_cpu_cycle;
        *map_event = false;
        *pad = [0; 2];
        *pad_shift = [0; 2];
        *pad_strobe = false;
        prg_page.fill(first);
        ram.fill(0);
        *prg_rom = prg;
        *mapper = map;
        *dma = Dma::BLANK;
        apu.restart(0);
        prg_ram.fill(0);
        if off > 16 {
            // o "trainer" dos copiadores: 512 bytes de código que o jogo espera em $7000
            prg_ram[0x1000..0x1200].copy_from_slice(&rom[16..off]);
        }
        self.battery = battery;
        self.bus.map_prg();
        self.bus.apu.set_mapper(id);
        self.start();
        Ok(())
    }

    /// Tira o cartucho: o console deixa de apontar para a imagem, e a plataforma pode reusar a
    /// memória dela. Sem cartucho o console não roda; só [`Nes::restart`] o liga de novo.
    pub fn eject(&mut self) {
        self.bus.prg = &[];
        self.bus.prg_page.fill(&NO_PRG);
        self.bus.ppu.eject();
    }

    /// Partida do CPU depois de ligar ou do reset: como no Mesen, a APU roda um ciclo antes dos
    /// 7 ciclos de partida do CPU.
    fn start(&mut self) {
        let b = &mut self.bus;
        b.apu.exec(0, &mut b.dma);
        b.apu_next = b.apu.next_exec(0);
        self.cpu.reset(&mut self.bus);
    }

    /// Botão reset (não é desligar): CPU, APU e os registradores da PPU que o reset zera; a RAM,
    /// a VRAM e o cartucho continuam.
    pub fn reset(&mut self) {
        let (a, x, y, s, p) = (
            self.cpu.a,
            self.cpu.x,
            self.cpu.y,
            self.cpu.s,
            self.cpu.get_p(false),
        );
        let b = &mut self.bus;
        // o contador de ciclos recomeça do 0 e o relógio-mestre segue de onde está
        b.sync_master(self.cpu.cycles);
        b.tick0 = b.master;
        // os contadores do mapper ficam em dia antes
        b.map_catch_up(self.cpu.cycles);
        b.map_prev = 0;
        b.late_due = 0;
        b.map_catch_up(0);
        b.dma = Dma::default();
        b.apu.reset(true, 0);
        b.ppu.ctrl = 0;
        b.ppu.mask = 0;
        b.ppu.w = false;
        b.ppu.read_buf = 0;
        b.ppu.nmi_out = false;
        self.start();
        // o reset do 6502 não zera os registradores: só desce a pilha 3 e liga o I
        self.cpu.a = a;
        self.cpu.x = x;
        self.cpu.y = y;
        self.cpu.s = s.wrapping_sub(3);
        self.cpu.set_p(p | 0x04);
    }

    /// Amostras de áudio (16 bits, mono, `apu::SAMPLE_RATE`) desde a última chamada.
    pub fn set_sample_period(&mut self, cycles: u64, samples: u64) {
        self.bus.apu.set_sample_period(cycles, samples);
    }

    pub fn take_samples(&mut self, out: &mut [i16]) -> usize {
        self.bus.apu.take_samples(out)
    }

    /// Uma instrução.
    pub fn step(&mut self) {
        self.cpu.step(&mut self.bus);
        self.bus.sync_master(self.cpu.cycles);
    }

    /// Até a PPU terminar um quadro.
    pub fn run_frame(&mut self) {
        self.bus.ppu.frame_done = false;
        while !self.bus.ppu.frame_done {
            self.cpu.step(&mut self.bus);
        }
        // a APU em dia até o fim do quadro, para o áudio sair completo
        let c = self.cpu.cycles;
        let b = &mut self.bus;
        b.apu.catch_up(c, &mut b.dma);
        b.apu_after(&mut self.cpu, c);
        let b = &mut self.bus;
        b.sync_master(c);
        let base = b.ppu_master;
        b.master = b.master.wrapping_sub(base);
        b.tick0 = b.tick0.wrapping_sub(base);
        b.ppu_master = 0;
        b.sync_at = b.sync_at.wrapping_sub(base);
        // a APU acabou de andar: o próximo ciclo confere tudo e refaz o plano
        self.cpu.due = self.cpu.cycles;
        self.bus.late_due = self.cpu.cycles;
    }
}
