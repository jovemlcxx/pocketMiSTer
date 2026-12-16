//! O mesmo que o `main.rs` deste crate, para o `snes-core`. A ROM (a partir de um múltiplo de 8 KB),
//! a memória do som e a do cartucho ficam na janela da PSRAM, e o resto na SRAM, como na placa.
#![no_std]
#![no_main]

use core::ptr::{addr_of, addr_of_mut, read_volatile};
use snes_core::bus::PAGES;
use snes_core::line::Screen;
use snes_core::sa1;
use snes_core::{Memory, Parts, Snes, cart};

#[unsafe(no_mangle)]
static mut rom_ptr: u32 = 0;
#[unsafe(no_mangle)]
static mut rom_size: u32 = 0;

/// a memória do som e a do cartucho, no fim da PSRAM
const ARAM: usize = 0x1100_0000 + (7 << 20);
const SRAM: usize = ARAM + 0x1_0000;

#[repr(align(8192))]
struct Wram([u8; 0x2_0000]);

static mut WRAM: Wram = Wram([0; 0x2_0000]);
static mut VRAM: [u16; 0x8000] = [0; 0x8000];
static mut MAP: [usize; PAGES] = [0; PAGES];
static mut PARTS: Parts = Parts::new();
static mut SCREEN: Screen = Screen::BLACK;
static mut IRAM: [u8; sa1::IRAM] = [0; sa1::IRAM];
static mut CHIP_MAP: [usize; PAGES] = [0; PAGES];
static mut SNES: Option<Snes<'static>> = None;

#[unsafe(no_mangle)]
pub extern "C" fn bench_init() -> i32 {
    // SAFETY: um só núcleo e nenhuma interrupção; esta função roda uma vez, então cada `static`
    // tem um só dono, e a janela da PSRAM fica mapeada e é só do console até o fim da medição.
    let memory = unsafe {
        let ptr = read_volatile(addr_of!(rom_ptr)) as usize as *const u8;
        let len = read_volatile(addr_of!(rom_size)) as usize;
        let rom = core::slice::from_raw_parts(ptr, len);
        Memory {
            // quem mede já tira o cabeçalho do copiador
            rom: &rom[cart::copier_header(len)..],
            wram: &mut *addr_of_mut!(WRAM.0),
            vram: &mut *addr_of_mut!(VRAM),
            aram: &mut *(ARAM as *mut [u8; 0x1_0000]),
            sram: core::slice::from_raw_parts_mut(SRAM as *mut u8, 0x4_0000),
            map: &mut *addr_of_mut!(MAP),
            parts: &mut *addr_of_mut!(PARTS),
            screen: &mut *addr_of_mut!(SCREEN),
            iram: &mut *addr_of_mut!(IRAM),
            chip_map: &mut *addr_of_mut!(CHIP_MAP),
        }
    };
    match Snes::new(memory) {
        Ok(snes) => {
            // SAFETY: como acima; nenhuma outra referência a SNES existe.
            unsafe { *addr_of_mut!(SNES) = Some(snes) };
            0
        }
        Err(_) => 1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bench_frames(n: u32, pad: u32) {
    // SAFETY: um só núcleo, nenhuma interrupção e nenhuma outra referência a SNES viva.
    if let Some(snes) = unsafe { (*addr_of_mut!(SNES)).as_mut() } {
        snes.bus.pads[0] = pad as u16;
        for _ in 0..n {
            snes.run_frame();
            snes.bus.spc.run_dsp();
            snes.bus.spc.dsp.n = 0;
        }
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
