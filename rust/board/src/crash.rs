//! Onde o firmware parou. Uma falha do processador ou um pânico fica anotado num canto da RAM que
//! o boot não apaga; o watchdog reinicia a placa (`arm_rescue`), e o log do boot seguinte conta.

use crate::serial::log;
use core::panic::PanicInfo;
use core::ptr::addr_of_mut;
use cortex_m_rt::{ExceptionFrame, exception};

/// o registro foi escrito por este arquivo (a RAM liga com lixo)
const FAULT: u32 = 0xDEAD_FA17;
const PANIC: u32 = 0xDEAD_0FF1;

/// Marca, núcleo e mais cinco números: numa falha PC, LR, CFSR, HFSR e BFAR; num pânico o arquivo
/// (endereço e tamanho) e a linha.
#[unsafe(link_section = ".uninit.CRASH")]
static mut CRASH: [u32; 7] = [0; 7];

fn record(kind: u32, values: [u32; 5]) -> ! {
    // SAFETY: registrador de leitura; CRASH só é escrita aqui, com o firmware já parado, e em
    // `report`, no boot.
    unsafe {
        let core = (0xd000_0000 as *const u32).read_volatile(); // SIO.CPUID
        let out = addr_of_mut!(CRASH).cast::<u32>();
        out.add(1).write_volatile(core);
        for (i, v) in values.into_iter().enumerate() {
            out.add(2 + i).write_volatile(v);
        }
        out.write_volatile(kind);
    }
    loop {
        cortex_m::asm::nop();
    }
}

#[exception]
unsafe fn HardFault(at: &ExceptionFrame) -> ! {
    // SAFETY: registradores de falha do Cortex-M33, só leitura.
    let [cfsr, hfsr, bfar] = unsafe {
        [0xe000_ed28u32, 0xe000_ed2c, 0xe000_ed38].map(|r| (r as *const u32).read_volatile())
    };
    record(FAULT, [at.pc(), at.lr(), cfsr, hfsr, bfar])
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let (file, line) = info.location().map_or(("?", 0), |l| (l.file(), l.line()));
    record(PANIC, [file.as_ptr() as u32, file.len() as u32, line, 0, 0])
}

/// Conta no log o que parou o firmware da última vez, uma vez só.
pub fn report() {
    // SAFETY: no boot nada mais usa CRASH.
    let [kind, core, a, b, c, d, e] = unsafe { addr_of_mut!(CRASH).replace([0; 7]) };
    match kind {
        FAULT => log!(
            "parada anterior: falha no nucleo {}: pc={:08x} lr={:08x} cfsr={:08x} hfsr={:08x} bfar={:08x}",
            core,
            a,
            b,
            c,
            d,
            e
        ),
        PANIC => {
            // SAFETY: o nome do arquivo é uma constante da flash deste mesmo firmware. Se outro
            // foi gravado no lugar, são bytes quaisquer da flash, e o log troca o que não é texto.
            let file = unsafe { core::slice::from_raw_parts(a as *const u8, (b as usize).min(80)) };
            log!(
                "parada anterior: panico no nucleo {}: {}:{}",
                core,
                core::str::from_utf8(file).unwrap_or("?"),
                c
            );
        }
        _ => {}
    }
}
