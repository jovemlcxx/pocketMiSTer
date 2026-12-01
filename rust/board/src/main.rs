//! Firmware do pocketMiSTer para a Waveshare RP2350-PiZero (RP2350B, 16 MB de flash).
//!
//! - Núcleo 0: menu e emulação (o `nes-core`, o mesmo dos testes do PC).
//! - Núcleo 1: vídeo DVI 640x480 pelo PIO0 (`video.rs`).
//! - Jogos: do cartão SD (`sd.rs`: pasta `nes/` ou a raiz), abertos na PSRAM de 8 MB
//!   (`psram.rs`). Sem cartão, do pacote gravado na flash a 8 MB (`cargo xtask pack`, depois
//!   `picotool load pacote.bin -t bin -o 0x10800000`).
//! - Controles: SNES nos pinos do pico-infonesPlus (`pads.rs`) e um controle USB na porta
//!   PIO-USB (`usbh.rs`), que vale como controle 1.
//! - Porta serial pela USB (`serial.rs`): log, botões de teste e reinício em BOOTSEL.
//!
//! Relógio de 252 MHz (10 x o pixel do 640x480). Ainda sem som (o DVI não leva áudio; HDMI com
//! áudio é passo seguinte). Ver `rust/MAP.md`.
//!
//! A emulação e o vídeo rodam da RAM (seção `.ramtext` do `memory.x`): a flash tem 16 KB de
//! cache e o laço do console tem mais de 120 KB. Com ele na flash eram até 150 mil faltas de
//! cache por quadro, a 0,4 us cada, e o vídeo, que disputava o mesmo cache, atrasava.
#![no_std]
#![no_main]

mod menu;
mod pads;
mod psram;
mod sd;
mod serial;
mod usbh;
mod video;

use core::fmt::Write as _;
use core::ptr::addr_of_mut;
use embedded_hal::digital::{InputPin, OutputPin};
use nes_core::Nes;
use nes_core::nes::LoadError;
use nes_core::ppu::{H, W};
use panic_halt as _;
use rp235x_hal as hal;
use rp235x_hal::Clock as _;
use rp235x_hal::fugit::RateExtU32;
use rp235x_hal::multicore::{Multicore, Stack};
use serial::log;

/// Bloco que a ROM de boot da RP2350 procura para rodar o programa.
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: hal::block::ImageDef = hal::block::ImageDef::secure_exe();

// O cortex-m-rt chama `__pre_init` no começo do boot, antes de iniciar a RAM. Aqui ele copia da
// flash para a RAM o código da seção `.ramtext` (`memory.x`). Em assembly porque nesse ponto
// nenhum `static` existe ainda.
core::arch::global_asm!(
    ".section .text.__pre_init, \"ax\"",
    ".global __pre_init",
    ".type __pre_init, %function",
    ".thumb_func",
    "__pre_init:",
    "    ldr r0, =__sramtext",
    "    ldr r1, =__eramtext",
    "    ldr r2, =__siramtext",
    "0:",
    "    cmp r0, r1",
    "    bhs 1f",
    "    ldm r2!, {{r3}}",
    "    stm r0!, {{r3}}",
    "    b 0b",
    "1:",
    "    bx lr",
    ".pool",
    ".size __pre_init, . - __pre_init",
);

const XTAL_HZ: u32 = 12_000_000;
/// onde o pacote de jogos fica na flash mapeada (8 MB depois do começo)
const PACK_ADDR: usize = 0x1080_0000;
const PACK_MAX: usize = 8 << 20;

/// pilha do núcleo 1 (o tamanho é em palavras: 2048 = 8 KB)
static CORE1_STACK: Stack<2048> = Stack::new();
/// O console mora num `static` e é religado no lugar a cada jogo (`Nes::restart`): tem 110 KB, e
/// montado na pilha não cabe. No menu, a imagem dele (`bus.ppu.fb`) serve de tela.
static mut NES: Nes<'static> = Nes::blank();
static mut GAMES: [sd::Game; sd::MAX_GAMES] = [sd::Game::EMPTY; sd::MAX_GAMES];

