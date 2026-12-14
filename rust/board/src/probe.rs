//! Sonda do sinal de vídeo: o PIO2 lê os oito pinos do HDMI a cada ciclo do sistema, enquanto o
//! PIO0 os aciona, e as amostras vão para o PC pela serial. Lá o `cargo xtask signal` decodifica
//! o DVI como um monitor faria e confere a linha, os sincronismos e a imagem.

use crate::serial::{self, log};
use crate::{alive, video};
use rp235x_hal::pac;

/// canal de DMA da captura (o vídeo usa os canais 0 a 5 e o controle USB o 6)
const DMA_CH: usize = 7;
const DREQ_PIO2_RX0: u8 = 20;
const PINS: core::ops::Range<usize> = 32..40;
/// o PIO2 enxerga os GPIO 16-47 como 0-31
const GPIO_BASE: usize = 16;

/// Enche `buf` com uma amostra por ciclo (bit 0 = GPIO 32) a partir do começo da linha `line` da
/// tela, e manda tudo em hexadecimal.
pub fn run(line: u32, buf: &mut [u8]) {
    // SAFETY: o PIO2 e o canal 7 são só daqui; dos pinos do vídeo só se liga a entrada, que não
    // muda o que sai; e `buf` fica emprestado até o DMA terminar.
    unsafe {
        let p = pac::Peripherals::steal();
        p.RESETS.reset().modify(|_, w| w.pio2().clear_bit());
        while p.RESETS.reset_done().read().pio2().bit_is_clear() {}
        for gpio in PINS {
            p.PADS_BANK0.gpio(gpio).modify(|_, w| w.ie().set_bit());
        }
        let pio = &p.PIO2;
        pio.ctrl().write(|w| w.bits(0));
        pio.gpiobase().write(|w| w.bits(GPIO_BASE as u32));
        pio.instr_mem(0).write(|w| w.bits(0x4008)); // in pins, 8
        let s = pio.sm(0);
        s.sm_clkdiv().write(|w| w.bits(1 << 16));
        s.sm_execctrl().write(|w| w.bits(0)); // a instrução 0 se repete
        // Entrada para a direita, autopush com 32 bits, FIFO de recepção dobrado. Dobrar o FIFO o
        // esvazia: sobraram nele as últimas amostras da captura anterior.
        s.sm_shiftctrl().write(|w| w.bits(0));
        s.sm_shiftctrl()
            .write(|w| w.bits((1 << 31) | (1 << 18) | (1 << 16)));
        s.sm_pinctrl()
            .write(|w| w.bits(((PINS.start - GPIO_BASE) as u32) << 15));
        s.sm_instr().write(|w| w.bits(0)); // jmp 0

        let ch = p.DMA.ch(DMA_CH);
        ch.ch_read_addr()
            .write(|w| w.bits(pio.rxf(0).as_ptr() as u32));
        ch.ch_write_addr()
            .write(|w| w.bits(buf.as_mut_ptr() as u32));
        ch.ch_trans_count()
            .write(|w| w.bits((buf.len() / 4) as u32));
        ch.ch_ctrl_trig().write(|w| {
            w.en()
                .set_bit()
                .high_priority()
                .set_bit()
                .data_size()
                .size_word()
                .incr_read()
                .clear_bit()
                .incr_write()
                .set_bit()
                // encadeado em si mesmo: em nenhum outro
                .chain_to()
                .bits(DMA_CH as u8)
                .treq_sel()
                .bits(DREQ_PIO2_RX0)
        });
        video::wait_screen_line(line);
        // liga a máquina 0 (enable + restart + divisor)
        pio.ctrl().write(|w| w.bits(1 | (1 << 4) | (1 << 8)));
        while ch.ch_ctrl_trig().read().busy().bit_is_set() {}
        pio.ctrl().write(|w| w.bits(0));
    }
    for chunk in buf.chunks(64) {
        log!("sinal: {}", Hex(chunk));
        // o log é um buffer que dá a volta: espera o PC levar cada linha
        serial::flush();
        alive();
    }
    log!("sinal: fim");
}

struct Hex<'a>(&'a [u8]);

impl core::fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}
