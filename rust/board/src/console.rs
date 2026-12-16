//! Os dois consoles: onde cada um mora na memória, e o que o laço do jogo (`main.rs`) pede a
//! qualquer um deles ([`Console`]).
//!
//! O código e a memória do NES e do SNES dividem a mesma região da RAM (`memory.x`), e cada um é
//! copiado da flash quando um jogo dele abre. Enquanto a região troca, o núcleo 1 não pode estar
//! nela ([`video::set_work`]).

use crate::psram::Tail;
use crate::{pads, psram, video};
use core::mem::MaybeUninit;
use core::ptr::{addr_of, addr_of_mut};
use interface::canvas::Canvas;
use interface::menu::{GameMenu, Menu};
use nes_core::nes::LoadError as NesError;
use nes_core::{Nes, trial};
use snes_core::bus::{LINE, LINES, PAGES};
use snes_core::cart::LoadError as SnesError;
use snes_core::line::Screen;
use snes_core::queue::Painter;
use snes_core::sa1::IRAM;
use snes_core::{Memory, Parts, Snes, spc};

/// a cor que o menu do jogo não usa: onde ela fica aparece o jogo
const NOT_MENU: u8 = 255;

/// O que o laço do jogo, o menu dentro dele e o autoteste pedem a um console ligado.
pub trait Console {
    /// Os dois controles, no formato do SNES.
    fn pads(&mut self, pads: [u16; 2]);
    /// Roda um quadro no passo da tela, com imagem e som. Devolve os microssegundos gastos nele,
    /// sem a espera pela tela.
    fn frame(&mut self, now: &impl Fn() -> u64) -> u64;
    /// Roda um quadro o mais depressa que der, para o autoteste.
    fn free_frame(&mut self);
    /// Soma de verificação da imagem.
    fn digest(&self, h: u32) -> u32;
    fn reset(&mut self);
    /// A RAM com bateria do cartucho; vazia se ele não tem.
    fn battery(&mut self) -> &mut [u8];

    /// Empresta memória sem uso, para a captura do sinal de vídeo.
    fn with_scratch(&mut self, f: impl FnOnce(&mut [u8]));

    /// O menu do jogo vai abrir: o quadro de agora fica guardado.
    fn open_menu(&mut self);
    /// Mostra o menu do jogo por cima do quadro parado. Regra para todo console, os novos também:
    /// o quadro sai como o jogo o fez, com as mesmas cores e os mesmos pontos, pelo caminho de
    /// vídeo dele, e o menu vai por cima ([`Canvas::overlay`]). Nada de cópia reduzida ou efeito
    /// próprio: só as scanlines escolhidas, que valem para a tela toda.
    fn show_menu(&mut self, game_menu: &GameMenu, title: &str, menu: &Menu);
    /// Mostra o quadro guardado pelo caminho do jogo, com a faixa do ajuste de imagem.
    fn preview(&mut self, game_menu: &GameMenu, menu: &Menu);
    /// O menu fechou, e o jogo continua.
    fn close_menu(&mut self);
    /// O jogo acabou: solta a ROM e a memória da tela.
    fn leave(&mut self);
}

unsafe extern "C" {
    static mut __nes: u32;
    static mut __enes: u32;
    static __nes_load: u32;
    static mut __snes: u32;
    static mut __esnes: u32;
    static __snes_load: u32;
    static mut __snes_text2: u32;
    static mut __esnes_text2: u32;
    static __snes_text2_load: u32;
}

/// Copia um pedaço de programa da flash para o lugar dele na RAM.
///
/// # Safety
/// Nada pode estar usando o que está entre `to` e `end`.
unsafe fn load(to: *mut u32, end: *mut u32, from: *const u32) {
    // SAFETY: garantido por quem chama; os endereços vêm do linker.
    unsafe { core::ptr::copy_nonoverlapping(from, to, (end as usize - to as usize) / 4) };
    cortex_m::asm::dsb();
    cortex_m::asm::isb();
}

// ---- NES

/// O console do NES, que nasce da flash a cada jogo. Só o núcleo 0 o usa, fora as linhas da fila
/// do vídeo.
#[unsafe(link_section = ".nes_data")]
pub static mut NES: Nes<'static> = Nes::blank();

pub struct NesGame {
    nes: &'static mut Nes<'static>,
    /// o filtro que tira o nível contínuo do som: a última entrada e a última saída
    dc: (i32, i32),
}

