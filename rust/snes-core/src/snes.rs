//! O console montado: junta a CPU ao resto e roda quadro a quadro.

use crate::bus::{Bus, PAGES};
use crate::cart::{self, Header, LoadError};
use crate::cpu::Cpu;
use crate::dsp::OUT;
use crate::line::Screen;
use crate::ppu::Objects;
use crate::queue::{Painter, Queue};
use crate::sa1::IRAM;

/// A memória do console, que é de quem o roda: na placa cada parte mora num lugar. A ROM (já sem
/// os 512 bytes do copiador, ver [`cart::copier_header`]), a WRAM e a RAM do cartucho começam num
/// múltiplo de 8 KB.
pub struct Memory<'a> {
    pub rom: &'a [u8],
    pub wram: &'a mut [u8; 0x2_0000],
    pub vram: &'a mut [u16; 0x8000],
    pub aram: &'a mut [u8; 0x1_0000],
    /// ao menos [`Header::sram`] bytes
    pub sram: &'a mut [u8],
    pub map: &'a mut [usize; PAGES],
    /// começa como [`Parts::new`]
    pub parts: &'a mut Parts,
    pub screen: &'a mut Screen,
    /// a RAM e o mapa do SA-1, que só os cartuchos com o chip usam
    pub iram: &'a mut [u8; IRAM],
    pub chip_map: &'a mut [usize; PAGES],
}

/// As partes grandes do console que não são memória dele. Ficam com quem o roda, como a memória:
/// dentro do [`Snes`], montá-lo passaria tudo pela pilha, que na placa é pequena.
pub struct Parts {
    pub objects: Objects,
    pub queue: Queue,
    pub painter: Painter,
    pub sound: [[i16; 2]; OUT],
}

impl Default for Parts {
    fn default() -> Self {
        Self::new()
    }
}

impl Parts {
    pub const fn new() -> Self {
        Parts {
            objects: Objects::EMPTY,
            queue: Queue::new(),
            painter: Painter::NEW,
            sound: [[0; 2]; OUT],
        }
    }
}

pub struct Snes<'a> {
    pub cpu: Cpu,
    pub bus: Bus<'a>,
    pub header: Header,
}

impl<'a> Snes<'a> {
    /// Liga o console, com a memória zerada. A RAM do cartucho fica como veio.
    pub fn new(mut memory: Memory<'a>) -> Result<Self, LoadError> {
        let header = cart::header(memory.rom)?;
        if memory.sram.len() < header.sram {
            return Err(LoadError::Invalid);
        }
        let (sram, _) = core::mem::take(&mut memory.sram).split_at_mut(header.sram);
        memory.sram = sram;
        memory.wram.fill(0);
        memory.vram.fill(0);
        memory.aram.fill(0);
        memory.iram.fill(0);
        let mut snes = Snes {
            cpu: Cpu::new(),
            bus: Bus::new(memory, header)?,
            header,
        };
        snes.reset();
        Ok(snes)
    }

    pub fn reset(&mut self) {
        self.bus.reset();
        self.cpu.reset(&mut self.bus);
        self.bus.schedule();
    }

    /// Roda um quadro, da linha 0 até a volta para ela.
    // sem inline: na placa, quem chama está na flash, e este laço tem que rodar da RAM
    #[inline(never)]
    pub fn run_frame(&mut self) {
        self.bus.frame_done = false;
        while !self.bus.frame_done {
            self.slice();
        }
        self.bus.run_sound();
    }

    /// A CPU até o próximo evento, e o evento.
    #[inline(always)]
    fn slice(&mut self) {
        let (cpu, bus) = (&mut self.cpu, &mut self.bus);
        if cpu.stopped {
            bus.clk = bus.clk.max(bus.stop);
        } else if bus.nmi_pending {
            bus.nmi_pending = false;
            cpu.interrupt(bus, 0xFFEA);
        } else if bus.irq_pending() && (!cpu.irq_off || cpu.waiting) {
            cpu.waiting = false;
            if !cpu.irq_off {
                cpu.interrupt(bus, 0xFFEE);
            }
        }
        if cpu.waiting {
            bus.clk = bus.clk.max(bus.stop);
        } else {
            cpu.run(bus);
        }
        bus.events();
    }
}
