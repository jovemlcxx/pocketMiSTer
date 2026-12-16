//! PSRAM APS6404L de 8 MB, soldada no lugar reservado da placa. Ela divide o barramento QSPI com
//! a flash e tem o próprio chip-select: o CS1 da QMI, no GPIO 47. Depois de [`init`] ela fica
//! mapeada na memória a partir de [`BASE`], para leitura e escrita.
//!
//! A configuração é uma conversa com a QMI em "modo direto", e nesse modo a flash some do mapa
//! de memória. Quem roda nesse meio tempo tem que estar na RAM, com as interrupções desligadas e
//! o núcleo 1 ainda parado: é o que [`direct`] faz, só com leitura e escrita de registrador.
//!
//! Comandos e tempos da folha de dados do APS6404L-3SQR: sair do QPI (0xF5), reset (0x66 e
//! 0x99), ler o ID (0x9F: fabricante 0x0D, "known good die" 0x5D), entrar no QPI (0x35), leitura
//! rápida (0xEB, 6 ciclos de espera) e escrita (0x38). A 3,3 V o clock vai até 109 MHz desde que
//! uma rajada não cruze uma página de 1 KB; o CE# fica baixo por no máximo 8 us e alto por pelo
//! menos 50 ns entre dois acessos.

use crate::clock;
use crate::serial::log;
use rp235x_hal::pac;

/// janela da PSRAM no mapa de memória (passa pelo cache de 16 KB do XIP, como a flash)
pub const BASE: usize = 0x1100_0000;
/// a mesma memória sem o cache: cada acesso vai ao chip
const UNCACHED: usize = 0x1500_0000;

const PIN_CS: usize = 47;
/// função 9 do GPIO 47: o CS1 da QMI
const FUNC_XIP_CS1: u8 = 9;
/// clock máximo do APS6404L a 3,3 V
const MAX_SCK_HZ: u32 = 109_000_000;
/// "known good die": o segundo byte do ID de todo APS6404L que passou no teste de fábrica
const KGD: u8 = 0x5D;

const QMI: usize = 0x400d_0000;
const DIRECT_CSR: *mut u32 = QMI as *mut u32;
const DIRECT_TX: *mut u32 = (QMI + 0x04) as *mut u32;
const DIRECT_RX: *const u32 = (QMI + 0x08) as *const u32;
const M0_TIMING: *const u32 = (QMI + 0x0C) as *const u32;
const M0_RFMT: *const u32 = (QMI + 0x10) as *const u32;
const M0_RCMD: *const u32 = (QMI + 0x14) as *const u32;
const M1_TIMING: *mut u32 = (QMI + 0x20) as *mut u32;
const M1_RFMT: *mut u32 = (QMI + 0x24) as *mut u32;
const M1_RCMD: *mut u32 = (QMI + 0x28) as *mut u32;
const M1_WFMT: *mut u32 = (QMI + 0x2C) as *mut u32;
const M1_WCMD: *mut u32 = (QMI + 0x30) as *mut u32;
/// XIP_CTRL.CTRL pelo endereço que só liga bits
const XIP_CTRL_SET: *mut u32 = (0x400c_8000 + 0x2000) as *mut u32;
const WRITABLE_M1: u32 = 1 << 11;

// DIRECT_CSR
const EN: u32 = 1 << 0;
const BUSY: u32 = 1 << 1;
const ASSERT_CS0N: u32 = 1 << 2;
const ASSERT_CS1N: u32 = 1 << 3;
const RXEMPTY: u32 = 1 << 16;
/// modo direto ligado, clock = sistema / 30 (8,4 MHz a 252 MHz), nenhum chip selecionado
const IDLE: u32 = (30 << 22) | EN;
/// DIRECT_TX: o byte sai em 4 fios (largura quad, saídas ligadas)
const QUAD_OUT: u32 = (2 << 16) | (1 << 19);

/// Mx_RFMT e Mx_WFMT: comando de 8 bits presente
const PREFIX_8: u32 = 1 << 12;
/// formato de escrita no QPI: comando, endereço e dados em 4 fios
const WFMT: u32 = 2 | (2 << 2) | (2 << 4) | (2 << 6) | (2 << 8) | PREFIX_8;
/// o de leitura tem mais 24 bits (6 ciclos) de espera antes dos dados
const RFMT: u32 = WFMT | (6 << 16);