impl NesGame {
    /// Liga o console com `rom`. O jogo anterior já tem que ter saído ([`Console::leave`]).
    pub fn start(rom: &'static [u8]) -> Result<Self, NesError> {
        video::set_work(video::Work::Rest);
        // SAFETY: o jogo anterior saiu e o núcleo 1 está parado: a região é deste console.
        let nes = unsafe {
            load(
                addr_of_mut!(__nes),
                addr_of_mut!(__enes),
                addr_of!(__nes_load),
            );
            &mut *addr_of_mut!(NES)
        };
        nes.restart(rom)?;
        // o núcleo 1 também desenha as linhas
        nes.bus.ppu.queue.shared = true;
        video::set_work(video::Work::Nes);
        Ok(NesGame { nes, dc: (0, 0) })
    }

    fn run(&mut self) {
        // 735 amostras por quadro de 29780,5 ciclos: um quadro do NES para cada um do vídeo
        let (cycles, samples) = video::sample_period();
        self.nes.set_sample_period(cycles, samples);
        self.nes.run_frame();
        // a APU sai só com valores positivos: um passa-altas de um polo, perto de 30 Hz
        let mut samples = [0i16; 768];
        let n = self.nes.take_samples(&mut samples);
        for s in &mut samples[..n] {
            let x = i32::from(*s);
            self.dc.1 = x - self.dc.0 + self.dc.1 - self.dc.1 / 256;
            self.dc.0 = x;
            *s = self.dc.1.clamp(-32768, 32767) as i16;
        }
        video::push_sound(&samples[..n]);
    }
}

impl Console for NesGame {
    fn pads(&mut self, pads: [u16; 2]) {
        self.nes.bus.pad = pads.map(pads::to_nes);
    }

    fn frame(&mut self, now: &impl Fn() -> u64) -> u64 {
        let started = now();
        self.run();
        let busy = now() - started;
        video::show_nes(&self.nes.bus.ppu.fb);
        busy
    }

    fn free_frame(&mut self) {
        self.run();
        video::copy_nes(&self.nes.bus.ppu.fb);
    }

    fn digest(&self, h: u32) -> u32 {
        trial::digest_frame(h, &self.nes.bus.ppu.fb)
    }

    fn reset(&mut self) {
        self.nes.reset();
    }

    fn battery(&mut self) -> &mut [u8] {
        if self.nes.battery {
            &mut self.nes.bus.prg_ram
        } else {
            &mut []
        }
    }

    fn with_scratch(&mut self, f: impl FnOnce(&mut [u8])) {
        // SAFETY: com um jogo de NES rodando ninguém usa o rascunho do frontend.
        f(unsafe { (*video::canvas()).px.as_flattened_mut() });
    }

    fn open_menu(&mut self) {}

    fn show_menu(&mut self, game_menu: &GameMenu, title: &str, menu: &Menu) {
        // SAFETY: com um jogo de NES o rascunho do frontend está livre.
        let t = unsafe { &mut *video::canvas() };
        t.clear(NOT_MENU);
        game_menu.draw(t, title, menu);
        video::show_nes_menu(&self.nes.bus.ppu.fb, t, NOT_MENU);
    }

    fn preview(&mut self, game_menu: &GameMenu, menu: &Menu) {
        // o preto do console (0x0F), e não o da interface
        game_menu.draw_preview(&mut self.nes.bus.ppu.fb, 0x0F, 0x28, menu);
        video::show_nes(&self.nes.bus.ppu.fb);
    }

    fn close_menu(&mut self) {}

    fn leave(&mut self) {
        video::set_work(video::Work::Rest);
        self.nes.eject();
    }
}

// ---- SNES

/// A memória do SNES que fica na SRAM, no começo da região dos consoles. A do som, a do cartucho e
/// a ROM ficam na PSRAM.
#[repr(C)]
pub struct SnesRam {
    /// o linker põe a região num múltiplo de 8 KB, como ela precisa
    wram: [u8; 0x2_0000],
    vram: [u16; 0x8000],
    map: [usize; PAGES],
    iram: [u8; IRAM],
    parts: Parts,
    pub snes: MaybeUninit<Snes<'static>>,
    /// o pintor do núcleo 1
    pub painter: Painter,
}

#[unsafe(link_section = ".snes_ram")]
static mut SNES: MaybeUninit<SnesRam> = MaybeUninit::uninit();

#[inline(always)]
pub fn snes_ram() -> *mut SnesRam {
    addr_of_mut!(SNES).cast()
}

// a imagem do SNES cabe antes do código que vem depois dela (`memory.x`)
const _: () = assert!(size_of::<Screen>() == 256 * 239 * 2);

pub struct SnesGame {
    snes: &'static mut Snes<'static>,
    battery: &'static mut [u8],
    /// o quadro guardado enquanto o menu do jogo está aberto
    kept: *mut Screen,
    /// onde o menu do jogo é desenhado
    overlay: *mut Canvas,
    pace: video::Pace,
    draw: bool,
    rows: u32,
    sound: Resampler,
}

