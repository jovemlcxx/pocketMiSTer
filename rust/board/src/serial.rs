//! Porta serial pela USB da placa (a porta "USB", a mesma da gravação): o log do firmware para o
//! PC, botões de teste vindos do PC e o reinício em BOOTSEL quando o PC põe a porta a 1200 baud
//! (o "toque" do Arduino e do pico-sdk), para gravar de novo sem apertar o botão BOOT.
//!
//! No PC a placa aparece como /dev/ttyACM*:
//!
//!   (stty raw -echo; cat) < /dev/ttyACM0                 lê o log (repetido a cada vez que a porta abre)
//!   stty -F /dev/ttyACM0 1200                            reinicia a placa em BOOTSEL
//!   printf '\377\010\000' > /dev/ttyACM0                 aperta Start (0xFF, 7 bits baixos, 5 altos)
//!
//! `cargo xtask board` pede o autoteste (`selftest.rs`) com o quadro 0xFE, dois números de jogo, o
//! primeiro e o seguinte ao último, cada um do mesmo jeito (7 bits baixos, 7 altos), e quantos
//! minutos de jogo sorteado vêm depois do roteiro de 30 segundos (0 a 15). Com 0xFD e
//! um degrau de `clock::MODES` mais a tensão (em passos de 50 mV, 0 = a do degrau) ele reinicia a
//! placa em outro relógio. Com 0xFC e o número de uma linha da tela, manda o que saiu nos pinos do
//! HDMI a partir dela (`probe.rs`).
//!
//! Tudo roda na interrupção da USB, no núcleo 0. O resto do firmware só escreve no log e lê os
//! botões, e o núcleo 1 (vídeo) não pode usar nada daqui.

use crate::disk;
use core::cell::RefCell;
use core::fmt;
use core::ops::Range;
use core::sync::atomic::{AtomicU16, AtomicU32, Ordering};
use cortex_m::interrupt::Mutex;
use rp235x_hal as hal;
use rp235x_hal::pac::{self, interrupt};
use usb_device::class_prelude::UsbBusAllocator;
use usb_device::prelude::*;
use usbd_serial::SerialPort;

/// O log fica guardado e é mostrado de novo a cada vez que o PC abre a porta. No Windows a porta
/// é aberta sozinha por um instante quando a placa aparece (o sistema procura um mouse ou modem
/// serial), e um log que saísse uma vez só era consumido ali, antes de alguém ler. Ficam
/// guardados o começo (o que a placa disse ao ligar) e os bytes mais recentes do resto.
const LOG_LEN: usize = 4096;
/// quanto do começo do log nunca é apagado
const HEAD_LEN: usize = 1536;
/// o que sobra para os bytes mais recentes
const TAIL_LEN: usize = LOG_LEN - HEAD_LEN;

struct Ring {
    buf: [u8; LOG_LEN],
    /// bytes escritos desde o boot
    written: usize,
    /// quantos deles já foram mandados (ou pulados) desde que a porta abriu
    sent: usize,
}

impl Ring {
    /// Onde mora o byte de número `pos`: o começo fica parado, o resto dá a volta.
    const fn slot(pos: usize) -> usize {
        if pos < HEAD_LEN {
            pos
        } else {
            HEAD_LEN + (pos - HEAD_LEN) % TAIL_LEN
        }
    }

    fn push(&mut self, b: u8) {
        self.buf[Self::slot(self.written)] = b;
        self.written += 1;
    }

    /// O próximo trecho a mandar, sem dar a volta no buffer; vazio quando não há mais nada.
    fn pending(&mut self) -> &[u8] {
        if self.sent >= HEAD_LEN {
            // o que já foi escrito por cima não volta
            self.sent = self.sent.max(self.written.saturating_sub(TAIL_LEN));
        }
        let (stop, wall) = if self.sent < HEAD_LEN {
            (self.written.min(HEAD_LEN), HEAD_LEN)
        } else {
            (self.written, LOG_LEN)
        };
        let at = Self::slot(self.sent);
        let n = (stop - self.sent).min(wall - at);
        &self.buf[at..at + n]
    }
}

// o começo não se mexe e o resto dá a volta dentro da sua parte
const _: () = {
    assert!(Ring::slot(HEAD_LEN - 1) == HEAD_LEN - 1);
    assert!(Ring::slot(HEAD_LEN) == HEAD_LEN);
    assert!(Ring::slot(LOG_LEN - 1) == LOG_LEN - 1);
    assert!(Ring::slot(LOG_LEN) == HEAD_LEN);
};

struct Usb {
    dev: UsbDevice<'static, hal::usb::UsbBus>,
    port: SerialPort<'static, hal::usb::UsbBus>,
    disk: disk::Class,
    rx: Rx,
    /// o PC estava com a porta aberta (DTR) da última vez
    open: bool,
}

