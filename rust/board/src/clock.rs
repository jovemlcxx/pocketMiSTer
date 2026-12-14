//! Relógio do sistema, a tensão do núcleo que ele pede e o tempo da flash.
//!
//! O vídeo solta um bit TMDS por ciclo (`video.rs`), então o relógio do sistema é sempre 10 vezes
//! o de pixel. Acima dos 252 MHz do 640x480 comum sobra tempo em cada linha: ela leva os mesmos
//! 640 pontos e um apagamento mais longo, e o monitor vê as mesmas 31,5 mil linhas por segundo.
//!
//! A RP2350 é vendida para 150 MHz a 1,10 V. Aqui a tensão sobe até 1,30 V, o máximo que o
//! regulador dela aceita sem tirar a trava de segurança (que nunca é tirada).
//!
//! A placa sempre liga no primeiro relógio de [`MODES`]. O outro vale para um boot só, pedido no
//! menu ou pelo PC ([`restart_in`]): se o monitor não aceitar o sinal, desligar e ligar a placa
//! traz a imagem de volta, e se ela travar o watchdog faz o mesmo.
//!
//! A ordem ao ligar: a tensão ([`prepare`]), o divisor da flash (que roda o próprio código que faz
//! isto), o PLL, e no fim o ponto em que a leitura da flash é amostrada ([`tune_flash`]).

use crate::serial::log;
use core::sync::atomic::{AtomicU32, Ordering};
use rp235x_hal as hal;
use rp235x_hal::fugit::RateExtU32;
use rp235x_hal::pac;

/// Um degrau de relógio: `vco_mhz / div`.
pub struct Mode {
    vco_mhz: u32,
    div: u8,
    millivolts: u32,
}

const fn mode(vco_mhz: u32, div: u8, millivolts: u32) -> Mode {
    Mode {
        vco_mhz,
        div,
        millivolts,
    }
}

/// O relógio normal e o do overclock. O cristal é de 12 MHz e o VCO vai até 1600 MHz.
///
/// Os 336 MHz passam nesta placa a partir de 1,25 V, e a 1,30 V ela vai até 366 (a escada
/// inteira está em `docs/optimization-plan.md`): sobra folga dos dois lados. São também 7 vezes
/// os 48 MHz da porta USB do controle, que fica com um divisor exato.
pub const MODES: [Mode; 2] = [mode(1512, 6, 1100), mode(1344, 4, 1300)];
/// posição do overclock em [`MODES`]
pub const OVERCLOCK: usize = 1;
/// a maior tensão que o regulador aceita com a trava dele
const MAX_MILLIVOLTS: u32 = 1300;

impl Mode {
    pub fn pll(&self) -> hal::pll::PLLConfig {
        hal::pll::PLLConfig {
            vco_freq: self.vco_mhz.MHz(),
            refdiv: 1,
            post_div1: self.div,
            post_div2: 1,
        }
    }
    pub const fn hz(&self) -> u32 {
        self.vco_mhz * 1_000_000 / self.div as u32
    }
}

/// O que o rascunho 0 do watchdog leva de um boot para o outro: esta marca, a tensão pedida (em
/// passos de 10 mV, 0 = a do degrau) e o degrau. O rascunho 1 leva os ajustes do menu.
const MAGIC: u32 = 0xC10C;

/// Como este boot vai ser.
pub struct Boot {
    pub mode: &'static Mode,
    pub millivolts: u32,
    pub overclock: bool,
    /// os ajustes do menu (`Menu::pack`) de antes do reinício que pediu este relógio
    pub settings: Option<u32>,
}

/// Este boot foi pedido por [`restart_in`]? Só responde antes de [`choose`].
pub fn testing() -> bool {
    // SAFETY: leitura de registrador.
    let asked = unsafe { (*pac::WATCHDOG::ptr()).scratch0().read().bits() };
    asked >> 16 == MAGIC
}

/// Reinicia a placa no degrau `index` de [`MODES`], com a tensão dele (`millivolts` = 0) ou outra,
/// para teste. Vale só para o próximo boot: se ela travar, o seguinte volta ao de sempre.
pub fn restart_in(index: usize, millivolts: u32, settings: u32) -> ! {
    // SAFETY: a ROM usa os rascunhos 2 a 7; o 0 e o 1 são só daqui.
    unsafe {
        let watchdog = &*pac::WATCHDOG::ptr();
        watchdog.scratch1().write(|w| w.bits(settings));
        watchdog
            .scratch0()
            .write(|w| w.bits(MAGIC << 16 | (millivolts / 10) << 8 | index as u32));
    }
    hal::reboot::reboot(
        hal::reboot::RebootKind::Normal,
        hal::reboot::RebootArch::Normal,
    )
}

