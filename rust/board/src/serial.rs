//! Porta serial pela USB da placa (a porta "USB", a mesma da gravação): o log do firmware para o
//! PC, botões de teste vindos do PC e o reinício em BOOTSEL quando o PC põe a porta a 1200 baud
//! (o "toque" do Arduino e do pico-sdk), para gravar de novo sem apertar o botão BOOT.
//!
//! No PC a placa aparece como /dev/ttyACM*:
//!
//!   (stty raw -echo; cat) < /dev/ttyACM0                 lê o log (guardado até abrirem a porta)
//!   stty -F /dev/ttyACM0 1200                            reinicia a placa em BOOTSEL
//!   printf '\377\010\000' > /dev/ttyACM0                 aperta Start (0xFF, 7 bits baixos, 5 altos)
//!
//! Tudo roda na interrupção da USB, no núcleo 0. O resto do firmware só escreve no log e lê os
//! botões, e o núcleo 1 (vídeo) não pode usar nada daqui.

use core::cell::RefCell;
use core::fmt;
use core::sync::atomic::{AtomicU16, Ordering};
use cortex_m::interrupt::Mutex;
use rp235x_hal as hal;
use rp235x_hal::pac::{self, interrupt};
use usb_device::class_prelude::UsbBusAllocator;
use usb_device::prelude::*;
use usbd_serial::SerialPort;

/// o log espera aqui até o PC ler; cheio, o que chega depois é descartado (fica o começo)
const LOG_LEN: usize = 4096;

struct Ring {
    buf: [u8; LOG_LEN],
    head: usize,
    len: usize,
}

struct Usb {
    dev: UsbDevice<'static, hal::usb::UsbBus>,
    port: SerialPort<'static, hal::usb::UsbBus>,
    /// bytes já recebidos do quadro de botões em andamento (0 = esperando o 0xFF)
    rx_n: u8,
    rx_low: u8,
}

static USB: Mutex<RefCell<Option<Usb>>> = Mutex::new(RefCell::new(None));
static LOG: Mutex<RefCell<Ring>> = Mutex::new(RefCell::new(Ring {
    buf: [0; LOG_LEN],
    head: 0,
    len: 0,
}));
/// botões mandados pelo PC, no formato do controle de SNES (`pads::snes`)
static TEST_PAD: AtomicU16 = AtomicU16::new(0);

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
    let strings = StringDescriptors::default()
        .manufacturer("pocketMiSTer")
        .product("pocketMiSTer")
        .serial_number("1");
    // 16c0:27dd é o par de uso livre para portas seriais CDC (o mesmo dos exemplos da rp-hal)
    let Ok(builder) = UsbDeviceBuilder::new(bus, UsbVidPid(0x16c0, 0x27dd)).strings(&[strings])
    else {
        return;
    };
    let Ok(builder) = builder.max_packet_size_0(64) else {
        return;
    };
    let dev = builder.device_class(usbd_serial::USB_CLASS_CDC).build();
    cortex_m::interrupt::free(|cs| {
        *USB.borrow(cs).borrow_mut() = Some(Usb {
            dev,
            port,
            rx_n: 0,
            rx_low: 0,
        });
    });
    // SAFETY: o tratador só usa USB e LOG, que já estão prontos.
    unsafe { cortex_m::peripheral::NVIC::unmask(pac::Interrupt::USBCTRL_IRQ) };
}

/// Botões de teste que o PC mandou por último (0 = nenhum).
pub fn test_pad() -> u16 {
    TEST_PAD.load(Ordering::Relaxed)
}

/// Destino do `log!`.
pub struct Log;

impl fmt::Write for Log {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        cortex_m::interrupt::free(|cs| {
            let mut log = LOG.borrow(cs).borrow_mut();
            for &b in s.as_bytes() {
                if log.len == LOG_LEN {
                    break;
                }
                let at = (log.head + log.len) % LOG_LEN;
                log.buf[at] = b;
                log.len += 1;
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

/// Um byte vindo do PC. Quadro de botões: 0xFF, os 7 bits baixos, os 5 altos (cada um < 0x80).
fn rx(usb_rx_n: &mut u8, low: &mut u8, b: u8) {
    match (*usb_rx_n, b) {
        (_, 0xFF) => *usb_rx_n = 1,
        (1, b) if b < 0x80 => {
            *low = b;
            *usb_rx_n = 2;
        }
        (2, b) if b < 0x80 => {
            TEST_PAD.store(
                u16::from(*low) | (u16::from(b & 0x1F) << 7),
                Ordering::Relaxed,
            );
            *usb_rx_n = 0;
        }
        _ => *usb_rx_n = 0,
    }
}

#[interrupt]
fn USBCTRL_IRQ() {
    cortex_m::interrupt::free(|cs| {
        let mut usb = USB.borrow(cs).borrow_mut();
        let Some(Usb {
            dev,
            port,
            rx_n,
            rx_low,
        }) = usb.as_mut()
        else {
            return;
        };
        if dev.poll(&mut [port]) {
            let mut buf = [0u8; 16];
            while let Ok(n @ 1..) = port.read(&mut buf) {
                for &b in &buf[..n] {
                    rx(rx_n, rx_low, b);
                }
            }
        }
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
        if !port.dtr() {
            return;
        }
        let mut log = LOG.borrow(cs).borrow_mut();
        while log.len > 0 {
            let end = (log.head + log.len).min(LOG_LEN);
            let Ok(n @ 1..) = port.write(&log.buf[log.head..end]) else {
                break;
            };
            log.head = (log.head + n) % LOG_LEN;
            log.len -= n;
        }
    });
}