impl SnesGame {
    /// Liga o console com `rom`, que começa num múltiplo de 8 KB. O jogo anterior já tem que ter
    /// saído ([`Console::leave`]). O rascunho do frontend se perde.
    pub fn start(rom: &'static [u8], tail: Tail) -> Result<Self, SnesError> {
        video::set_work(video::Work::Rest);
        let ram = snes_ram();
        // SAFETY: o jogo anterior saiu e o núcleo 1 está parado: a região dos consoles e o rascunho
        // do frontend são deste console. Cada memória é emprestada uma vez só, e as partes da
        // PSRAM são separadas.
        let (snes, battery) = unsafe {
            load(
                addr_of_mut!(__snes),
                addr_of_mut!(__esnes),
                addr_of!(__snes_load),
            );
            load_text2();
            (*tail.sram()).fill(0);
            (&raw mut (*ram).parts).write(const { Parts::new() });
            (&raw mut (*ram).painter).write(Painter::NEW);
            let memory = Memory {
                rom,
                wram: &mut (*ram).wram,
                vram: &mut (*ram).vram,
                aram: &mut *tail.aram(),
                sram: &mut *tail.sram(),
                map: &mut (*ram).map,
                parts: &mut (*ram).parts,
                screen: &mut *video::snes_screen(),
                iram: &mut (*ram).iram,
                chip_map: &mut *tail.chip_map(),
            };
            let snes = (*ram).snes.write(Snes::new(memory)?);
            let saved = if snes.header.battery {
                snes.header.sram
            } else {
                0
            };
            (snes, &mut (&mut *tail.sram())[..saved])
        };
        snes.bus.ppu.queue.shared = true;
        snes.bus.ppu.queue.gate = video::open;
        video::black();
        // SAFETY: a tela está preta: a memória dela é do jogo a partir daqui.
        unsafe { (*video::snes_screen()).px.as_flattened_mut().fill(0) };
        video::set_work(video::Work::Snes);
        video::show_snes(224);
        Ok(SnesGame {
            snes,
            battery,
            kept: tail.kept(),
            overlay: tail.menu(),
            pace: video::Pace::new(),
            draw: true,
            rows: 224,
            sound: Resampler::default(),
        })
    }

    fn run(&mut self) {
        self.snes.run_frame();
        let spc = &mut self.snes.bus.spc;
        spc.run_dsp();
        self.sound.send(&spc.dsp.out[..spc.dsp.n]);
        spc.dsp.n = 0;
        self.snes.bus.ppu.settle();
    }

    /// Devolve o quadro guardado à memória da imagem.
    fn restore(&mut self) {
        // SAFETY: a tela está preta ou já é a do jogo, que está parado.
        unsafe { core::ptr::copy_nonoverlapping(self.kept, video::snes_screen(), 1) };
    }
}

/// A parte do código do SNES que divide a memória com o rascunho do frontend.
///
/// # Safety
/// O rascunho se perde, e o núcleo 1 tem que estar parado.
unsafe fn load_text2() {
    // SAFETY: garantido por quem chama.
    unsafe {
        load(
            addr_of_mut!(__snes_text2),
            addr_of_mut!(__esnes_text2),
            addr_of!(__snes_text2_load),
        );
    }
}

impl Console for SnesGame {
    fn pads(&mut self, pads: [u16; 2]) {
        // o primeiro bit que sai do controle é o mais alto do registrador
        self.snes.bus.pads = pads.map(u16::reverse_bits);
    }

    fn frame(&mut self, now: &impl Fn() -> u64) -> u64 {
        let started = now();
        self.snes.bus.ppu.drawing = self.draw;
        self.run();
        let rows = self.snes.bus.ppu.height();
        if rows != self.rows {
            self.rows = rows;
            video::show_snes(rows);
        }
        let busy = now() - started;
        // a espera fica no fim: o jogo lê os controles logo depois dela
        self.draw = self.pace.wait();
        busy
    }

    fn free_frame(&mut self) {
        self.snes.bus.ppu.queue.gate = |_| true;
        self.run();
    }

    fn digest(&self, h: u32) -> u32 {
        snes_core::line::digest(h, self.snes.bus.ppu.screen)
    }

    fn reset(&mut self) {
        self.snes.reset();
    }

    fn battery(&mut self) -> &mut [u8] {
        self.battery
    }