/// O relógio deste boot: o pedido por [`restart_in`], que se gasta aqui, ou o normal.
pub fn choose() -> Boot {
    // SAFETY: como em `restart_in`.
    let (asked, settings) = unsafe {
        let watchdog = &*pac::WATCHDOG::ptr();
        let asked = watchdog.scratch0().read().bits();
        watchdog.scratch0().write(|w| w.bits(0));
        (asked, watchdog.scratch1().read().bits())
    };
    let asked = (asked >> 16 == MAGIC).then_some(asked);
    let index = asked.map_or(0, |v| (v & 0xFF) as usize);
    let mode = MODES.get(index).unwrap_or(&MODES[0]);
    let millivolts = match asked.map_or(0, |v| v >> 8 & 0xFF) {
        0 => mode.millivolts,
        n => n * 10,
    };
    Boot {
        mode,
        millivolts: millivolts.min(MAX_MILLIVOLTS),
        overclock: index == OVERCLOCK,
        settings: asked.map(|_| settings),
    }
}

/// senha que o POWMAN pede na metade alta de cada escrita
const PASSWORD: u32 = 0x5AFE_0000;
/// VREG_CTRL: destrava o registrador da tensão
const UNLOCK: u32 = 1 << 13;

/// Prepara a placa para o relógio de `mode`, ainda no relógio do boot: a tensão e o divisor da
/// flash. Chamar com o núcleo 1 parado.
pub fn prepare(mode: &Mode, millivolts: u32) {
    // 0,55 V + 50 mV por passo, até 1,30 V
    let vsel = (millivolts.min(MAX_MILLIVOLTS) - 550) / 50;
    // SAFETY: só o regulador, antes de o resto ligar.
    unsafe {
        let powman = &*pac::POWMAN::ptr();
        let busy = || powman.vreg().read().update_in_progress().bit_is_set();
        while busy() {}
        let ctrl = powman.vreg_ctrl().read().bits() & 0xFFFF;
        powman
            .vreg_ctrl()
            .write(|w| w.bits(PASSWORD | ctrl | UNLOCK));
        powman.vreg().write(|w| w.bits(PASSWORD | vsel << 4));
        while busy() {}
    }
    // a tensão assenta em bem menos que isto (1 ms no relógio mais rápido do boot)
    cortex_m::asm::delay(150_000);
    // A placa atravessa a troca com a flash mais lenta que o normal, e a amostra um período dela
    // depois de o dado sair: vale no relógio do boot e no novo. Quem acelera é o `tune_flash`.
    let div = flash_div(mode.hz()) + 2;
    // SAFETY: interrupções desligadas e o núcleo 1 parado.
    cortex_m::interrupt::free(|_| unsafe { set_flash_timing(flash_timing(div, div)) });
}

/// O relógio da flash fica abaixo disto. O chip (XMC, `20 40 18`) vai a mais, mas ela quase não é
/// lida durante o jogo: o que roda sempre está na RAM.
const FLASH_MAX_HZ: u32 = 104_000_000;

const M0_TIMING: *mut u32 = 0x400d_000c as *mut u32;
const QMI_CSR: *const u32 = 0x400d_0000 as *const u32;
const QMI_BUSY: u32 = 1 << 1;
/// a flash sem o cache: cada leitura vai ao chip
const FLASH_UNCACHED: *const u32 = 0x1400_0000 as *const u32;

fn flash_div(sys_hz: u32) -> u32 {
    sys_hz.div_ceil(FLASH_MAX_HZ)
}

/// O `M0_TIMING` de agora com outro divisor e outro atraso de amostragem (em meios ciclos do
/// sistema, contados da subida do clock da flash).
fn flash_timing(div: u32, rxdelay: u32) -> u32 {
    // SAFETY: leitura de registrador.
    let now = unsafe { M0_TIMING.read_volatile() };
    now & !0x7FF | rxdelay << 8 | div
}

/// Troca o `M0_TIMING` com a QMI parada. Na RAM: a flash não pode estar sendo lida.
///
/// # Safety
/// Interrupções desligadas e núcleo 1 parado.
#[unsafe(link_section = ".data.clock_code")]
#[inline(never)]
unsafe fn set_flash_timing(value: u32) {
    // SAFETY: registradores da QMI e uma leitura da flash, que faz o divisor novo valer.
    unsafe {
        let mut n = 0;
        while QMI_CSR.read_volatile() & QMI_BUSY != 0 && n < 100_000 {
            n += 1;
        }
        M0_TIMING.write_volatile(value);
        FLASH_UNCACHED.read_volatile();
    }
}

/// A soma de uma amostra da flash lida com `timing`; no fim repõe o `M0_TIMING` que estava. Na
/// RAM, como [`set_flash_timing`]: com o tempo errado a flash não serve nem para buscar código.
///
/// # Safety
/// Interrupções desligadas e núcleo 1 parado.
#[unsafe(link_section = ".data.clock_code")]
#[inline(never)]
unsafe fn flash_sum(timing: u32) -> u32 {
    /// palavras lidas, uma a cada `STEP`, espalhadas pelo firmware
    const WORDS: usize = 512;
    const STEP: usize = 197;
    let mut sum = 0u32;
    // SAFETY: registradores da QMI e leituras dentro da flash.
    unsafe {
        let before = M0_TIMING.read_volatile();
        while QMI_CSR.read_volatile() & QMI_BUSY != 0 {}
        M0_TIMING.write_volatile(timing);
        let mut i = 0;
        while i < WORDS {
            sum = sum.rotate_left(5) ^ FLASH_UNCACHED.add(i * STEP).read_volatile();
            i += 1;
        }
        while QMI_CSR.read_volatile() & QMI_BUSY != 0 {}
        M0_TIMING.write_volatile(before);
        FLASH_UNCACHED.read_volatile();
    }
    sum
}

