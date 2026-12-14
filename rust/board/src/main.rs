//! Firmware do pocketMiSTer para a Waveshare RP2350-PiZero (RP2350B, 16 MB de flash).
//!
//! - Núcleo 0: o frontend no estilo do menu do MiSTer (`interface::menu`: sistemas, lista de
//!   jogos, favoritos, recentes, ajustes e o menu dentro do jogo) e a emulação (o `nes-core`, o
//!   mesmo dos testes do PC).
//! - Núcleo 1: vídeo DVI 640x480 pelo PIO0 (`video.rs`): a tela de 320x240 do frontend, dobrada.
//! - Jogos: do cartão SD (`sd.rs`: pasta `nes/` ou a raiz), abertos na PSRAM de 8 MB
//!   (`psram.rs`). Sem cartão, do pacote gravado na flash a 8 MB (`cargo xtask pack`, depois
//!   `picotool load pacote.bin -t bin -o 0x10800000`).
//! - Controles: SNES nos pinos do pico-infonesPlus (`pads.rs`) e um controle USB na porta
//!   PIO-USB (`usbh.rs`), que vale como controle 1.
//! - Porta serial pela USB (`serial.rs`): log, botões de teste, reinício em BOOTSEL, o autoteste
//!   com todos os jogos do cartão (`selftest.rs`, pedido por `cargo xtask board`) e a captura do
//!   sinal de vídeo (`probe.rs`, pedida por `cargo xtask signal`).
//!
//! O relógio e a tensão são os do `clock.rs`. O som sai pelo HDMI nos dois relógios
//! (`video.rs`). Ver `rust/MAP.md`.
//!
//! A emulação e o vídeo rodam da RAM (seção `.ramtext` do `memory.x`): a flash tem 16 KB de
//! cache e o laço do console tem mais de 120 KB. Com ele na flash eram até 150 mil faltas de
//! cache por quadro, a 0,4 us cada, e o vídeo, que disputava o mesmo cache, atrasava.
#![no_std]
#![no_main]

mod clock;
mod crash;
mod pads;
mod probe;
mod psram;
mod sd;
mod selftest;
mod serial;
mod usbh;
mod video;

use core::ops::Range;
use core::ptr::addr_of_mut;
use embedded_hal::delay::DelayNs;
use embedded_hal::digital::{InputPin, OutputPin};
use interface::canvas::{Button, Canvas, HEIGHT, WIDTH};
use interface::catalog::{self, Item, Kind, System, Warning};
use interface::menu::{GameAction, GameMenu, Menu, button};
use interface::screens;
use interface::sound::Cue;
use interface::video::Monitor;
use nes_core::nes::LoadError;
use nes_core::{Nes, trial};
use rp235x_hal as hal;
use rp235x_hal::Clock as _;
use rp235x_hal::fugit::RateExtU32;
use rp235x_hal::multicore::{Multicore, StackAllocation};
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
/// a versão, no canto da tela inicial
const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));

/// pilha do núcleo 1, em palavras: 8 KB
/// A pilha do núcleo 1: os bancos SRAM4 e SRAM5, de 4 KB cada, fora da RAM principal e sem outro
/// uso (`memory.x`). Assim ela não sai da folga da pilha do núcleo 0.
const CORE1_STACK: core::ops::Range<usize> = 0x2008_0000..0x2008_2000;
/// O console mora num `static` e é religado no lugar a cada jogo (`Nes::restart`): tem 110 KB, e
/// montado na pilha não cabe.
static mut NES: Nes<'static> = Nes::blank();
static mut GAMES: [sd::Game; sd::MAX_GAMES] = [sd::Game::EMPTY; sd::MAX_GAMES];
/// A tela do frontend (77 KB), desenhada aqui e copiada para o vídeo no apagamento
/// (`video::show_canvas`).
static mut CANVAS: Canvas = Canvas {
    px: [[0; WIDTH]; HEIGHT],
    palette: [[0; 3]; 256],
};