/// O que a QMI e os dois chips responderam em modo direto.
#[derive(Clone, Copy)]
struct Probe {
    /// janela 0 (a flash) como o boot a deixou: `M0_TIMING`, `M0_RFMT`, `M0_RCMD`
    m0: [u32; 3],
    /// ID JEDEC da flash, lido pelo mesmo caminho: se ele vem certo e o da PSRAM não, o defeito
    /// está na PSRAM (solda, pino) e não neste código
    flash_id: [u8; 3],
    flash_read: bool,
    /// resposta da PSRAM ao 0x9F: fabricante, KGD e 6 bytes de EID
    psram_id: [u8; 8],
    /// a QMI não terminou uma transferência no prazo
    stuck: bool,
}

/// A conversa em modo direto. Mora na RAM (seção `.data`) e não chama nada: enquanto ela roda a
/// flash não pode ser lida, nem para buscar código.
///
/// # Safety
/// Interrupções desligadas, núcleo 1 parado, `out` válido.
#[unsafe(link_section = ".data.psram_code")]
#[inline(never)]
unsafe fn direct(out: *mut Probe, timing: u32) {
    /// voltas de espera por uma transferência (um byte leva umas 60)
    const LIMIT: u32 = 200_000;
    let mut stuck = false;

    macro_rules! pause {
        ($n:expr) => {{
            let mut k = 0;
            while k < $n {
                // leitura volátil: o compilador não pode tirar o laço
                let _ = DIRECT_CSR.read_volatile();
                k += 1;
            }
        }};
    }
    // espera a QMI parar (vale também para o fim da última leitura da flash)
    macro_rules! idle {
        () => {{
            let mut n = 0;
            while DIRECT_CSR.read_volatile() & BUSY != 0 {
                n += 1;
                if n > LIMIT {
                    stuck = true;
                    break;
                }
            }
        }};
    }
    // manda um byte e devolve o que veio nos mesmos clocks
    macro_rules! xfer {
        ($tx:expr) => {{
            DIRECT_TX.write_volatile($tx);
            let mut n = 0;
            while DIRECT_CSR.read_volatile() & RXEMPTY != 0 {
                n += 1;
                if n > LIMIT {
                    stuck = true;
                    break;
                }
            }
            DIRECT_RX.read_volatile() as u8
        }};
    }
    macro_rules! select {
        ($cs:expr) => {
            DIRECT_CSR.write_volatile(IDLE | $cs)
        };
    }
    // solta o chip e dá a ele o tempo mínimo de CE# alto (50 ns; aqui, mais de 300)
    macro_rules! release {
        () => {{
            idle!();
            DIRECT_CSR.write_volatile(IDLE);
            pause!(32);
        }};
    }

    // SAFETY: só registradores da QMI e do XIP_CTRL, e `out`, que quem chama garante.
    unsafe {
        (*out).m0[0] = M0_TIMING.read_volatile();
        (*out).m0[1] = M0_RFMT.read_volatile();
        (*out).m0[2] = M0_RCMD.read_volatile();

        DIRECT_CSR.write_volatile(IDLE);
        idle!();

        // controle: o ID da flash, se ela está aceitando comando em 1 fio (o modo em que o boot
        // a deixa); em leitura contínua um comando solto a tiraria do modo
        let rfmt = (*out).m0[1];
        if rfmt & PREFIX_8 != 0 && rfmt & 0b11 == 0 {
            select!(ASSERT_CS0N);
            xfer!(0x9F);
            (*out).flash_id[0] = xfer!(0xFF);
            (*out).flash_id[1] = xfer!(0xFF);
            (*out).flash_id[2] = xfer!(0xFF);
            release!();
            (*out).flash_read = true;
        }

        // a PSRAM não perde a alimentação num reinício: pode ter ficado no QPI da outra vez
        select!(ASSERT_CS1N);
        xfer!(QUAD_OUT | 0xF5);
        release!();
        // reset: volta ao modo de 1 fio e às opções de fábrica
        select!(ASSERT_CS1N);
        xfer!(0x66);
        release!();
        select!(ASSERT_CS1N);
        xfer!(0x99);
        release!();
        // a folha de dados pede 50 us depois do reset; aqui são mais de 200
        pause!(20_000);

        select!(ASSERT_CS1N);
        xfer!(0x9F);
        // três bytes de endereço, que o chip ignora
        xfer!(0xFF);
        xfer!(0xFF);
        xfer!(0xFF);
        let id = (&raw mut (*out).psram_id).cast::<u8>();
        let mut i = 0;
        while i < 8 {
            id.add(i).write(xfer!(0xFF));
            i += 1;
        }
        release!();

        let found = id.add(1).read() == KGD;
        if found {
            // entra no QPI: daqui em diante comando, endereço e dados vão em 4 fios
            select!(ASSERT_CS1N);
            xfer!(0x35);
            release!();
            M1_TIMING.write_volatile(timing);
            M1_RFMT.write_volatile(RFMT);
            M1_RCMD.write_volatile(0xEB);
            M1_WFMT.write_volatile(WFMT);
            M1_WCMD.write_volatile(0x38);
        }
        idle!();
        // fim do modo direto: a flash volta ao mapa de memória
        DIRECT_CSR.write_volatile(IDLE & !EN);
        if found {
            XIP_CTRL_SET.write_volatile(WRITABLE_M1);
        }
        (*out).stuck = stuck;
    }
}