/// O acerto da flash: o divisor, o que cada atraso de 0 a 7 deu nele e o escolhido (`None`:
/// nenhum serviu, e ela fica no tempo lento de [`prepare`]).
pub struct FlashTuning {
    div: u32,
    ok: [bool; 8],
    rxdelay: Option<u32>,
}

/// Já no relógio final: acha os atrasos com que a flash lê certo no divisor dela e fica com o do
/// meio.
pub fn tune_flash(sys_hz: u32) -> FlashTuning {
    let div = flash_div(sys_hz);
    // SAFETY: interrupções desligadas e o núcleo 1 ainda não ligou.
    let sum = |timing| cortex_m::interrupt::free(|_| unsafe { flash_sum(timing) });
    // a certa é a do tempo lento, com que a placa chegou até aqui
    // SAFETY: leitura de registrador.
    let right = sum(unsafe { M0_TIMING.read_volatile() });
    let ok = core::array::from_fn(|r| sum(flash_timing(div, r as u32)) == right);
    let rxdelay = middle(&ok);
    if let Some(r) = rxdelay {
        // SAFETY: como acima.
        cortex_m::interrupt::free(|_| unsafe { set_flash_timing(flash_timing(div, r)) });
    }
    FlashTuning { div, ok, rxdelay }
}

/// O meio da maior sequência de acertos: o atraso com mais folga dos dois lados.
pub fn middle(ok: &[bool; 8]) -> Option<u32> {
    let (mut best, mut best_len, mut start) = (None, 0, 0);
    for i in 0..=ok.len() {
        if i < ok.len() && ok[i] {
            continue;
        }
        if i - start > best_len {
            best_len = i - start;
            best = Some(((start + i - 1) / 2) as u32);
        }
        start = i + 1;
    }
    best
}

/// `+` e `-` de cada atraso, para o log.
pub fn marks(ok: &[bool; 8]) -> [u8; 8] {
    ok.map(|good| if good { b'+' } else { b'-' })
}

pub fn report(sys_hz: u32, millivolts: u32, flash: &FlashTuning) {
    log!("relogio: {} kHz a {} mV", sys_hz / 1000, millivolts);
    let marks = marks(&flash.ok);
    let marks = core::str::from_utf8(&marks).unwrap_or("?");
    match flash.rxdelay {
        Some(r) => log!(
            "flash: {} kHz (sistema / {}); atrasos de leitura 0 a 7: {}; usando {}",
            sys_hz / flash.div / 1000,
            flash.div,
            marks,
            r
        ),
        None => log!(
            "flash: nenhum atraso leu certo com sistema / {}; fica no tempo lento",
            flash.div
        ),
    }
}

/// o sensor de temperatura no boot, em contagens do ADC
static COLD: AtomicU32 = AtomicU32::new(0);

/// Liga o ADC e o sensor de temperatura, e anota a leitura de partida. Antes do núcleo 1 ligar:
/// ele mexe no mesmo registrador de reset.
pub fn init_temperature(resets: &pac::RESETS) {
    resets.reset().modify(|_, w| w.adc().clear_bit());
    while resets.reset_done().read().adc().bit_is_clear() {}
    // SAFETY: o ADC é só deste módulo. Ligado, com o sensor, no canal dele (8, na RP2350B).
    unsafe { (*pac::ADC::ptr()).cs().write(|w| w.bits(8 << 12 | 0b011)) };
    cortex_m::asm::delay(100_000);
    COLD.store(sensor(), Ordering::Relaxed);
}

/// Soma de 16 leituras do sensor.
fn sensor() -> u32 {
    // SAFETY: como acima.
    let adc = unsafe { &*pac::ADC::ptr() };
    (0..16)
        .map(|_| {
            while adc.cs().read().ready().bit_is_clear() {}
            adc.cs().modify(|_, w| w.start_once().set_bit());
            while adc.cs().read().ready().bit_is_clear() {}
            adc.result().read().bits() & 0xFFF
        })
        .sum()
}

/// Quantos graus o chip esquentou desde o boot: são 1,721 mV a menos no sensor por grau. O valor
/// absoluto não serve nesta placa, que fria já lê 0,81 V onde a folha de dados diz 0,70.
pub fn warming() -> i32 {
    let drop = COLD.load(Ordering::Relaxed) as i32 - sensor() as i32;
    // 3,3 V em 4096 contagens, 16 leituras
    drop * 3300 / (16 * 4096) * 1000 / 1721
}
