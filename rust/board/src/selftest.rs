//! Autoteste pela serial (`cargo xtask board`): abre cada jogo do cartão e joga o roteiro de
//! `nes_core::trial` sem esperar o vídeo. De cada jogo vão para o log o tempo dos quadros e a
//! soma de verificação da imagem, que o PC compara com a do mesmo jogo rodando lá.
//!
//! O tempo é o do laço inteiro do jogo (controles, emulação e cópia da tela), que é o que tem que
//! caber num quadro de tela.

use crate::serial::log;
use crate::{alive, clock, psram, sd, video, xip_clear, xip_misses};
use core::ops::Range;
use embedded_hal::delay::DelayNs;
use nes_core::{Nes, trial};

/// tempo de um quadro de tela (60 Hz), em microssegundos
const FRAME_US: u32 = 16_667;

/// Joga `frames` quadros de cada jogo de `games` com número em `range`. `quit` lê os controles,
/// como o laço do jogo, e diz se pediram para parar.
pub fn run<D: DelayNs + Copy>(
    nes: &mut Nes<'static>,
    card: &sd::Card<D>,
    psram_len: usize,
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
        // já foi solto (`eject`).
        let buf = unsafe { psram::memory(psram_len) };
        let rom: &'static [u8] = match card.load(game, buf) {
            Ok(len) => &buf[..len],
            Err(e) => {
                log!("autoteste: n={} erro={:?} nome={}", n, e, name);
                continue;
            }
        };
        let load_ms = (timer.get_counter() - started).to_millis();
        let id = trial::digest(trial::DIGEST, rom);
        if let Err(e) = nes.restart(rom) {
            log!(
                "autoteste: n={} rom={:08x} erro={:?} nome={}",
                n,
                id,
                e,
                name
            );
            continue;
        }
        let (mut sum, mut worst, mut worst_at, mut over) = (0u64, 0u32, 0u32, 0u32);
        let (mut misses, mut image) = (0u64, trial::DIGEST);
        let late = video::late();
        // com o som de verdade, como no jogo
        let mut dc = (0, 0);
        for f in 0..frames {
            let start = timer.get_counter();
            xip_clear();
            let stop = quit(timer);
            nes.bus.pad = [trial::buttons(f), 0];
            let (cycles, samples) = video::sample_period();
            nes.set_sample_period(cycles, samples);
            nes.bus.ppu.queue.shared = video::core1_draws();
            nes.run_frame();
            crate::send_sound(&mut *nes, &mut dc);
            video::copy_nes(&nes.bus.ppu.fb);
            let us = (timer.get_counter() - start).to_micros() as u32;
            misses += u64::from(xip_misses().1);
            sum += u64::from(us);
            over += u32::from(us > FRAME_US);
            if us > worst {
                (worst, worst_at) = (us, f);
            }
            image = trial::digest_frame(image, &nes.bus.ppu.fb);
            alive();
            if stop {
                nes.eject();
                log!("autoteste: interrompido no controle");
                log!("autoteste: fim");
                return;
            }
        }
        nes.eject();
        log!(
            "autoteste: n={} rom={:08x} abrir={} media={} pior={} quadro={} acima={} faltas={} tarde={} aqueceu={} imagem={:08x} nome={}",
            n,
            id,
            load_ms,
            sum / u64::from(frames),
            worst,
            worst_at,
            over,
            misses / u64::from(frames),
            video::late() - late,
            clock::warming(),
            image,
            name
        );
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
    log!("autoteste: fim");
}