type Delay = hal::Timer<hal::timer::CopyableTimer0>;
type Screen = [[u8; W]; H];

unsafe extern "C" {
    /// Fim dos `static` na RAM (símbolo do cortex-m-rt): a pilha desce do topo até aqui. Não
    /// serve o `__sheap`: com o `.end_block` do `memory.x` logo depois, ele cai na flash.
    static mut __euninit: u32;
}

/// marca da pilha nunca usada
const STACK_PAINT: u32 = 0x5AFE_C0DE;
/// quanto o laço principal pode ficar parado antes de a placa reiniciar em BOOTSEL
const RESCUE_MS: u32 = 8000;

/// Rede de segurança: se o laço principal parar (travamento, pânico, falha de barramento), a ROM
/// reinicia a placa em BOOTSEL, pronta para ser regravada pelo cabo, sem o botão. A ROM usa o
/// watchdog para contar o prazo, e [`alive`] o renova.
///
/// shortcut: é o que serve enquanto o firmware é testado na bancada; num console pronto o certo
/// é reiniciar o próprio firmware.
fn arm_rescue() {
    // 2 = reiniciar em BOOTSEL; sem pino de atividade e com as duas interfaces USB ligadas
    let _ = hal::rom_data::reboot(0x0002, RESCUE_MS, 0, 0);
}

/// O laço principal está vivo: renova o prazo de [`arm_rescue`].
fn alive() {
    // SAFETY: só este registrador do watchdog é escrito, e só pelo núcleo 0.
    unsafe {
        (*hal::pac::WATCHDOG::ptr())
            .load()
            .write(|w| w.bits(RESCUE_MS * 1000));
    }
}

/// Zera os contadores do cache da flash (XIP): acessos e acertos.
fn xip_clear() {
    // SAFETY: os dois contadores só são usados aqui e em `xip_misses`, pelo núcleo 0.
    unsafe {
        let xip = &*hal::pac::XIP_CTRL::ptr();
        xip.ctr_acc().write(|w| w.bits(0));
        xip.ctr_hit().write(|w| w.bits(0));
    }
}

/// Acessos à flash desde [`xip_clear`] e quantos deles não estavam no cache. Cada falta é uma
/// leitura na flash, que custa centenas de ciclos; os dois núcleos entram na conta.
fn xip_misses() -> (u32, u32) {
    // SAFETY: como em `xip_clear`.
    let (acc, hit) = unsafe {
        let xip = &*hal::pac::XIP_CTRL::ptr();
        (xip.ctr_acc().read().bits(), xip.ctr_hit().read().bits())
    };
    (acc, acc.saturating_sub(hit))
}

/// Mostra um quadro (espera o apagamento vertical) e avisa que o laço principal está vivo.
fn show(fb: &Screen) {
    video::copy_frame(fb);
    alive();
}

/// Pinta a RAM livre abaixo da pilha, para [`stack_free`] medir até onde ela desceu. A folga é
/// pequena (os `static` ocupam quase tudo), e pilha estourada escreve por cima deles calada.
fn paint_stack() {
    // SAFETY: entre o fim dos `static` e a pilha em uso não há nada (o firmware não tem heap);
    // os 256 bytes abaixo do ponteiro de pilha ficam de fora para o que esta função usa.
    unsafe {
        let mut p = addr_of_mut!(__euninit);
        let end = (cortex_m::register::msp::read() as usize - 256) as *mut u32;
        while p < end {
            p.write_volatile(STACK_PAINT);
            p = p.add(1);
        }
    }
}

/// Bytes da pilha que nunca foram usados desde o boot.
fn stack_free() -> usize {
    // SAFETY: só lê a região pintada por `paint_stack`, que acaba antes da pilha em uso.
    unsafe {
        let start = addr_of_mut!(__euninit) as *const u32;
        let mut p = start;
        while p.read_volatile() == STACK_PAINT {
            p = p.add(1);
        }
        p as usize - start as usize
    }
}

/// Trava com o erro de inicialização (sem tela ainda não há onde mostrar).
fn halt() -> ! {
    loop {
        cortex_m::asm::wfi();
    }
}

