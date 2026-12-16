//! Firmware do pocketMiSTer para a Waveshare RP2350-PiZero (RP2350B, 16 MB de flash).
//!
//! - Núcleo 0: o frontend no estilo do menu do MiSTer (`interface::menu`: sistemas, lista de
//!   jogos, favoritos, recentes, ajustes e o menu dentro do jogo) e a emulação (`nes-core` e
//!   `snes-core`, os mesmos dos testes do PC, um de cada vez: `console.rs`).
//! - Núcleo 1: vídeo DVI 640x480 pelo PIO0 (`video.rs`): a tela de 320x240 do frontend, dobrada.
//! - Jogos: do cartão SD (`sd.rs`: pastas `nes/` e `snes/` ou a raiz), abertos na PSRAM de 8 MB
//!   (`psram.rs`). Sem cartão, jogos de NES do pacote gravado na flash a 8 MB (`cargo xtask pack`,
//!   depois `picotool load pacote.bin -t bin -o 0x10800000`).
//! - Controles: SNES nos pinos do pico-infonesPlus (`pads.rs`) e um controle USB na porta
//!   PIO-USB (`usbh.rs`), que vale como controle 1.
//! - Porta serial pela USB (`serial.rs`): log, botões de teste, reinício em BOOTSEL, o autoteste
//!   com todos os jogos do cartão (`selftest.rs`, pedido por `cargo xtask board`) e a captura do
//!   sinal de vídeo (`probe.rs`, pedida por `cargo xtask signal`).
//!
//! O relógio e a tensão são os do `clock.rs`. O som sai pelo HDMI nos dois relógios
//! (`video.rs`). Ver `rust/MAP.md`.
//!
//! A emulação e o vídeo rodam da RAM (`memory.x`): a flash tem 16 KB de cache e o laço do console
//! tem mais de 120 KB. Com ele na flash eram até 150 mil faltas de
//! cache por quadro, a 0,4 us cada, e o vídeo, que disputava o mesmo cache, atrasava.
#![no_std]
#![no_main]

mod clock;
mod console;
mod crash;
mod disk;
mod pads;
mod probe;
mod psram;
mod sd;
mod selftest;
mod serial;
mod usbh;
mod video;

use console::{Console, NesGame, SnesGame};
use core::ops::Range;
use core::ptr::addr_of_mut;
use embedded_hal::delay::DelayNs;
use embedded_hal::digital::{InputPin, OutputPin};
use interface::battery::{PART, PARTS, Parts};
use interface::canvas::{Button, Canvas};
use interface::catalog::{self, Item, Kind, System, Warning};
use interface::menu::{GameAction, GameMenu, Menu, button};
use interface::screens;
use interface::sound::Cue;
use interface::video::Monitor;
use nes_core::trial;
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

/// A pilha do núcleo 1: o banco SRAM5, de 4 KB, fora da RAM principal e sem outro uso (`memory.x`).
/// Assim ela não sai da folga da pilha do núcleo 0.
const CORE1_STACK: core::ops::Range<usize> = 0x2008_1000..0x2008_2000;

/// Os jogos do cartão, na ordem em que vieram dele, e a lista do frontend, ordenada. Mora na PSRAM
/// (`psram::Tail::catalog`).
pub struct Catalog {
    games: [sd::Game; sd::MAX_GAMES],
    list: [Item<'static>; sd::MAX_GAMES],
}

const NO_ITEM: Item = Item {
    system: System::Nes,
    name: "",
    tipo: Kind::Folder,
};
/// quantos jogos do pacote da flash entram na lista quando não há cartão
const PACK_GAMES: usize = 32;

/// O rascunho da tela do frontend (77 KB), copiado para o vídeo no apagamento
/// (`video::show_canvas`). Só vale com o frontend ou o menu do jogo na tela: com um jogo de SNES
/// rodando a memória é dele.
fn canvas() -> &'static mut Canvas {
    // SAFETY: só o núcleo 0 chama, e quem chama usa a tela e a larga antes de outro a pedir. O
    // console do SNES só mexe nela entre `SnesGame::start` e `Console::leave`, fora do menu.
    unsafe { &mut *video::canvas() }
}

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