/// Troca o `M1_TIMING` com a QMI parada. Na RAM e sem interrupções, como tudo que mexe nela.
///
/// # Safety
/// Interrupções desligadas e núcleo 1 parado.
#[unsafe(link_section = ".data.psram_code")]
#[inline(never)]
unsafe fn set_timing(value: u32) {
    // SAFETY: registradores da QMI.
    unsafe {
        // o chip fica selecionado por 64 ciclos depois do último acesso
        let mut n = 0;
        while DIRECT_CSR.read_volatile() & BUSY != 0 && n < 100_000 {
            n += 1;
        }
        M1_TIMING.write_volatile(value);
    }
}

/// `M1_TIMING` para o relógio do sistema e o atraso de amostragem `rxdelay` (em meios ciclos).
fn timing(sys_hz: u32, rxdelay: u32) -> u32 {
    let div = sys_hz.div_ceil(MAX_SCK_HZ);
    let mhz = sys_hz / 1_000_000;
    // CE# baixo por no máximo 8 us, em blocos de 64 ciclos (para baixo; 0 seria "sem limite")
    let max_select = (8 * mhz / 64).clamp(1, 63);
    // CE# alto por pelo menos 50 ns, em ciclos (para cima)
    let min_deselect = (50 * mhz).div_ceil(1000).min(31);
    div | (rxdelay << 8)
        | (min_deselect << 12)
        | (max_select << 17)
        | (3 << 23) // segura o CE# mais 3 ciclos depois do último clock
        | (2 << 28) // quebra a rajada a cada 1 KB
        | (1 << 30) // mantém o chip selecionado 64 ciclos, à espera de um acesso em sequência
}

/// O valor de teste da palavra `i`: diferente em cada endereço, para um endereço que cai em
/// cima de outro aparecer como erro.
const fn pattern(i: u32) -> u32 {
    (i ^ 0xA5A5_5A5A).wrapping_mul(0x9E37_79B1)
}

/// Escreve o padrão de teste em `words` palavras a partir de `base`.
///
/// # Safety
/// `base` aponta para `words` palavras que podem ser escritas.
unsafe fn fill(base: *mut u32, words: u32, flip: u32) {
    for i in 0..words {
        // SAFETY: dentro da faixa que quem chama garante.
        unsafe { base.add(i as usize).write_volatile(pattern(i) ^ flip) };
    }
}

/// Conta as palavras que não voltaram como [`fill`] escreveu.
///
/// # Safety
/// `base` aponta para `words` palavras que podem ser lidas.
unsafe fn mismatches(base: *const u32, words: u32, flip: u32) -> u32 {
    let mut errors = 0;
    for i in 0..words {
        // SAFETY: dentro da faixa que quem chama garante.
        if unsafe { base.add(i as usize).read_volatile() } != pattern(i) ^ flip {
            errors += 1;
        }
    }
    errors
}