    fn with_scratch(&mut self, f: impl FnOnce(&mut [u8])) {
        // o lugar de uma parte do código, que volta da flash depois
        video::set_work(video::Work::Rest);
        // SAFETY: o jogo está parado, nos dois núcleos, e o que vai de um endereço ao outro é só
        // esse código.
        unsafe {
            let (from, to) = (addr_of_mut!(__snes_text2), addr_of_mut!(__esnes_text2));
            let len = to as usize - from as usize;
            f(core::slice::from_raw_parts_mut(from.cast(), len));
            load_text2();
        }
        video::set_work(video::Work::Snes);
    }

    fn open_menu(&mut self) {
        video::set_work(video::Work::Rest);
        // SAFETY: o jogo está parado, com a fila do vídeo vazia.
        unsafe { core::ptr::copy_nonoverlapping(video::snes_screen(), self.kept, 1) };
    }

    fn show_menu(&mut self, game_menu: &GameMenu, title: &str, menu: &Menu) {
        let rows = self.rows as usize;
        // SAFETY: a área do menu é só daqui; o quadro guardado só muda em `open_menu`; o jogo está
        // parado, e a imagem da tela é a dele.
        let (t, kept, screen) =
            unsafe { (&mut *self.overlay, &*self.kept, &mut *video::snes_screen()) };
        // a PSRAM não nasce com paleta
        t.palette = interface::theme::default_palette();
        t.clear(NOT_MENU);
        game_menu.draw(t, title, menu);
        let lines = screen.px[..rows].iter_mut().map(|l| &mut l[..]);
        t.overlay(NOT_MENU, &kept.px[..rows], lines, |c| t.bgr555(c));
        video::show_snes(self.rows);
        video::wait_screen_line(0);
    }

    fn preview(&mut self, game_menu: &GameMenu, menu: &Menu) {
        self.restore();
        // SAFETY: como em `restore`.
        let screen = unsafe { &mut *video::snes_screen() };
        let px = &mut screen.px[..self.rows as usize];
        game_menu.draw_preview(px, 0, 0x03BF, menu);
        video::show_snes(self.rows);
        video::wait_screen_line(0);
    }

    fn close_menu(&mut self) {
        self.restore();
        // SAFETY: o núcleo 1 está parado desde `open_menu`, e o menu acabou.
        unsafe { load_text2() };
        video::show_snes(self.rows);
        video::set_work(video::Work::Snes);
        self.pace = video::Pace::new();
        self.draw = true;
    }

    fn leave(&mut self) {
        video::set_work(video::Work::Rest);
        video::black();
        // SAFETY: a tela está preta e o console parado: o rascunho volta a ser do frontend, com a
        // paleta que o código do SNES apagou.
        unsafe { (*video::canvas()).palette = interface::theme::default_palette() };
    }
}

/// Passa o som do SNES (32040 Hz, estéreo) para os 44,1 kHz mono da tela, ligando uma amostra à
/// outra com uma reta.
#[derive(Default)]
struct Resampler {
    /// onde está a próxima amostra de saída, contando da última do quadro anterior, em 1/65536
    at: u32,
    last: i32,
}

impl Resampler {
    fn send(&mut self, samples: &[[i16; 2]]) {
        // quantas amostras de entrada por uma de saída: as do quadro do jogo pelas do da tela
        let (out, frames) = video::samples_per_frame();
        let pulses = u64::from(LINE * LINES);
        let step = ((spc::RATE * pulses * frames) << 16) / (spc::CRYSTAL * out);
        let mono = |s: &[i16; 2]| (i32::from(s[0]) + i32::from(s[1])) / 2;
        let mut chunk = [0i16; 64];
        let mut n = 0;
        let end = (samples.len() as u32) << 16;
        while self.at < end {
            let k = (self.at >> 16) as usize;
            let a = match k {
                0 => self.last,
                _ => mono(&samples[k - 1]),
            };
            let b = mono(&samples[k]);
            let part = (self.at & 0xFFFF) as i32;
            chunk[n] = (a + (((b - a) * (part >> 2)) >> 14)) as i16;
            n += 1;
            if n == chunk.len() {
                video::push_sound(&chunk);
                n = 0;
            }
            self.at += step as u32;
        }
        video::push_sound(&chunk[..n]);
        self.at -= end;
        self.last = samples.last().map_or(self.last, mono);
    }
}

/// A memória da PSRAM antes das partes fixas do fim: é onde a ROM é aberta.
///
/// # Safety
/// `len` é o que `psram::init` devolveu, e o jogo anterior já saiu.
pub unsafe fn rom_space(len: usize) -> &'static mut [u8] {
    // SAFETY: garantido por quem chama.
    unsafe { &mut psram::memory(len)[..len - Tail::SIZE] }
}