/// Mostra a tela do frontend (espera o apagamento vertical), atende o PC que usa o cartão e avisa que o laço principal está
/// vivo.
fn show(t: &Canvas) {
    disk::serve();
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
    usbh::init(sys_hz);
    log!(
        "pocketMiSTer {}: {} bytes de pilha livres",
        env!("CARGO_PKG_VERSION"),
        stack_free()
    );

    canvas().palette = interface::theme::default_palette();
    let mut ui = Menu::default();
    // shortcut: sem CONFIG.INI a placa liga em 21:9, o monitor do usuário; tirar quando houver outro usuário
    ui.monitor = Monitor::Ultrawide;
    ui.overclock = boot.overclock;
    video::set_picture(&ui);
    let tx = ui.lang.texts();
    screens::message(
        canvas(),
        &ui.style,
        "pocketMiSTer",
        tx.systems,
        &[tx.reading_card],
        &[],
    );
    show(canvas());

    let card = sd::Card::open(peri_hz, timer);
    alive();

    // SAFETY: a região do pacote é flash mapeada (XIP), só de leitura, e fica mapeada sempre.
    let flash: &'static [u8] =
        unsafe { core::slice::from_raw_parts(PACK_ADDR as *const u8, PACK_MAX) };
    let pack = nes_core::pack::total_len(flash).map_or(&flash[..0], |n| &flash[..n.min(PACK_MAX)]);

    let tail = psram::Tail::new(psram_len);
    let (mut games, mut list): (&[sd::Game], &[Item]) = (&[], &[]);
    if let (Some(card), Some(tail)) = (&card, tail) {
        // SAFETY: esta parte da PSRAM é só da lista, e ainda não há outra.
        (games, list) = unsafe { fill(card, tail.catalog()) };
    }
    log!("sd: {} jogos", games.len());
    let mut few = [NO_ITEM; PACK_GAMES];
    let few = {
        let n = nes_core::pack::count(pack).unwrap_or(0).min(few.len());
        for (k, item) in few.iter_mut().enumerate().take(n) {
            if let Some((name, rom)) = nes_core::pack::entry(pack, k) {
                *item = nes_item(name, rom.len());
            }
        }
        catalog::sort_items(&mut few[..n]);
        &few[..n]
    };
    if list.is_empty() {
        list = few;
    }

    // o que passou por um reinício vale só sem o cartão: o que está nele é mais novo
    if let Some(settings) = boot.settings {
        ui.unpack(settings);
    }
    // os ajustes, favoritos e recentes do cartão
    let mut store = Store {
        card: card.as_ref(),
        tail,
    };
    if let Some(c) = store.card {
        let buf = canvas().px.as_flattened_mut();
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
    if let (Some(card), Some(tail)) = (&card, tail) {
        // SAFETY: `main` não termina, então o cartão vale para sempre. O anel é o lugar do quadro
        // guardado, que só os jogos de SNES usam, e com um jogo aberto o cartão é da placa.
        unsafe { disk::offer(card, tail.kept().cast()) };
    }

    loop {
        let choice = choose(&mut ui, list, &store, boot.overclock, &mut pad1, &mut timer);
        let k = match choice {
            Choice::Game(k) => k,
            // Só lê, e quem atende o PC é este mesmo laço: o cartão continua com ele. Tirá-lo agora
            // faria o PC perder o que ainda não gravou.
            Choice::CardChanged => {
                if let (Some(card), Some(tail)) = (&card, tail) {
                    let mut text = store_text(tail);
                    let kept = ui.save(list, &mut text).is_ok();
                    // SAFETY: a lista de antes sai de uso aqui, e nada mais aponta para ela.
                    (games, list) = unsafe { fill(card, tail.catalog()) };
                    if list.is_empty() {
                        list = few;
                    }
                    if kept {
                        ui.reload(text.as_str(), list);
                    }
                    log!("sd: o PC mudou o cartao, {} jogos", games.len());
                }
                continue;
            }
            Choice::SelfTest(range, minutes) => {
                let _taken = take_card(&ui);
                match (&card, tail) {
                    (Some(card), Some(tail)) => selftest::run(
                        card,
                        (psram_len, tail),
                        games,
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
        // daqui até voltar à lista o cartão é da placa
        let _taken = take_card(&ui);
        let item = list[k];
        let title = catalog::display_name(item.system, item.name, true);
        let tx = ui.lang.texts();
        // de volta à origem pelo nome: o item da lista é o mesmo `&str` do jogo do cartão
        let game = games.iter().find(|g| core::ptr::eq(g.name(), item.name));
        let rom = match (&card, game) {
            (Some(card), Some(game)) => {
                // a cópia para o cartão não terminou (cartão tirado antes de o PC gravar tudo):
                // o arquivo existe, com tamanho 0 e sem dados
                if game.size == 0 {
                    log!("sd: {} esta vazio no cartao", item.name);
                    notice(&ui, title, &[tx.empty_file], &mut pad1, &mut timer);
                    continue;
                }
                // os jogos de SNES só cabem no tempo de um quadro com o relógio mais alto
                if item.system == System::Snes && !boot.overclock {
                    if confirm_restart(&ui, &mut pad1, &mut timer) {
                        ui.set_overclock();
                        store.settings(&mut ui, list);
                        clock::restart_in(clock::OVERCLOCK, 0, ui.pack());
                    }
                    continue;
                }
                ui.message(canvas(), title, &[tx.opening], &[]);
                show(canvas());
                // SAFETY: só há lista do cartão com PSRAM, e o console soltou o jogo anterior
                // (`Console::leave`) antes de voltar ao menu: nada mais aponta para ela.
                match card.load(game, unsafe { console::rom_space(psram_len) }) {
                    Ok(rom) => rom,
                    Err(e) => {
                        log!("sd: {} nao abriu ({:?})", item.name, e);
                        let why = match e {
                            sd::LoadError::TooBig => tx.too_big,
                            sd::LoadError::Card => tx.card_error,
                        };
                        notice(&ui, title, &[why], &mut pad1, &mut timer);
                        continue;
                    }
                }
            }
            _ => {
                let entries = (0..).map_while(|i| nes_core::pack::entry(pack, i));
                match entries
                    .into_iter()
                    .find(|(name, _)| core::ptr::eq(*name, item.name))
                {
                    Some((_, rom)) => rom,
                    None => continue,
                }
            }
        };
        let mut session = Session {
            ui: &mut ui,
            store: &store,
            list,
            index: k,
            title,
            file: game,
            rom,
            pad1: &mut pad1,
            pad2: &mut pad2,
            timer: &mut timer,
        };
        let refused = match (item.system, tail) {
            (System::Snes, Some(tail)) => match SnesGame::start(rom, tail) {
                Ok(game) => session.run(game),
                Err(e) => {
                    // o código do console já tinha tomado o rascunho da tela
                    canvas().palette = interface::theme::default_palette();
                    Some(match e {
                        snes_core::cart::LoadError::Chip(name) => Warning::Chip(name),
                        _ => Warning::Invalid,
                    })
                }
            },
            (System::Nes, _) => match NesGame::start(rom) {
                Ok(game) => session.run(game),
                Err(nes_core::nes::LoadError::Mapper(id)) => Some(Warning::Mapper(id)),
                Err(_) => Some(Warning::Invalid),
            },
            _ => Some(Warning::Invalid),
        };
        if let Some(w) = refused {
            log!("jogo: {} nao serve ({:?})", item.name, w);
            let mut buf = [0u8; 48];
            let why = screens::warning_text(item.system, w, tx, &mut buf);
            notice(&ui, title, &[why], &mut pad1, &mut timer);
        }
    }
}

fn nes_item(name: &str, size: usize) -> Item<'_> {
    Item {
        system: System::Nes,
        name,
        tipo: Kind::Game {
            size: size as u32,
            warning: None,
        },
    }
}

/// Lê os jogos do cartão para `catalog` e monta a lista do frontend, que guarda os mesmos `&str`.
///
/// # Safety
/// `catalog` é memória que vale para sempre, e a lista que estava nela não é mais usada.
unsafe fn fill(
    card: &sd::Card<Delay>,
    catalog: *mut Catalog,
) -> (&'static [sd::Game], &'static [Item<'static>]) {
    // SAFETY: garantido por quem chama.
    let catalog = unsafe {
        for k in 0..sd::MAX_GAMES {
            (&raw mut (*catalog).games[k]).write(sd::Game::EMPTY);
            (&raw mut (*catalog).list[k]).write(NO_ITEM);
        }
        &mut *catalog
    };
    let n = card.list(&mut catalog.games);
    let games = &catalog.games[..n];
    let list = &mut catalog.list[..n];
    for (item, game) in list.iter_mut().zip(games) {
        *item = Item {
            system: game.system,
            ..nes_item(game.name(), game.size as usize)
        };
    }
    catalog::sort_items(list);
    (games, list)
}

/// o arquivo dos ajustes, favoritos e recentes, na pasta da placa no cartão
const CONFIG: &str = "CONFIG.INI";

/// Onde as coisas são gravadas. Sem cartão (ou com um arquivo que não deu para ler) não grava.
struct Store<'a> {
    card: Option<&'a sd::Card<Delay>>,
    tail: Option<psram::Tail>,
}

impl Store<'_> {
    /// Grava os ajustes, favoritos e recentes, se algum mudou. Se o PC está usando o cartão, fica
    /// para a próxima chamada.
    fn settings(&self, ui: &mut Menu, list: &[Item]) {
        if !ui.is_dirty() {
            return;
        }
        let Some(_taken) = disk::take() else {
            return;
        };
        ui.take_dirty();
        let (Some(card), Some(tail)) = (self.card, self.tail) else {
            return;
        };
        let mut text = store_text(tail);
        let ok = ui.save(list, &mut text).is_ok() && card.write(CONFIG, &text.buf[..text.len]);
        log!(
            "ajustes: {} ({} bytes)",
            if ok { "gravados" } else { "nao gravaram" },
            text.len
        );
    }
}

/// O rascunho do texto dos ajustes.
fn store_text(tail: psram::Tail) -> Text<'static> {
    Text {
        // SAFETY: esta parte da PSRAM é só deste texto, e só um existe de cada vez.
        buf: unsafe { &mut *tail.text() },
        len: 0,
    }
}

/// Pega o cartão de volta do PC, com um aviso na tela enquanto ele termina de gravar.
fn take_card(ui: &Menu) -> disk::Taken {
    loop {
        if let Some(taken) = disk::take() {
            return taken;
        }
        let tx = ui.lang.texts();
        ui.message(canvas(), "pocketMiSTer", &tx.pc_writing, &[]);
        show(canvas());
    }
}

/// Texto formatado num buffer emprestado.
struct Text<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl Text<'_> {
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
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

/// O save de um jogo com bateria: a RAM do cartucho num arquivo ao lado da ROM.
struct Battery {
    /// `None`: o jogo não tem bateria, não há cartão ou o save não deu para ler
    file: Option<sd::Save>,
    parts: Parts,
}

impl Battery {
    /// Lê o save para `ram`, a RAM com bateria do cartucho (vazia se ele não tem).
    fn load(store: &Store, ram: &mut [u8], rom: &[u8], game: Option<&sd::Game>) -> Self {
        let mut battery = Battery {
            file: None,
            parts: Parts::new(|_| 0),
        };
        let Some(card) = store.card.filter(|_| !ram.is_empty()) else {
            return battery;
        };
        let file = card.find_save(game, trial::digest(trial::DIGEST, rom));
        let mut new = false;
        match card.read_save(&file, ram) {
            Ok(true) => log!("save: {} lido", file),
            Ok(false) => {
                log!("save: este jogo ainda nao tem");
                // criar um save grande leva quase um segundo: melhor agora que no meio do jogo
                new = ram.len() > 32 * 1024;
            }
            Err(_) => {
                log!("save: {} nao serve; nada sera gravado", file);
                ram.fill(0);
                return battery;
            }
        }
        battery.file = Some(file);
        battery.parts = Parts::new(|k| Self::sum(ram, k));
        if new {
            battery.write(store, ram, 0..PARTS);
        }
        battery
    }

    /// A soma de verificação do pedaço `k` (a inicial, se `ram` acaba antes dele).
    fn sum(ram: &[u8], k: usize) -> u32 {
        trial::digest(trial::DIGEST, ram.chunks(PART).nth(k).unwrap_or(&[]))
    }

    /// Confere um pedaço da RAM por quadro, e o grava se ele mudou e parou.
    fn check(&mut self, store: &Store, ram: &[u8], frame: u32) {
        let k = frame as usize % PARTS;
        if self.file.is_none() || k * PART >= ram.len() {
            return;
        }
        let now = Self::sum(ram, k);
        if self.parts.settled(k, now) {
            self.write(store, ram, k..k + 1);
        }
    }

    /// Grava tudo o que mudou, parado ou não.
    fn save(&mut self, store: &Store, ram: &[u8]) {
        if (0..PARTS).any(|k| self.parts.changed(k, Self::sum(ram, k))) {
            self.write(store, ram, 0..PARTS);
        }
    }

    fn write(&mut self, store: &Store, ram: &[u8], parts: Range<usize>) {
        let (Some(card), Some(file)) = (store.card, &mut self.file) else {
            return;
        };
        // um save novo vai inteiro para o cartão
        let parts = if file.is_new() { 0..PARTS } else { parts };
        let bytes = parts.start * PART..(parts.end * PART).min(ram.len());
        if card.write_save(file, ram, bytes) {
            for k in parts {
                self.parts.wrote(k, Self::sum(ram, k));
            }
            log!("save: {} gravado", file);
        } else {
            log!("save: {} nao gravou", file);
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
    ui: &Menu,
    title: &str,
    lines: &[&str],
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) {
    let tx = ui.lang.texts();
    ui.message(canvas(), title, lines, &[(&[Button::A], tx.ok)]);
    let mut prev = u16::MAX;
    for _ in 0..240 {
        show(canvas());
        let s = read_pad1(pad, timer);
        if s & !prev != 0 {
            break;
        }
        prev = s;
    }
}

/// Avisa que a placa vai reiniciar para trocar de relógio e espera a resposta: A confirma.
fn confirm_restart(
    ui: &Menu,
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) -> bool {
    screens::restart(canvas(), &ui.style, ui.lang.texts());
    // o botão que trocou o ajuste ainda está seguro
    let mut prev = u16::MAX;
    loop {
        show(canvas());
        let held = read_pad1(pad, timer);
        let pressed = held & !prev;
        if pressed & (button::A | button::B) != 0 {
            return pressed & button::A != 0;
        }
        prev = held;
    }
}

/// quadros sem botão nenhum até os ajustes irem para o cartão com a placa ligada ao PC (3 s)
const SETTLED: u32 = 180;

/// botões que abrem o menu dentro do jogo
const QUIT: u16 = pads::snes::SELECT | pads::snes::START;

/// O que fazer ao sair do frontend.
enum Choice {
    /// abrir o jogo desta posição da lista
    Game(usize),
    /// o PC pediu o autoteste, com estes jogos do cartão e tantos minutos a mais de cada um
    SelfTest(Range<usize>, u32),
    /// o PC mudou o que há no cartão
    CardChanged,
}

/// O frontend até escolherem um jogo ou o PC pedir o autoteste. `overclock` diz em que relógio a
/// placa está; se o ajuste do menu passar a outro, ela reinicia nele.
fn choose(
    ui: &mut Menu,
    list: &[Item],
    store: &Store,
    overclock: bool,
    pad: &mut pads::Pad<impl OutputPin, impl OutputPin, impl InputPin>,
    timer: &mut Delay,
) -> Choice {
    ui.ignore_held();
    // quadros desde o último botão
    let mut still = 0u32;
    loop {
        let held = read_pad1(pad, timer);
        still = if held == 0 { still + 1 } else { 0 };
        let chosen = ui.input(held, list);
        play_cue(ui.take_cue());
        if let Some(k) = chosen {
            return Choice::Game(k);
        }
        // antes de gravar: o overclock só vai para o cartão se confirmarem o reinício
        if ui.overclock != overclock {
            if confirm_restart(ui, pad, timer) {
                let _taken = take_card(ui);
                store.settings(ui, list);
                let index = if ui.overclock { clock::OVERCLOCK } else { 0 };
                clock::restart_in(index, 0, ui.pack());
            }
            ui.overclock = overclock;
            ui.ignore_held();
        }
        // No PC cada gravação é o cartão saindo e voltando: ali elas esperam os botões sossegarem.
        if still > SETTLED || !serial::on_pc() {
            store.settings(ui, list);
        }
        if disk::changed() {
            return Choice::CardChanged;
        }
        if let Some((range, minutes)) = serial::take_self_test() {
            return Choice::SelfTest(range, minutes);
        }
        if let Some((index, millivolts)) = serial::take_clock() {
            clock::restart_in(index, millivolts, ui.pack());
        }
        if let Some(line) = serial::take_probe() {
            // a tela é redesenhada inteira logo abaixo: até lá a memória dela serve para a captura
            probe::run(line, canvas().px.as_flattened_mut());
        }
        video::set_picture(ui);
        ui.draw(canvas(), list, VERSION);
        show(canvas());
    }
}

/// Um jogo aberto, com o que o laço dele usa.
struct Session<'a, P1, P2> {
    ui: &'a mut Menu,
    store: &'a Store<'a>,
    list: &'a [Item<'a>],
    /// a posição do jogo em `list`
    index: usize,
    title: &'a str,
    /// o arquivo dele no cartão
    file: Option<&'a sd::Game>,
    rom: &'static [u8],
    pad1: &'a mut P1,
    pad2: &'a mut P2,
    timer: &'a mut Delay,
}

impl<C1, L1, D1, C2, L2, D2> Session<'_, pads::Pad<C1, L1, D1>, pads::Pad<C2, L2, D2>>
where
    C1: OutputPin,
    L1: OutputPin,
    D1: InputPin,
    C2: OutputPin,
    L2: OutputPin,
    D2: InputPin,
{
    /// Joga até voltarem ao menu. O `None` é de quem chama: o jogo serviu.
    fn run(&mut self, mut game: impl Console) -> Option<Warning> {
        log!(
            "jogo: {} ({} bytes)",
            self.list[self.index].name,
            self.rom.len()
        );
        self.ui.played(self.index);
        self.store.settings(self.ui, self.list);
        let mut battery = Battery::load(self.store, game.battery(), self.rom, self.file);
        self.play(&mut game, &mut battery);
        game.leave();
        None
    }

    /// Roda o jogo até escolherem "Voltar ao menu" no menu do jogo (Select + Start no controle 1).
    fn play(&mut self, game: &mut impl Console, battery: &mut Battery) {
        // botões que já estavam seguros (o A que abriu o jogo, o que fechou o menu) só chegam ao
        // jogo depois de soltos
        let mut held_before = u16::MAX;
        let timer = *self.timer;
        let now = || timer.get_counter().ticks();
        // `busy`: microssegundos gastos só na emulação (sem a espera pelo vídeo), para o log
        let (mut frames, mut since, mut busy) = (0u32, now(), 0u64);
        // acessos à flash e faltas no cache dela, somados
        let (mut fetches, mut misses) = (0u64, 0u64);
        // o que foi entregue ao jogo da última vez, para o log só contar as mudanças
        let mut last_pad = [0u16; 2];
        loop {
            let (s1, s2) = pads::read_both(self.pad1, self.pad2, self.timer);
            // controle 1: o do conector, o da porta USB e os botões de teste da porta serial
            let s1 = s1 | usbh::pad() | serial::test_pad();
            held_before &= s1;
            let s1 = s1 & !held_before;
            if s1 & QUIT == QUIT {
                game.open_menu();
                // desligar a placa com o menu aberto não perde o save
                battery.save(self.store, game.battery());
                match self.game_menu(game) {
                    GameAction::Resume | GameAction::Scanlines => {}
                    GameAction::Reset => game.reset(),
                    GameAction::Quit => return,
                }
                self.store.settings(self.ui, self.list);
                game.close_menu();
                held_before = u16::MAX;
                (frames, since, busy) = (0, now(), 0);
                (fetches, misses) = (0, 0);
                continue;
            }
            // O PC quer ver a tela (`cargo xtask signal`): o jogo para enquanto ele pede as linhas.
            while let Some(line) = serial::take_probe() {
                game.with_scratch(|buf| probe::run(line, buf));
                self.timer.delay_ms(50);
            }
            if [s1, s2] != last_pad {
                last_pad = [s1, s2];
                log!("pad: {:04x} {:04x}", s1, s2);
            }
            game.pads([s1, s2]);
            xip_clear();
            busy += game.frame(&now);
            let (acc, miss) = xip_misses();
            fetches += u64::from(acc);
            misses += u64::from(miss);
            alive();
            frames += 1;
            // para o save não depender de abrir o menu
            battery.check(self.store, game.battery(), frames);
            if frames == 300 {
                let us = (now() - since).max(1);
                log!(
                    "jogo: {} quadros/s, {} us de emulacao por quadro, pilhas livres {} e {} bytes, {} amostras de silencio, {} linhas tarde",
                    300_000_000 / us,
                    busy / 300,
                    stack_free(),
                    core1_stack_free(),
                    video::silence(),
                    video::late()
                );
                log!(
                    "jogo: por quadro, {} acessos a flash e {} faltas no cache dela",
                    fetches / 300,
                    misses / 300
                );
                (frames, since, busy) = (0, now(), 0);
                (fetches, misses) = (0, 0);
            }
        }
    }

    /// O menu dentro do jogo, por cima do quadro parado, até escolherem uma opção.
    fn game_menu(&mut self, game: &mut impl Console) -> GameAction {
        let mut m = GameMenu::default();
        loop {
            let action = m.input(read_pad1(self.pad1, self.timer), self.ui);
            play_cue(m.take_cue());
            match action {
                // as scanlines trocam com o menu aberto
                Some(GameAction::Scanlines) => video::set_picture(self.ui),
                Some(a) => return a,
                None => {}
            }
            if m.preview() {
                game.preview(&m, self.ui);
            } else {
                let t = canvas();
                game.draw_behind(t);
                m.draw(t, self.title, self.ui);
                video::show_over_game(t);
            }
            alive();
        }
    }
}