/// O quadro que está chegando do PC: o primeiro byte diz o que ele é.
#[derive(Default)]
struct Rx {
    kind: u8,
    /// bytes já recebidos (0 = esperando o primeiro)
    n: u8,
    /// os de depois do primeiro, 7 bits cada, o mais baixo primeiro
    value: u32,
}

static USB: Mutex<RefCell<Option<Usb>>> = Mutex::new(RefCell::new(None));
static LOG: Mutex<RefCell<Ring>> = Mutex::new(RefCell::new(Ring {
    buf: [0; LOG_LEN],
    written: 0,
    sent: 0,
}));
/// botões mandados pelo PC, no formato do controle de SNES (`pads::snes`)
static TEST_PAD: AtomicU16 = AtomicU16::new(0);
/// autoteste pedido pelo PC: o primeiro jogo nos 14 bits baixos, o seguinte ao último nos 14
/// de cima e os minutos a mais nos 4 que sobram (0 = nenhum pedido)
static SELF_TEST: AtomicU32 = AtomicU32::new(0);
/// troca de relógio pedida pelo PC, mais 1 (0 = nenhuma): o degrau nos 7 bits baixos e a tensão,
/// em passos de 50 mV, nos altos
static CLOCK: AtomicU32 = AtomicU32::new(0);

/// linha da tela em que o PC pediu para capturar o sinal de vídeo, mais 1 (0 = nenhum pedido)
static PROBE: AtomicU32 = AtomicU32::new(0);

/// Liga a USB como porta serial. Se algo falhar a placa segue sem ela.
pub fn init(
    usb: pac::USB,
    dpram: pac::USB_DPRAM,
    clock: hal::clocks::UsbClock,
    resets: &mut pac::RESETS,
) {
    let bus = hal::usb::UsbBus::new(usb, dpram, clock, true, resets);
    let Some(bus) =
        cortex_m::singleton!(: UsbBusAllocator<hal::usb::UsbBus> = UsbBusAllocator::new(bus))
    else {
        return;
    };
    let bus: &'static UsbBusAllocator<hal::usb::UsbBus> = bus;
    let port = SerialPort::new(bus);
    let disk = disk::Class::new(bus);
    let strings = StringDescriptors::default()
        .manufacturer("pocketMiSTer")
        .product("pocketMiSTer")
        // o Windows guarda o driver pelo número: com o "1", de quando só havia a porta serial, ele
        // não veria o disco
        .serial_number("2");
    // 16c0:27dd é o par de uso livre para portas seriais CDC (o mesmo dos exemplos da rp-hal)
    let Ok(builder) = UsbDeviceBuilder::new(bus, UsbVidPid(0x16c0, 0x27dd)).strings(&[strings])
    else {
        return;
    };
    let Ok(builder) = builder.max_packet_size_0(64) else {
        return;
    };
    let dev = builder.composite_with_iads().device_release(0x0200).build();
    cortex_m::interrupt::free(|cs| {
        *USB.borrow(cs).borrow_mut() = Some(Usb {
            dev,
            port,
            disk,
            rx: Rx::default(),
            open: false,
        });
    });
    // SAFETY: o tratador só usa USB e LOG, que já estão prontos.
    unsafe { cortex_m::peripheral::NVIC::unmask(pac::Interrupt::USBCTRL_IRQ) };
}

/// A placa está ligada a um computador, e não só a uma fonte.
pub fn on_pc() -> bool {
    cortex_m::interrupt::free(|cs| {
        let usb = USB.borrow(cs).borrow();
        usb.as_ref()
            .is_some_and(|u| u.dev.state() == UsbDeviceState::Configured)
    })
}

/// Usa a parte do disco, e acorda o tratador para ele seguir dali.
pub fn with_disk<T>(f: impl FnOnce(&mut disk::Class) -> T) -> Option<T> {
    let out = cortex_m::interrupt::free(|cs| {
        USB.borrow(cs)
            .borrow_mut()
            .as_mut()
            .map(|usb| f(&mut usb.disk))
    });
    if out.is_some() {
        // SAFETY: como em `init`. O tratador pode ter se desligado à espera do cartão.
        unsafe { cortex_m::peripheral::NVIC::unmask(pac::Interrupt::USBCTRL_IRQ) };
        cortex_m::peripheral::NVIC::pend(pac::Interrupt::USBCTRL_IRQ);
    }
    out
}

/// Botões de teste que o PC mandou por último (0 = nenhum).
pub fn test_pad() -> u16 {
    TEST_PAD.load(Ordering::Relaxed)
}