#[hal::entry]
fn main() -> ! {
    arm_rescue();
    // SAFETY: abaixo do fim dos `static` não há pilha; com o limite, estourar a pilha vira uma
    // falha na hora (e a rede de segurança acima), em vez de escrever por cima deles calada.
    unsafe { cortex_m::register::msplim::write(addr_of_mut!(__euninit) as u32) };
    paint_stack();
    let Some(mut p) = hal::pac::Peripherals::take() else {
        halt()
    };
    let mut watchdog = hal::Watchdog::new(p.WATCHDOG);
    let Ok(xosc) = hal::xosc::setup_xosc_blocking(p.XOSC, XTAL_HZ.Hz()) else {
        halt()
    };
    watchdog.enable_tick_generation((XTAL_HZ / 1_000_000) as u16);
    let mut clocks = hal::clocks::ClocksManager::new(p.CLOCKS);
    // 12 MHz x 126 = 1512 MHz / 6 = 252 MHz
    let sys = hal::pll::PLLConfig {
        vco_freq: 1512.MHz(),
        refdiv: 1,
        post_div1: 6,
        post_div2: 1,
    };
    let Ok(pll_sys) = hal::pll::setup_pll_blocking(
        p.PLL_SYS,
        xosc.operating_frequency(),
        sys,
        &mut clocks,
        &mut p.RESETS,
    ) else {
        halt()
    };
    let Ok(pll_usb) = hal::pll::setup_pll_blocking(
        p.PLL_USB,
        xosc.operating_frequency(),
        hal::pll::common_configs::PLL_USB_48MHZ,
        &mut clocks,
        &mut p.RESETS,
    ) else {
        halt()
    };
    if clocks.init_default(&xosc, &pll_sys, &pll_usb).is_err() {
        halt()
    }
    let mut timer = hal::Timer::new_timer0(p.TIMER0, &mut p.RESETS, &clocks);
    let peri_hz = clocks.peripheral_clock.freq().to_Hz();
    let sys_hz = clocks.system_clock.freq().to_Hz();
    // antes do núcleo 1 ligar, que mexe no mesmo registrador de reset
    sd::unreset(&p.RESETS);
    usbh::unreset(&p.RESETS);
    serial::init(p.USB, p.USB_DPRAM, clocks.usb_clock, &mut p.RESETS);
    let mut sio = hal::Sio::new(p.SIO);
    let pins = hal::gpio::Pins::new(p.IO_BANK0, p.PADS_BANK0, sio.gpio_bank0, &mut p.RESETS);

    let mut pad1 = pads::Pad {
        clock: pins.gpio5.into_push_pull_output(),
        latch: pins.gpio9.into_push_pull_output(),
        data: pins.gpio6.into_pull_up_input(),
    };
    let mut pad2 = pads::Pad {
        clock: pins.gpio10.into_push_pull_output(),
        latch: pins.gpio11.into_push_pull_output(),
        data: pins.gpio12.into_pull_up_input(),
    };

    // antes do núcleo 1 ligar: a conversa com a PSRAM tira a flash do mapa de memória
    let psram_len = psram::init(sys_hz);

    // núcleo 1: vídeo
    let mut mc = Multicore::new(&mut p.PSM, &mut p.PPB, &mut sio.fifo);
    let cores = mc.cores();
    if let Some(stack) = CORE1_STACK.take() {
        let _ = cores[1].spawn(stack, || video::run());
    }
    usbh::init(sys_hz);
    log!(
        "pocketMiSTer {}: {} bytes de pilha livres",
        env!("CARGO_PKG_VERSION"),
        stack_free()
    );

    alive();
    let card = sd::Card::open(peri_hz, timer);
    alive();
    // SAFETY: GAMES só é usado pelo núcleo 0, aqui.
    let games = unsafe { &*addr_of_mut!(GAMES) };
    let on_card = card.as_ref().map_or(0, |c| {
        // SAFETY: como acima; a lista é preenchida uma vez, antes de qualquer leitura.
        c.list(unsafe { &mut *addr_of_mut!(GAMES) })
    });
    log!("sd: {} jogos", on_card);

    // SAFETY: a região do pacote é flash mapeada (XIP), só de leitura, e fica mapeada sempre.
    let flash: &'static [u8] =
        unsafe { core::slice::from_raw_parts(PACK_ADDR as *const u8, PACK_MAX) };
    let pack = nes_core::pack::total_len(flash).map_or(&flash[..0], |n| &flash[..n.min(PACK_MAX)]);

    // a lista do menu: o cartão, se tiver jogos; senão o pacote da flash
    let mut names: [&str; sd::MAX_GAMES] = [""; sd::MAX_GAMES];
    let (source, n) = if on_card > 0 {
        for (slot, game) in names.iter_mut().zip(&games[..on_card]) {
            *slot = game.name();
        }
        ("jogos do cartao SD", on_card)
    } else {
        let n = nes_core::pack::count(pack).unwrap_or(0).min(names.len());
        for (k, slot) in names.iter_mut().enumerate().take(n) {
            *slot = nes_core::pack::entry(pack, k).map_or("?", |e| e.0);
        }
        ("jogos da flash", n)
    };

    loop {
        // SAFETY: NES só é usado pelo núcleo 0, neste laço.
        let nes = unsafe { &mut *addr_of_mut!(NES) };
        let fb = &mut nes.bus.ppu.fb;
        let i = choose(fb, source, &names[..n], &mut pad1, &mut timer);
        let rom: &'static [u8] = match &card {
            Some(card) if on_card > 0 => {
                if psram_len == 0 {
                    notice(
                        fb,
                        &[
                            names[i],
                            "sem a PSRAM so abrem os",
                            "jogos gravados na flash",
                        ],
                        &mut pad1,
                        &mut timer,
                    );
                    continue;
                }
                menu::message(fb, &["abrindo", names[i]]);
                show(fb);
                // SAFETY: a PSRAM só é usada aqui, pelo núcleo 0, e o console soltou o jogo
                // anterior (`eject`) antes de voltar ao menu: nada mais aponta para ela.
                let buf = unsafe { psram::memory(psram_len) };
                match card.load(&games[i], buf) {
                    Ok(len) => &buf[..len],
                    Err(e) => {
                        log!("sd: {} nao abriu ({:?})", names[i], e);
                        let why = match e {
                            sd::LoadError::TooBig => "jogo maior que a PSRAM",
                            sd::LoadError::Card => "erro de leitura no cartao",
                        };
                        notice(fb, &[names[i], why], &mut pad1, &mut timer);
                        continue;
                    }
                }
            }
            _ => match nes_core::pack::entry(pack, i) {
                Some((_, rom)) => rom,
                None => continue,
            },
        };
        match nes.restart(rom) {
            Ok(()) => {
                log!("jogo: {} ({} bytes)", names[i], rom.len());
                play(nes, &mut pad1, &mut pad2, &mut timer);
                nes.eject();
            }
            Err(e) => {
                log!("jogo: {} nao serve ({:?})", names[i], e);
                let mut why = menu::Line::new();
                let _ = match e {
                    LoadError::NotInes => write!(why, "nao e uma ROM de NES"),
                    LoadError::Truncated => write!(why, "arquivo incompleto"),
                    LoadError::Mapper(id) => write!(why, "mapper {id} ainda nao suportado"),
                };
                notice(
                    &mut nes.bus.ppu.fb,
                    &[names[i], why.as_str()],
                    &mut pad1,
                    &mut timer,
                );
            }
        }
    }
}