/// Acha os atrasos de amostragem com que a leitura vem certa e devolve o do meio da maior faixa.
/// O atraso certo depende da placa (trilhas, solda) e do clock, por isso é medido e não fixo.
fn tune(sys_hz: u32, size: usize) -> ([bool; 8], Option<u32>) {
    /// blocos de 64 palavras espalhados pela memória toda
    const BLOCKS: usize = 64;
    const WORDS: u32 = 64;
    let step = size / BLOCKS;
    for b in 0..BLOCKS {
        // SAFETY: dentro da janela sem cache da PSRAM, que já aceita escrita.
        unsafe {
            fill((UNCACHED + b * step) as *mut u32, WORDS, pattern(b as u32));
        }
    }
    let mut ok = [false; 8];
    for (rxdelay, good) in ok.iter_mut().enumerate() {
        // SAFETY: o núcleo 1 ainda não ligou.
        cortex_m::interrupt::free(|_| unsafe { set_timing(timing(sys_hz, rxdelay as u32)) });
        let mut errors = 0;
        for b in 0..BLOCKS {
            // SAFETY: como acima.
            errors += unsafe {
                mismatches(
                    (UNCACHED + b * step) as *const u32,
                    WORDS,
                    pattern(b as u32),
                )
            };
        }
        *good = errors == 0;
    }
    (ok, clock::middle(&ok))
}

/// Procura a PSRAM e liga o mapa de memória dela; o que achou vai para o log. Devolve o tamanho
/// em bytes, ou 0 se ela não respondeu ou não leu certo. Chamar antes de ligar o núcleo 1.
///
/// O acerto do atraso de leitura já é um teste da solda: escreve e relê blocos espalhados pela
/// memória toda, e todo acesso usa o clock, o CE# e as quatro linhas de dados. O teste palavra
/// por palavra dos 8 MB, pelas duas janelas, rodou na placa em 30/11/2026 (0 erros) e saiu do
/// boot para ele não levar 2 s a mais.
pub fn init(sys_hz: u32) -> usize {
    // SAFETY: o GPIO 47 é só deste módulo.
    unsafe {
        let p = pac::Peripherals::steal();
        // pull-up: com o pino solto a PSRAM fica desselecionada e não atrapalha a flash
        p.PADS_BANK0.gpio(PIN_CS).write(|w| {
            w.ie()
                .set_bit()
                .pue()
                .set_bit()
                .pde()
                .clear_bit()
                .od()
                .clear_bit()
                .iso()
                .clear_bit()
        });
        p.IO_BANK0
            .gpio(PIN_CS)
            .gpio_ctrl()
            .write(|w| w.funcsel().bits(FUNC_XIP_CS1));
    }
    let div = sys_hz.div_ceil(MAX_SCK_HZ);
    let mut probe = Probe {
        m0: [0; 3],
        flash_id: [0; 3],
        flash_read: false,
        psram_id: [0; 8],
        stuck: false,
    };
    // SAFETY: interrupções desligadas e o núcleo 1 ainda não ligou.
    cortex_m::interrupt::free(|_| unsafe { direct(&mut probe, timing(sys_hz, div)) });

    log!(
        "qmi: flash timing {:08x}, formato {:08x}, comando {:08x}",
        probe.m0[0],
        probe.m0[1],
        probe.m0[2]
    );
    if probe.flash_read {
        let [a, b, c] = probe.flash_id;
        log!("qmi: id da flash {:02x} {:02x} {:02x}", a, b, c);
    } else {
        log!("qmi: id da flash nao lido (ela nao esta em modo de comando serial)");
    }
    if probe.stuck {
        log!("qmi: uma transferencia em modo direto nao terminou");
    }
    let id = probe.psram_id;
    log!(
        "psram: id {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x}",
        id[0],
        id[1],
        id[2],
        id[3],
        id[4],
        id[5],
        id[6],
        id[7]
    );
    if id[1] != KGD {
        log!("psram: nao respondeu (esperado 0d 5d no comeco do id)");
        return 0;
    }
    // os 3 bits altos do primeiro byte do EID dizem o tamanho
    let size: usize = match id[2] >> 5 {
        0 => 2 << 20,
        1 => 4 << 20,
        _ => 8 << 20,
    };
    let (ok, best) = tune(sys_hz, size);
    let marks = clock::marks(&ok);
    let marks = core::str::from_utf8(&marks).unwrap_or("?");
    let Some(rxdelay) = best else {
        log!(
            "psram: {} MB, mas nenhum atraso de leitura leu certo ({}); fica sem uso",
            size >> 20,
            marks
        );
        return 0;
    };
    // SAFETY: como acima.
    cortex_m::interrupt::free(|_| unsafe { set_timing(timing(sys_hz, rxdelay)) });
    log!(
        "psram: {} MB, clock {} MHz (sistema / {}); atrasos de leitura 0 a 7: {}; usando {}",
        size >> 20,
        sys_hz / div / 1_000_000,
        div,
        marks,
        rxdelay
    );
    size
}