type Delay = hal::Timer<hal::timer::CopyableTimer0>;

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
/// reinicia a placa em BOOTSEL, pronta para ser regravada pelo cabo, sem o botão. Se o relógio é
/// um pedido para este boot só (`clock::restart_in`), ela reinicia no normal. A ROM usa o
/// watchdog para contar o prazo, e [`alive`] o renova.
///
/// shortcut: é o que serve enquanto o firmware é testado na bancada; num console pronto o certo
/// é reiniciar o próprio firmware.
fn arm_rescue() {
    // 0 = reinício comum; 2 = BOOTSEL, sem pino de atividade e com as duas interfaces USB ligadas
    let kind = if clock::testing() { 0 } else { 2 };
    let _ = hal::rom_data::reboot(kind, RESCUE_MS, 0, 0);
}

/// Passa o som do quadro para o vídeo, sem o nível contínuo (a APU sai só com valores positivos):
/// um passa-altas de um polo, perto de 30 Hz.
fn send_sound(nes: &mut Nes, dc: &mut (i32, i32)) {
    let mut samples = [0i16; 768];
    let n = nes.take_samples(&mut samples);
    for s in &mut samples[..n] {
        let x = i32::from(*s);
        dc.1 = x - dc.0 + dc.1 - dc.1 / 256;
        dc.0 = x;
        *s = dc.1.clamp(-32768, 32767) as i16;
    }
    video::push_sound(&samples[..n]);
}