/// Controle 1 no formato do SNES: o do conector, o da porta USB e os botões de teste da porta
/// serial, somados.
fn read_pad1(
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) -> u16 {
    pad.read(timer) | usbh::pad() | serial::test_pad()
}

/// Mostra um aviso por uns 4 segundos, ou até apertarem um botão.
fn notice(
    fb: &mut Screen,
    lines: &[&str],
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) {
    menu::message(fb, lines);
    let mut prev = u16::MAX;
    for _ in 0..240 {
        show(fb);
        let s = read_pad1(pad, timer);
        if s & !prev != 0 {
            break;
        }
        prev = s;
    }
}

/// Menu até o jogador escolher; devolve o índice do jogo em `names`.
fn choose(
    fb: &mut Screen,
    source: &str,
    names: &[&str],
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) -> usize {
    let n = names.len();
    if n == 0 {
        menu::message(
            fb,
            &[
                "nenhum jogo encontrado",
                "cartao SD (FAT32): ponha os",
                ".nes na pasta nes/ ou na raiz",
                "sem cartao: cargo xtask pack",
            ],
        );
        loop {
            show(fb);
            // sem jogos não há o que escolher, mas um controle ligado ainda é reconhecido
            let _ = usbh::pad();
        }
    }
    let (mut sel, mut top, mut prev, mut hold) = (0usize, 0usize, u16::MAX, 0u32);
    loop {
        let s = read_pad1(pad, timer);
        let fresh = s & !prev;
        // segurar repete a cada 6 quadros, depois de 20
        hold = if s & (pads::snes::UP | pads::snes::DOWN) != 0 && s == prev {
            hold + 1
        } else {
            0
        };
        let moving = fresh | if hold > 20 && hold % 6 == 0 { s } else { 0 };
        if moving & pads::snes::DOWN != 0 && sel + 1 < n {
            sel += 1;
        }
        if moving & pads::snes::UP != 0 && sel > 0 {
            sel -= 1;
        }
        if fresh & (pads::snes::A | pads::snes::START) != 0 {
            return sel;
        }
        if sel < top {
            top = sel;
        } else if sel >= top + menu::LIST_ROWS {
            top = sel + 1 - menu::LIST_ROWS;
        }
        prev = s;
        menu::draw(fb, source, names, sel, top);
        show(fb);
    }
}

