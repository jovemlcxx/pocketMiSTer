//! Autoteste pela serial (`cargo xtask board`): abre cada jogo do cartão e joga o roteiro de
//! `nes_core::trial` sem esperar o vídeo. De cada jogo vão para o log o tempo dos quadros e a
//! soma de verificação da imagem, que o PC compara com a do mesmo jogo rodando lá.
//!
//! O tempo é o do laço inteiro do jogo (controles, emulação e cópia da tela), que é o que tem que
//! caber num quadro de tela.

use crate::console::{self, Console, NesGame, SnesGame};
use crate::psram::Tail;
use crate::serial::log;
use crate::{alive, clock, sd, video, xip_clear, xip_misses};
use core::ops::Range;
use embedded_hal::delay::DelayNs;
use interface::catalog::System;
use interface::menu::button;
use nes_core::nes::pad;
use nes_core::trial;

/// tempo de um quadro de tela (60 Hz), em microssegundos
const FRAME_US: u32 = 16_667;

/// Joga `frames` quadros de cada jogo de `games` com número em `range`. `quit` lê os controles,
/// como o laço do jogo, e diz se pediram para parar.
pub fn run<D: DelayNs + Copy>(
    card: &sd::Card<D>,
    (psram_len, tail): (usize, Tail),
    games: &[sd::Game],
    (range, frames): (Range<usize>, u32),
    mut quit: impl FnMut(&mut crate::Delay) -> bool,
    timer: &mut crate::Delay,
) {
    let end = range.end.min(games.len());
    log!(
        "autoteste: jogos {} a {} de {}",
        range.start,
        end,
        games.len()
    );
    for (n, game) in games.iter().enumerate().take(end).skip(range.start) {
        let name = game.name();
        log!("autoteste: n={} abrindo nome={}", n, name);
        alive();
        let started = timer.get_counter();
        // SAFETY: como ao abrir um jogo pelo menu: só o núcleo 0 usa a PSRAM, e o jogo anterior
        // já saiu (`Console::leave`).
        let rom = match card.load(game, unsafe { console::rom_space(psram_len) }) {
            Ok(rom) => rom,
            Err(e) => {
                log!("autoteste: n={} erro={:?} nome={}", n, e, name);
                continue;
            }
        };
        let load_ms = (timer.get_counter() - started).to_millis();
        let id = trial::digest(trial::DIGEST, rom);
        let about = Game {
            n,
            id,
            load_ms,
            name,
        };
        let done = match game.system {
            System::Snes => match SnesGame::start(rom, tail) {
                Ok(snes) => about.play(
                    snes,
                    frames,
                    |f| trial::snes_buttons(f).reverse_bits(),
                    &mut quit,
                    timer,
                ),
                Err(e) => {
                    video::black();
                    about.refused(e)
                }
            },
            _ => match NesGame::start(rom) {
                Ok(nes) => about.play(nes, frames, nes_buttons, &mut quit, timer),
                Err(e) => about.refused(e),
            },
        };
        if !done {
            log!("autoteste: interrompido no controle");
            break;
        }
    }
    log!(
        "autoteste: {} amostras de silencio desde o boot",
        video::silence()
    );
    log!(
        "autoteste: pilhas livres {} e {} bytes",
        crate::stack_free(),
        crate::core1_stack_free()
    );
    // o código do SNES usou o rascunho da tela
    crate::canvas().palette = interface::theme::default_palette();
    log!("autoteste: fim");
}

struct Game<'a> {
    n: usize,
    /// soma de verificação da ROM
    id: u32,
    load_ms: u64,
    name: &'a str,
}

impl Game<'_> {
    fn refused(&self, e: impl core::fmt::Debug) -> bool {
        log!(
            "autoteste: n={} rom={:08x} erro={:?} nome={}",
            self.n,
            self.id,
            e,
            self.name
        );
        true
    }

    /// `false`: pediram para parar.
    fn play(
        &self,
        mut game: impl Console,
        frames: u32,
        buttons: fn(u32) -> u16,
        quit: &mut impl FnMut(&mut crate::Delay) -> bool,
        timer: &mut crate::Delay,
    ) -> bool {
        let (mut sum, mut worst, mut worst_at, mut over) = (0u64, 0u32, 0u32, 0u32);
        let (mut misses, mut image) = (0u64, trial::DIGEST);
        let late = video::late();
        for f in 0..frames {
            let start = timer.get_counter();
            xip_clear();
            let stop = quit(timer);
            game.pads([buttons(f), 0]);
            game.free_frame();
            let us = (timer.get_counter() - start).to_micros() as u32;
            misses += u64::from(xip_misses().1);
            sum += u64::from(us);
            over += u32::from(us > FRAME_US);
            if us > worst {
                (worst, worst_at) = (us, f);
            }
            image = game.digest(image);
            alive();
            if stop {
                game.leave();
                return false;
            }
        }
        game.leave();
        log!(
            "autoteste: n={} rom={:08x} abrir={} media={} pior={} quadro={} acima={} faltas={} tarde={} aqueceu={} imagem={:08x} nome={}",
            self.n,
            self.id,
            self.load_ms,
            sum / u64::from(frames),
            worst,
            worst_at,
            over,
            misses / u64::from(frames),
            video::late() - late,
            clock::warming(),
            image,
            self.name
        );
        true
    }
}

/// O roteiro de botões do NES no formato em que os controles chegam.
fn nes_buttons(f: u32) -> u16 {
    let held = trial::buttons(f);
    [
        (pad::A, button::A),
        (pad::B, button::B),
        (pad::SELECT, button::SELECT),
        (pad::START, button::START),
        (pad::UP, button::UP),
        (pad::DOWN, button::DOWN),
        (pad::LEFT, button::LEFT),
        (pad::RIGHT, button::RIGHT),
    ]
    .iter()
    .filter(|b| held & b.0 != 0)
    .fold(0, |m, b| m | b.1)
}