/// Os jogos do autoteste que o PC pediu, e quantos minutos a mais de cada um. Cada pedido vale uma
/// vez.
pub fn take_self_test() -> Option<(Range<usize>, u32)> {
    let asked = SELF_TEST.swap(0, Ordering::Relaxed);
    let number = |v: u32| (v & 0x3FFF) as usize;
    (asked != 0).then_some((number(asked)..number(asked >> 14), asked >> 28))
}

/// O degrau de relógio que o PC pediu e a tensão, em milivolts (0 = a do degrau).
pub fn take_clock() -> Option<(usize, u32)> {
    let asked = CLOCK.swap(0, Ordering::Relaxed).checked_sub(1)?;
    Some(((asked & 0x7F) as usize, (asked >> 7) * 50))
}

/// A linha da tela a partir da qual o PC pediu o sinal de vídeo.
pub fn take_probe() -> Option<u32> {
    PROBE.swap(0, Ordering::Relaxed).checked_sub(1)
}

/// Espera o PC levar tudo o que está no log, ou fechar a porta.
pub fn flush() {
    while cortex_m::interrupt::free(|cs| {
        let log = LOG.borrow(cs).borrow();
        let usb = USB.borrow(cs).borrow();
        log.sent < log.written && usb.as_ref().is_some_and(|u| u.open)
    }) {}
}

/// Destino do `log!`.
pub struct Log;

impl fmt::Write for Log {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        cortex_m::interrupt::free(|cs| {
            let mut log = LOG.borrow(cs).borrow_mut();
            for &b in s.as_bytes() {
                log.push(b);
            }
        });
        // quem manda os bytes é o tratador da USB
        cortex_m::peripheral::NVIC::pend(pac::Interrupt::USBCTRL_IRQ);
        Ok(())
    }
}

/// Uma linha no log da porta serial, com os argumentos do `format!`. Só ASCII: o PC pode devolver
/// o eco, e um byte acima de 0x7F não pode parecer começo de quadro de botões.
macro_rules! log {
    ($($arg:tt)*) => {{
        use core::fmt::Write as _;
        let _ = writeln!($crate::serial::Log, $($arg)*);
    }};
}
pub(crate) use log;

/// Um byte vindo do PC. Quadros: 0xFF (botões), 0xFD (relógio) e 0xFC (sinal de vídeo) com 2
/// bytes de valor, e 0xFE (autoteste) com 5; cada um leva 7 bits (< 0x80), os mais baixos
/// primeiro.
fn rx(rx: &mut Rx, b: u8) {
    match (rx.n, b) {
        (_, 0xFC..=0xFF) => (rx.kind, rx.n, rx.value) = (b, 1, 0),
        (1.., b) if b < 0x80 => {
            rx.value |= u32::from(b) << (7 * (rx.n - 1));
            rx.n += 1;
            let full = if rx.kind == 0xFE { 6 } else { 3 };
            if rx.n < full {
                return;
            }
            rx.n = 0;
            match rx.kind {
                0xFF => TEST_PAD.store(rx.value as u16 & 0x0FFF, Ordering::Relaxed),
                0xFE => SELF_TEST.store(rx.value, Ordering::Relaxed),
                0xFD => CLOCK.store(rx.value + 1, Ordering::Relaxed),
                _ => PROBE.store(rx.value + 1, Ordering::Relaxed),
            }
        }
        _ => rx.n = 0,
    }
}

#[interrupt]
fn USBCTRL_IRQ() {
    cortex_m::interrupt::free(|cs| {
        let mut usb = USB.borrow(cs).borrow_mut();
        let Some(Usb {
            dev,
            port,
            disk,
            rx: frame,
            open,
        }) = usb.as_mut()
        else {
            return;
        };
        if dev.poll(&mut [port, disk]) {
            let mut buf = [0u8; 16];
            while let Ok(n @ 1..) = port.read(&mut buf) {
                for &b in &buf[..n] {
                    rx(frame, b);
                }
            }
        }
        disk.pump();
        if port.line_coding().data_rate() == 1200 {
            hal::reboot::reboot(
                hal::reboot::RebootKind::BootSel {
                    picoboot_disabled: false,
                    msd_disabled: false,
                },
                hal::reboot::RebootArch::Normal,
            );
        }
        // Só com a porta aberta no PC (DTR). Antes disso os bytes parariam nos buffers da porta,
        // que o reset do barramento esvazia: o começo do log se perdia a cada boot.
        let dtr = port.dtr();
        let mut log = LOG.borrow(cs).borrow_mut();
        if dtr && !*open {
            // a porta acabou de abrir: o log sai de novo desde o começo
            log.sent = 0;
        }
        *open = dtr;
        if !dtr {
            return;
        }
        loop {
            let chunk = log.pending();
            if chunk.is_empty() {
                break;
            }
            let Ok(n @ 1..) = port.write(chunk) else {
                break;
            };
            log.sent += n;
        }
    });
}