/// Roda o jogo até Select + Start ficarem apertados por 1 s no controle 1.
fn play(
    nes: &mut Nes<'static>,
    pad1: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    pad2: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) {
    let mut exit_hold = 0;
    let combo = pads::snes::SELECT | pads::snes::START;
    // `busy`: microssegundos gastos só na emulação (sem a espera pelo vídeo), para o log
    let (mut frames, mut since, mut busy) = (0u32, timer.get_counter(), 0u64);
    // acessos à flash e faltas no cache dela durante a emulação, somados
    let (mut fetches, mut misses) = (0u64, 0u64);
    // o que foi entregue ao jogo da última vez, para o log só contar as mudanças
    let mut last_pad = [0u8; 2];
    loop {
        let (s1, s2) = pads::read_both(pad1, pad2, timer);
        // controle 1: o do conector, o da porta USB e os botões de teste da porta serial
        let s1 = s1 | usbh::pad() | serial::test_pad();
        exit_hold = if s1 & combo == combo {
            exit_hold + 1
        } else {
            0
        };
        if exit_hold > 60 {
            return;
        }
        nes.bus.pad = [pads::to_nes(s1), pads::to_nes(s2)];
        if nes.bus.pad != last_pad {
            last_pad = nes.bus.pad;
            log!("pad: {:02x} {:02x}", last_pad[0], last_pad[1]);
        }
        let started = timer.get_counter();
        xip_clear();
        nes.run_frame();
        // sem saída de som ainda: as amostras são descartadas para o buffer não encher
        let _ = nes.take_samples(&mut []);
        let (acc, miss) = xip_misses();
        busy += (timer.get_counter() - started).to_micros();
        fetches += u64::from(acc);
        misses += u64::from(miss);
        show(&nes.bus.ppu.fb);
        frames += 1;
        if frames == 300 {
            let now = timer.get_counter();
            let us = (now - since).to_micros().max(1);
            log!(
                "jogo: {} quadros/s, {} us de emulacao por quadro, pilha livre {} bytes",
                300_000_000 / us,
                busy / 300,
                stack_free()
            );
            log!(
                "jogo: por quadro, {} acessos a flash e {} faltas no cache dela",
                fetches / 300,
                misses / 300
            );
            (frames, since, busy) = (0, now, 0);
            (fetches, misses) = (0, 0);
        }
    }
}