/// Põe o toque de um botão do frontend na fila do som.
fn play_cue(cue: Option<Cue>) {
    let Some(cue) = cue else {
        return;
    };
    let mut chunk = [0i16; 128];
    for start in (0..cue.samples()).step_by(chunk.len()) {
        for (k, s) in chunk.iter_mut().enumerate() {
            *s = cue.sample(start + k);
        }
        video::push_sound(&chunk);
    }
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

/// Mostra a tela do frontend (espera o apagamento vertical) e avisa que o laço principal está
/// vivo.
fn show(t: &Canvas) {
    video::show_canvas(t);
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

/// Bytes da pilha do núcleo 1 que nunca foram usados desde o boot (ela nasce zerada).
fn core1_stack_free() -> usize {
    // SAFETY: só lê dentro da pilha.
    let unused = |&at: &usize| unsafe { (at as *const u32).read_volatile() } == 0;
    CORE1_STACK.step_by(4).take_while(unused).count() * 4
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
    let boot = clock::choose();
    clock::prepare(boot.mode, boot.millivolts);
    let Ok(pll_sys) = hal::pll::setup_pll_blocking(
        p.PLL_SYS,
        xosc.operating_frequency(),
        boot.mode.pll(),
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
    // o SPI do cartão sai do PLL da USB: 24 MHz, qualquer que seja o relógio do sistema
    if clocks
        .peripheral_clock
        .configure_clock(&pll_usb, pll_usb.operating_frequency())
        .is_err()
    {
        halt()
    }
    let peri_hz = clocks.peripheral_clock.freq().to_Hz();
    let sys_hz = clocks.system_clock.freq().to_Hz();
    let flash_tuning = clock::tune_flash(sys_hz);
    let mut timer = hal::Timer::new_timer0(p.TIMER0, &mut p.RESETS, &clocks);
    // antes do núcleo 1 ligar, que mexe no mesmo registrador de reset
    sd::unreset(&p.RESETS);
    usbh::unreset(&p.RESETS);
    clock::init_temperature(&p.RESETS);
    serial::init(p.USB, p.USB_DPRAM, clocks.usb_clock, &mut p.RESETS);
    clock::report(sys_hz, boot.millivolts, &flash_tuning);
    crash::report();
    let mut sio = hal::Sio::new(p.SIO);
    let pins = hal::gpio::Pins::new(p.IO_BANK0, p.PADS_BANK0, sio.gpio_bank0, &mut p.RESETS);

    let mut pad1 = pads::Pad {
        clock: pins.gpio11.into_push_pull_output(),
        latch: pins.gpio10.into_push_pull_output(),
        data: pins.gpio9.into_pull_up_input(),
    };
    let mut pad2 = pads::Pad {
        clock: pins.gpio15.into_push_pull_output(),
        latch: pins.gpio12.into_push_pull_output(),
        data: pins.gpio6.into_pull_up_input(),
    };

    // antes do núcleo 1 ligar: a conversa com a PSRAM tira a flash do mapa de memória
    let psram_len = psram::init(sys_hz);

    // núcleo 1: vídeo
    let mut mc = Multicore::new(&mut p.PSM, &mut p.PPB, &mut sio.fifo);
    let cores = mc.cores();
    // SAFETY: a região é só desta pilha, alinhada e para sempre; o núcleo 1 ainda não começou. Ela
    // é zerada para `core1_stack_free` saber o que nunca foi usado.
    let stack = unsafe {
        core::ptr::write_bytes(CORE1_STACK.start as *mut u8, 0, CORE1_STACK.len());
        StackAllocation::from_raw_parts(CORE1_STACK.start as *mut _, CORE1_STACK.end as *mut _)
    };
    video::set_mode(sys_hz);
    let _ = cores[1].spawn(stack, move || {
        // SAFETY: o começo da pilha deste núcleo. Passar dele vira uma falha, em vez de escrever
        // calado em outro lugar (a do núcleo 0 é com a cortex-m-rt).
        unsafe { cortex_m::register::msplim::write(CORE1_STACK.start as u32) };
        video::run(sys_hz)
    });
    // ele também desenha as linhas do NES (`video::draw_line`)
    // SAFETY: NES só é usado pelo núcleo 0, e a fila está vazia.
    unsafe { (*addr_of_mut!(NES)).bus.ppu.queue.shared = true };
    usbh::init(sys_hz);
    log!(
        "pocketMiSTer {}: {} bytes de pilha livres",
        env!("CARGO_PKG_VERSION"),
        stack_free()
    );

    // SAFETY: CANVAS só é usado pelo núcleo 0, a partir daqui.
    let canvas = unsafe { &mut *addr_of_mut!(CANVAS) };
    canvas.palette = interface::theme::default_palette();
    let mut ui = Menu::default();
    // shortcut: sem CONFIG.INI a placa liga em 21:9, o monitor do usuário; tirar quando houver outro usuário
    ui.monitor = Monitor::Ultrawide;
    ui.overclock = boot.overclock;
    video::set_picture(&ui);
    let tx = ui.lang.texts();
    screens::message(
        canvas,
        &ui.style,
        "pocketMiSTer",
        tx.systems,
        &[tx.reading_card],
        &[],
    );
    show(canvas);

    let card = sd::Card::open(peri_hz, timer);
    alive();
    let on_card = card.as_ref().map_or(0, |c| {
        // SAFETY: GAMES só é usado pelo núcleo 0, aqui; é preenchida uma vez, antes de ser lida.
        c.list(unsafe { &mut *addr_of_mut!(GAMES) })
    });
    // SAFETY: como acima; daqui em diante só é lida.
    let games = unsafe { &*addr_of_mut!(GAMES) };
    log!("sd: {} jogos", on_card);

    // SAFETY: a região do pacote é flash mapeada (XIP), só de leitura, e fica mapeada sempre.
    let flash: &'static [u8] =
        unsafe { core::slice::from_raw_parts(PACK_ADDR as *const u8, PACK_MAX) };
    let pack = nes_core::pack::total_len(flash).map_or(&flash[..0], |n| &flash[..n.min(PACK_MAX)]);

    // Os jogos do cartão, se tiver; senão os do pacote da flash. `names` fica na ordem de onde
    // vieram; a lista do frontend sai ordenada e guarda os mesmos `&str`.
    let mut names: [&str; sd::MAX_GAMES] = [""; sd::MAX_GAMES];
    let mut sizes = [0u32; sd::MAX_GAMES];
    let n = if on_card > 0 {
        for ((name, size), game) in names.iter_mut().zip(&mut sizes).zip(&games[..on_card]) {
            *name = game.name();
            *size = game.size;
        }
        on_card
    } else {
        let n = nes_core::pack::count(pack).unwrap_or(0).min(names.len());
        for (k, (name, size)) in names.iter_mut().zip(&mut sizes).enumerate().take(n) {
            if let Some((e, rom)) = nes_core::pack::entry(pack, k) {
                *name = e;
                *size = rom.len() as u32;
            }
        }
        n
    };
    let mut list = [Item {
        name: "",
        tipo: Kind::Folder,
    }; sd::MAX_GAMES];
    for (item, (&name, &size)) in list.iter_mut().zip(names.iter().zip(&sizes)).take(n) {
        *item = Item {
            name,
            tipo: Kind::Game {
                size,
                warning: None,
            },
        };
    }
    catalog::sort_items(System::Nes, &mut list[..n]);
    let list = &list[..n];

    // o que passou por um reinício vale só sem o cartão: o que está nele é mais novo
    if let Some(settings) = boot.settings {
        ui.unpack(settings);
    }
    // os ajustes, favoritos e recentes do cartão
    let mut store = Store {
        card: card.as_ref(),
    };
    if let Some(c) = store.card {
        let buf = canvas.px.as_flattened_mut();
        match c.read(CONFIG, buf) {
            Ok(Some(len)) => {
                ui.load(core::str::from_utf8(&buf[..len]).unwrap_or(""), list);
                log!("ajustes: lidos do cartao ({} bytes)", len);
            }
            Ok(None) => log!("ajustes: o cartao ainda nao tem"),
            Err(_) => {
                // gravar agora apagaria o que está lá
                log!("ajustes: nao deu para ler; nada sera gravado");
                store.card = None;
            }
        }
    }
    // O cartão diz em que relógio ligar. Depois de um reinício pedido vale o relógio em que ela
    // voltou; Select seguro ao ligar deixa a placa no normal, se um dia o overclock não subir.
    if boot.settings.is_none()
        && ui.overclock
        && read_pad1(&mut pad1, &mut timer) & pads::snes::SELECT == 0
    {
        log!("relogio: overclock ligado nos ajustes, reiniciando nele");
        serial::flush();
        clock::restart_in(clock::OVERCLOCK, 0, ui.pack());
    }
    ui.overclock = boot.overclock;
    video::set_picture(&ui);

    loop {
        // SAFETY: NES só é usado pelo núcleo 0, neste laço.
        let nes = unsafe { &mut *addr_of_mut!(NES) };
        let k = match choose(
            canvas,
            &mut ui,
            list,
            &store,
            boot.overclock,
            &mut pad1,
            &mut timer,
        ) {
            Choice::Game(k) => k,
            Choice::SelfTest(range, minutes) => {
                match &card {
                    Some(card) if on_card > 0 && psram_len > 0 => selftest::run(
                        nes,
                        card,
                        psram_len,
                        &games[..on_card],
                        (range, trial::FRAMES + minutes * trial::MINUTE),
                        |t| {
                            let wired = pads::read_both(&mut pad1, &mut pad2, t).0;
                            (wired | usbh::pad() | serial::test_pad()) & QUIT == QUIT
                        },
                        &mut timer,
                    ),
                    _ => log!("autoteste: precisa do cartao e da PSRAM"),
                }
                continue;
            }
        };
        // de volta à origem pelo nome: o item da lista é o mesmo `&str` de `names`
        let Some(i) = names[..n]
            .iter()
            .position(|s| core::ptr::eq(*s, list[k].name))
        else {
            continue;
        };
        let title = catalog::display_name(System::Nes, names[i], true);
        let tx = ui.lang.texts();
        let rom: &'static [u8] = match &card {
            Some(card) if on_card > 0 => {
                if psram_len == 0 {
                    notice(canvas, &ui, title, &[tx.no_psram], &mut pad1, &mut timer);
                    continue;
                }
                // a cópia para o cartão não terminou (cartão tirado antes de o PC gravar tudo):
                // o arquivo existe, com tamanho 0 e sem dados
                if games[i].size == 0 {
                    log!("sd: {} esta vazio no cartao", names[i]);
                    notice(canvas, &ui, title, &[tx.empty_file], &mut pad1, &mut timer);
                    continue;
                }
                screens::message(canvas, &ui.style, title, tx.games, &[tx.opening], &[]);
                show(canvas);
                // SAFETY: a PSRAM só é usada aqui, pelo núcleo 0, e o console soltou o jogo
                // anterior (`eject`) antes de voltar ao menu: nada mais aponta para ela.
                let buf = unsafe { psram::memory(psram_len) };
                match card.load(&games[i], buf) {
                    Ok(len) => &buf[..len],
                    Err(e) => {
                        log!("sd: {} nao abriu ({:?})", names[i], e);
                        let why = match e {
                            sd::LoadError::TooBig => tx.too_big,
                            sd::LoadError::Card => tx.card_error,
                        };
                        notice(canvas, &ui, title, &[why], &mut pad1, &mut timer);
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
                ui.played(k);
                store.settings(&mut ui, list, canvas);
                let mut battery = Battery::load(&store, nes, rom, canvas);
                play(
                    nes,
                    canvas,
                    &mut ui,
                    list,
                    &store,
                    &mut battery,
                    title,
                    &mut pad1,
                    &mut pad2,
                    &mut timer,
                );
                nes.eject();
            }
            Err(e) => {
                log!("jogo: {} nao serve ({:?})", names[i], e);
                let w = match e {
                    LoadError::Mapper(id) => Warning::Mapper(id),
                    _ => Warning::Invalid,
                };
                let mut buf = [0u8; 48];
                let why = screens::warning_text(System::Nes, w, tx, &mut buf);
                notice(canvas, &ui, title, &[why], &mut pad1, &mut timer);
            }
        }
    }
}

/// o arquivo dos ajustes, favoritos e recentes, na pasta da placa no cartão
const CONFIG: &str = "CONFIG.INI";

/// Onde as coisas são gravadas. Sem cartão (ou com um arquivo que não deu para ler) não grava.
struct Store<'a> {
    card: Option<&'a sd::Card<Delay>>,
}

impl Store<'_> {
    /// Grava os ajustes, favoritos e recentes, se algum mudou. A tela do frontend serve de
    /// rascunho: quem chama a redesenha depois.
    fn settings(&self, ui: &mut Menu, list: &[Item], canvas: &mut Canvas) {
        let changed = ui.take_dirty();
        let Some(card) = self.card.filter(|_| changed) else {
            return;
        };
        let mut text = Text {
            buf: canvas.px.as_flattened_mut(),
            len: 0,
        };
        let ok =
            ui.save(list, &mut text).is_ok() && card.write(CONFIG, &text.buf[..text.len], false);
        log!(
            "ajustes: {} ({} bytes)",
            if ok { "gravados" } else { "nao gravaram" },
            text.len
        );
    }
}

/// Texto formatado num buffer emprestado.
struct Text<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl core::fmt::Write for Text<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len + s.len();
        let to = self.buf.get_mut(self.len..end).ok_or(core::fmt::Error)?;
        to.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// O save de um jogo com bateria: a RAM do cartucho num arquivo com o nome tirado da ROM.
struct Battery {
    /// `None`: o jogo não tem bateria, não há cartão ou o save não deu para ler
    name: Option<[u8; 12]>,
    /// a soma da RAM que está no cartão, e a vista na última conferida
    saved: u32,
    seen: u32,
}

impl Battery {
    fn load(store: &Store, nes: &mut Nes<'static>, rom: &[u8], canvas: &mut Canvas) -> Self {
        let mut battery = Battery {
            name: None,
            saved: 0,
            seen: 0,
        };
        let Some(card) = store.card.filter(|_| nes.battery) else {
            return battery;
        };
        let mut name = Text {
            buf: &mut [0; 12],
            len: 0,
        };
        let id = trial::digest(trial::DIGEST, rom);
        if core::fmt::Write::write_fmt(&mut name, format_args!("{id:08X}.SAV")).is_err() {
            return battery;
        }
        let mut file = [0; 12];
        file.copy_from_slice(name.buf);
        let name = core::str::from_utf8(&file).unwrap_or("");
        let buf = canvas.px.as_flattened_mut();
        match card.read(name, buf) {
            Ok(Some(len)) if len == nes.bus.prg_ram.len() => {
                nes.bus.prg_ram.copy_from_slice(&buf[..len]);
                log!("save: {} lido", name);
            }
            Ok(None) => log!("save: {} ainda nao existe", name),
            _ => {
                log!("save: {} nao serve; nada sera gravado", name);
                return battery;
            }
        }
        battery.name = Some(file);
        battery.saved = trial::digest(trial::DIGEST, &nes.bus.prg_ram);
        battery.seen = battery.saved;
        battery
    }

    /// Grava se a RAM mudou. Com `settled` espera ela ficar igual de uma chamada para a outra: um
    /// jogo que usa essa RAM o tempo todo não pode travar a cada segundo para gravar.
    fn save(&mut self, store: &Store, nes: &Nes<'static>, settled: bool) {
        let (Some(card), Some(file)) = (store.card, self.name) else {
            return;
        };
        let now = trial::digest(trial::DIGEST, &nes.bus.prg_ram);
        let steady = now == self.seen;
        self.seen = now;
        if now == self.saved || settled && !steady {
            return;
        }
        let name = core::str::from_utf8(&file).unwrap_or("");
        if card.write(name, &nes.bus.prg_ram, true) {
            self.saved = now;
            log!("save: {} gravado", name);
        } else {
            log!("save: {} nao gravou", name);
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

/// Mostra um aviso até apertarem um botão (ou uns 4 segundos).
fn notice(
    canvas: &mut Canvas,
    ui: &Menu,
    title: &str,
    lines: &[&str],
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) {
    let tx = ui.lang.texts();
    screens::message(
        canvas,
        &ui.style,
        title,
        tx.games,
        lines,
        &[(&[Button::A], tx.ok)],
    );
    let mut prev = u16::MAX;
    for _ in 0..240 {
        show(canvas);
        let s = read_pad1(pad, timer);
        if s & !prev != 0 {
            break;
        }
        prev = s;
    }
}

/// Avisa que a placa vai reiniciar para trocar de relógio e espera a resposta: A confirma.
fn confirm_restart(
    canvas: &mut Canvas,
    ui: &Menu,
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) -> bool {
    screens::restart(canvas, &ui.style, ui.lang.texts());
    // o botão que trocou o ajuste ainda está seguro
    let mut prev = u16::MAX;
    loop {
        show(canvas);
        let held = read_pad1(pad, timer);
        let pressed = held & !prev;
        if pressed & (button::A | button::B) != 0 {
            return pressed & button::A != 0;
        }
        prev = held;
    }
}

/// botões que abrem o menu dentro do jogo
const QUIT: u16 = pads::snes::SELECT | pads::snes::START;

/// O que fazer ao sair do frontend.
enum Choice {
    /// abrir o jogo desta posição da lista
    Game(usize),
    /// o PC pediu o autoteste, com estes jogos do cartão e tantos minutos a mais de cada um
    SelfTest(Range<usize>, u32),
}

/// O frontend até escolherem um jogo ou o PC pedir o autoteste. `overclock` diz em que relógio a
/// placa está; se o ajuste do menu passar a outro, ela reinicia nele.
fn choose(
    canvas: &mut Canvas,
    ui: &mut Menu,
    list: &[Item],
    store: &Store,
    overclock: bool,
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) -> Choice {
    ui.ignore_held();
    loop {
        let chosen = ui.input(read_pad1(pad, timer), list);
        play_cue(ui.take_cue());
        if let Some(k) = chosen {
            return Choice::Game(k);
        }
        // antes de gravar: o overclock só vai para o cartão se confirmarem o reinício
        if ui.overclock != overclock {
            if confirm_restart(canvas, ui, pad, timer) {
                store.settings(ui, list, canvas);
                let index = if ui.overclock { clock::OVERCLOCK } else { 0 };
                clock::restart_in(index, 0, ui.pack());
            }
            ui.overclock = overclock;
            ui.ignore_held();
        }
        store.settings(ui, list, canvas);
        if let Some((range, minutes)) = serial::take_self_test() {
            return Choice::SelfTest(range, minutes);
        }
        if let Some((index, millivolts)) = serial::take_clock() {
            clock::restart_in(index, millivolts, ui.pack());
        }
        if let Some(line) = serial::take_probe() {
            // a tela é redesenhada inteira logo abaixo: até lá a memória dela serve para a captura
            probe::run(line, canvas.px.as_flattened_mut());
        }
        video::set_picture(ui);
        ui.draw(canvas, list, VERSION);
        show(canvas);
    }
}

/// Roda o jogo até escolherem "Voltar ao menu" no menu do jogo (Select + Start no controle 1).
#[expect(
    clippy::too_many_arguments,
    reason = "o console, a tela, os ajustes e os controles do laco do jogo"
)]
fn play(
    nes: &mut Nes<'static>,
    canvas: &mut Canvas,
    ui: &mut Menu,
    list: &[Item],
    store: &Store,
    battery: &mut Battery,
    title: &str,
    pad1: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    pad2: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) {
    // botões que já estavam seguros (o A que abriu o jogo, o que fechou o menu) só chegam ao
    // jogo depois de soltos
    // o filtro que tira o nível contínuo do som: a última entrada e a última saída
    let mut dc = (0, 0);
    let mut held_before = u16::MAX;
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
        held_before &= s1;
        let s1 = s1 & !held_before;
        if s1 & QUIT == QUIT {
            // desligar a placa com o menu aberto não perde o save
            battery.save(store, nes, false);
            let action = game_menu(nes, canvas, ui, title, pad1, timer);
            store.settings(ui, list, canvas);
            match action {
                GameAction::Resume | GameAction::Scanlines => {}
                GameAction::Reset => nes.reset(),
                GameAction::Quit => return,
            }
            held_before = u16::MAX;
            (frames, since, busy) = (0, timer.get_counter(), 0);
            (fetches, misses) = (0, 0);
            continue;
        }
        // O PC quer ver a tela (`cargo xtask signal`): o jogo para enquanto ele pede as linhas. A
        // tela do frontend está sem uso, e serve para a captura.
        while let Some(line) = serial::take_probe() {
            probe::run(line, canvas.px.as_flattened_mut());
            timer.delay_ms(50);
        }
        nes.bus.pad = [pads::to_nes(s1), pads::to_nes(s2)];
        if nes.bus.pad != last_pad {
            last_pad = nes.bus.pad;
            log!("pad: {:02x} {:02x}", last_pad[0], last_pad[1]);
        }
        let started = timer.get_counter();
        xip_clear();
        // 735 amostras por quadro de 29780,5 ciclos: um quadro do NES para cada um do vídeo
        let (cycles, samples) = video::sample_period();
        nes.set_sample_period(cycles, samples);
        nes.bus.ppu.queue.shared = video::core1_draws();
        nes.run_frame();
        send_sound(nes, &mut dc);
        let (acc, miss) = xip_misses();
        busy += (timer.get_counter() - started).to_micros();
        fetches += u64::from(acc);
        misses += u64::from(miss);
        video::show_nes(&nes.bus.ppu.fb);
        alive();
        frames += 1;
        // uma conferida por segundo, para o save não depender de abrir o menu
        if frames % 60 == 0 {
            battery.save(store, nes, true);
        }
        if frames == 300 {
            let now = timer.get_counter();
            let us = (now - since).to_micros().max(1);
            log!(
                "jogo: {} quadros/s, {} us de emulacao por quadro, pilhas livres {} e {} bytes, {} amostras de silencio",
                300_000_000 / us,
                busy / 300,
                stack_free(),
                core1_stack_free(),
                video::silence()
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

/// O menu dentro do jogo, por cima do quadro parado, até escolherem uma opção.
fn game_menu(
    nes: &mut Nes<'static>,
    canvas: &mut Canvas,
    ui: &mut Menu,
    title: &str,
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) -> GameAction {
    let mut m = GameMenu::default();
    loop {
        let action = m.input(read_pad1(pad, timer), ui);
        play_cue(m.take_cue());
        match action {
            // as scanlines trocam com o menu aberto
            Some(GameAction::Scanlines) => video::set_picture(ui),
            Some(a) => return a,
            None => {}
        }
        if m.preview() {
            m.draw_preview(&mut nes.bus.ppu.fb, ui);
            video::show_nes(&nes.bus.ppu.fb);
            alive();
        } else {
            m.draw(canvas, &nes.bus.ppu.fb, title, ui);
            video::show_over_game(canvas);
            alive();
        }
    }
}