/// As partes fixas do fim da PSRAM. A ROM fica no começo dela.
#[derive(Clone, Copy)]
pub struct Tail(usize);

impl Tail {
    const KB: usize = 1024;
    const SRAM: usize = 64 * Self::KB;
    const KEPT: usize = Self::SRAM + 256 * Self::KB;
    const CATALOG: usize = Self::KEPT + 128 * Self::KB;
    const TEXT: usize = Self::CATALOG + 64 * Self::KB;
    const TEXT_LEN: usize = 32 * Self::KB;
    const CHIP_MAP: usize = Self::TEXT + Self::TEXT_LEN;
    const MENU: usize = Self::CHIP_MAP + 8 * Self::KB;
    pub const SIZE: usize = Self::MENU + 80 * Self::KB;

    /// `len` é o que [`init`] devolveu; `None` se não há PSRAM.
    pub fn new(len: usize) -> Option<Self> {
        (len > Self::SIZE).then(|| Tail(BASE + len - Self::SIZE))
    }

    /// a memória do som do SNES
    pub fn aram(self) -> *mut [u8; 0x1_0000] {
        self.0 as *mut _
    }

    /// a RAM do cartucho do SNES
    pub fn sram(self) -> *mut [u8; 0x4_0000] {
        (self.0 + Self::SRAM) as *mut _
    }

    /// o mapa do SA-1, que não cabe na SRAM; o cache segura as páginas que o chip usa
    pub fn chip_map(self) -> *mut [usize; snes_core::bus::PAGES] {
        const { assert!(size_of::<[usize; snes_core::bus::PAGES]>() <= Self::MENU - Self::CHIP_MAP) };
        (self.0 + Self::CHIP_MAP) as *mut _
    }

    /// o quadro do jogo de SNES que fica guardado enquanto o menu dele está aberto
    pub fn kept(self) -> *mut snes_core::line::Screen {
        const { assert!(size_of::<snes_core::line::Screen>() <= Self::CATALOG - Self::KEPT) };
        (self.0 + Self::KEPT) as *mut _
    }

    /// onde o menu do jogo de SNES é desenhado antes de ir para cima do quadro: a memória das
    /// telas do frontend está com o jogo
    pub fn menu(self) -> *mut interface::canvas::Canvas {
        const { assert!(size_of::<interface::canvas::Canvas>() <= Self::SIZE - Self::MENU) };
        (self.0 + Self::MENU) as *mut _
    }

    /// rascunho do texto dos ajustes, que vai para o cartão
    pub fn text(self) -> *mut [u8; Self::TEXT_LEN] {
        (self.0 + Self::TEXT) as *mut _
    }

    /// a lista de jogos do cartão
    pub fn catalog(self) -> *mut crate::Catalog {
        const { assert!(size_of::<crate::Catalog>() <= Self::TEXT - Self::CATALOG) };
        (self.0 + Self::CATALOG) as *mut _
    }
}

/// A PSRAM como memória comum, pela janela com cache.
///
/// # Safety
/// `len` é o que [`init`] devolveu, e só existe uma referência destas de cada vez.
pub unsafe fn memory(len: usize) -> &'static mut [u8] {
    // SAFETY: [`init`] deixou a janela mapeada para leitura e escrita com esse tamanho.
    unsafe { core::slice::from_raw_parts_mut(BASE as *mut u8, len) }
}
