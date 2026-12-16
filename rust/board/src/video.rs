//! Vídeo DVI 640x480 a 60 Hz pelo PIO0 nos GPIO 32-39 da Waveshare RP2350-PiZero (pares TMDS em
//! 36/37, 34/35, 32/33 e o clock em 38/39, como o pico-infonesPlus). Roda inteiro no núcleo 1.
//!
//! - O PIO solta um bit TMDS por ciclo: o relógio de pixel é um décimo do relógio do sistema. Com
//!   252 MHz ele é o do 640x480 comum (25,2 MHz); no overclock a linha dura o mesmo tempo
//!   ([`line_words`]) e leva 960 pontos de imagem, com o apagamento curto ([`set_mode`]).
//! - Cada pista tem uma máquina do PIO que salta para o próximo bit (`out pc, 1`, o truque do
//!   PicoDVI): o endereço da instrução é o bit que sai, e o lado dela põe o par diferencial. Cada
//!   palavra do FIFO leva dois símbolos TMDS de 10 bits, que são dois pontos da tela: com ela
//!   dobrada, uma coluna.
//! - Os dois símbolos de uma palavra se compensam: juntos têm 10 uns e 10 zeros ([`LEVEL`]). O
//!   sinal fica balanceado sem contar disparidade, e cada cor vira uma consulta de tabela.
//! - A tela é a do frontend (`interface::canvas`): 320x240 índices numa paleta de 256 cores, que
//!   sai dobrada (640x480). No jogo, só as colunas do NES (256x240, no meio dela) vão para a linha:
//!   espalhadas pelos 640 pontos (4:3) ou, com pixel perfeito, em 512, cada uma em dois.
//! - A imagem do SNES tem 15 bits por ponto e não passa por essa tela: a linha sai direto dela
//!   ([`encode_snes`]). Só há memória para uma, e o jogo desenha o próximo quadro por cima do que
//!   está saindo, sempre atrás da varredura ([`Pace`]).
//! - Monitor que estica o 640x480 para a largura toda (16:9, 21:9): a imagem sai apertada no meio
//!   da linha, com faixas pretas dos lados, e o monitor a devolve a 4:3 ([`set_picture`]).
//! - Scanlines: em 100% as linhas ímpares da saída saem de uma linha preta pronta, sem trabalho a
//!   mais. Num nível do meio, cada linha de saída é codificada sozinha, a ímpar com as cores
//!   escurecidas ([`DIM`]).
//! - Por pista, dois canais de DMA se revezam linha a linha (um encadeia no outro); quando um
//!   termina, a interrupção aponta-o para a linha depois da seguinte. Uma linha inteira de folga.
//! - O sinal é HDMI, com som, nos dois relógios: cada apagamento horizontal leva um data island
//!   ([`interface::hdmi`]), que a interrupção escreve no buffer da linha que acabou de começar.
//! - O núcleo 1 codifica cada linha da tela num de dois buffers, duas linhas de saída à frente,
//!   numa interrupção de prioridade baixa ([`PendSV`]). Por baixo dela, no tempo que sobra, ele
//!   desenha as linhas que o jogo deixa na fila do vídeo do console ([`help`]).
//!
//! Tudo aqui é acesso direto a registrador: o `unsafe` fica isolado neste arquivo, cada bloco com
//! o seu `SAFETY`.

use crate::clock;
use core::mem::MaybeUninit;
use core::ops::Range;
use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicBool, AtomicI16, AtomicU32, Ordering};
use cortex_m_rt::exception;
use interface::canvas::{Canvas, HEIGHT, WIDTH};
use interface::hdmi::{self, Island, Packet};
use interface::menu::Menu;
use interface::video::{SCANLINES, column, game_width, h_active};
use nes_core::ppu::{H, W};
use rp235x_hal::pac;
use rp235x_hal::pac::interrupt;
use snes_core::line::Screen;

/// Pontos da imagem por linha (`interface::video::h_active`): 640, ou 960 quando a linha do
/// relógio tem lugar para eles ([`set_mode`]).
static H_ACTIVE: AtomicU32 = AtomicU32::new(h_active(false) as u32);
/// o máximo de palavras (dois pontos em cada) da imagem, e o de uma linha inteira, com o apagamento
const MAX_ACTIVE: usize = h_active(true) / 2;
const MAX_WORDS: usize = line_words(clock::MODES[clock::OVERCLOCK].hz());
/// o menor apagamento horizontal com a imagem larga, em palavras (o do CVT reduzido tem 40)
const WIDE_BLANK: usize = 40;
const _: () = assert!(MAX_ACTIVE + WIDE_BLANK <= MAX_WORDS);

/// Escolhe a largura da imagem para o relógio `sys_hz`. Antes de o vídeo ligar.
pub fn set_mode(sys_hz: u32) {
    let wide = line_words(sys_hz) >= MAX_ACTIVE + WIDE_BLANK;
    H_ACTIVE.store(h_active(wide) as u32, Ordering::Relaxed);
}

/// a linha longa está em uso (overclock)
fn wide() -> bool {
    active() == MAX_ACTIVE
}
/// O som de 44,1 kHz numa das duas larguras de linha.
struct Audio {
    /// cada linha da tela pede `step / unit` amostras
    step: u32,
    unit: u32,
    /// o relógio do som que a tela refaz: relógio dos pontos * `n` / (128 * `cts`) = 44100
    cts: u32,
    n: u32,
    /// uma amostra a cada `period.0 / period.1` ciclos do 6502: os de dois quadros
    /// (59561) pelas amostras de dois quadros
    period: (u64, u64),
}

/// 640x480 a 252 MHz: pontos a 25,2 MHz, linhas de 800, 735 amostras por quadro.
/// 960x480 a 336 MHz: pontos a 33,6 MHz, linhas de 1066, 734,54 amostras por quadro.
const AUDIO: [Audio; 2] = [
    Audio {
        step: 7,
        unit: 5,
        cts: 28_000,
        n: 6272,
        period: (59_561, 1470),
    },
    Audio {
        step: 78_351,
        unit: 56_000,
        cts: 112_000,
        n: 18_816,
        period: (59_561 * 160, 235_053),
    },
];

// as razões de `AUDIO` são as das linhas de `line_words`
const _: () = {
    let mut k = 0;
    while k < 2 {
        let sys_hz = clock::MODES[k].hz();
        let (dots, line) = (sys_hz as u64 / 10, 2 * line_words(sys_hz) as u64);
        let a = &AUDIO[k];
        assert!(a.step as u64 * dots == a.unit as u64 * 44_100 * line);
        assert!(dots * a.n as u64 == 44_100 * 128 * a.cts as u64);
        assert!(a.period.1 * 59_561 * dots == a.period.0 * 1050 * 44_100 * line);
        k += 1;
    }
};

/// O período de amostragem da APU para o som sair no passo da tela
/// ([`nes_core::nes::Nes::set_sample_period`]).
pub fn sample_period() -> (u64, u64) {
    AUDIO[usize::from(wide())].period
}

/// Amostras de som por quadro da tela, como uma fração: tantas em tantos quadros.
pub fn samples_per_frame() -> (u64, u64) {
    let (cycles, samples) = sample_period();
    (samples, 2 * cycles / 59_561)
}

/// A fila do som, do núcleo 0 para o 1.
const RING: usize = 2048;
static SOUND: [AtomicI16; RING] = [const { AtomicI16::new(0) }; RING];
/// amostras já postas e já tiradas, sem voltar a zero
static PUT: AtomicU32 = AtomicU32::new(0);
static TAKEN: AtomicU32 = AtomicU32::new(0);
/// amostras de silêncio postas por falta de som, desde que o vídeo ligou
static SILENCE: AtomicU32 = AtomicU32::new(0);

/// as palavras de uma linha, para o tratador do DMA
static WORDS: AtomicU32 = AtomicU32::new(0);

/// Põe amostras mono na fila do som. O que não couber se perde.
pub fn push_sound(samples: &[i16]) {
    let mut put = PUT.load(Ordering::Relaxed);
    let free = RING - put.wrapping_sub(TAKEN.load(Ordering::Acquire)) as usize;
    for &s in samples.iter().take(free) {
        SOUND[put as usize % RING].store(s, Ordering::Relaxed);
        put = put.wrapping_add(1);
    }
    PUT.store(put, Ordering::Release);
}

/// quantas amostras de silêncio foram postas por falta de som
pub fn silence() -> u32 {
    SILENCE.load(Ordering::Relaxed)
}

/// O que sai de som, linha a linha. Só o tratador do DMA usa.
struct Sound {
    /// a linha do pacote pronto em `island`, e as palavras depois da imagem dessa linha
    line: u32,
    island: Island,
    /// a linha leva o pacote vazio, o de [`EMPTY`] com este índice
    empty: Option<usize>,
    /// amostras devidas, em frações de `Audio::unit`
    due: u32,
    /// posição no bloco de 192 quadros do IEC 60958
    block: u32,
    frame: u32,
    /// a fila já juntou folga para o som sair sem buracos
    primed: bool,
}

/// o pacote vazio pronto, fora e dentro do pulso vertical
static mut EMPTY: [Island; 2] = [[[0; hdmi::ISLAND_WORDS]; 3]; 2];

static mut NOW: Sound = Sound {
    line: u32::MAX,
    island: [[0; hdmi::ISLAND_WORDS]; 3],
    empty: None,
    due: 0,
    block: 0,
    frame: 0,
    primed: false,
};

impl Sound {
    /// O pacote da linha `l` do quadro: os InfoFrames e o relógio no apagamento vertical, e o som
    /// quando há 4 amostras devidas. `None`: a linha leva o pacote vazio, que já está pronto.
    fn packet(&mut self, l: u32) -> Option<Packet> {
        let audio = &AUDIO[usize::from(wide())];
        self.due += audio.step;
        if l == V_ACTIVE {
            self.frame = self.frame.wrapping_add(1);
            return Some(if self.frame & 1 == 0 {
                Packet::audio_info()
            } else {
                Packet::video_info(active() == h_active(false) / 2, active() != MAX_ACTIVE)
            });
        }
        if l == V_ACTIVE + 1 {
            return Some(Packet::clock_regeneration(audio.cts, audio.n));
        }
        // montar um pacote custa caro para este núcleo: só cheios, um a cada três linhas
        if self.due < 4 * audio.unit {
            return None;
        }
        let n = 4;
        self.due -= audio.unit * n;
        let mut samples = [0i16; 4];
        let taken = TAKEN.load(Ordering::Relaxed);
        let have = PUT.load(Ordering::Acquire).wrapping_sub(taken);
        // Começa a tirar com um quadro e meio na fila: o núcleo 0 põe um quadro de uma vez, em
        // qualquer ponto do quadro de vídeo.
        self.primed = have >= n && (self.primed || have >= 1100);
        if self.primed {
            for (k, s) in samples.iter_mut().take(n as usize).enumerate() {
                *s = SOUND[(taken as usize + k) % RING].load(Ordering::Relaxed);
            }
            TAKEN.store(taken.wrapping_add(n), Ordering::Release);
        } else {
            SILENCE.store(SILENCE.load(Ordering::Relaxed) + n, Ordering::Relaxed);
        }
        let packet = Packet::audio(&samples, self.block);
        self.block = (self.block + n) % 192;
        Some(packet)
    }
}

/// palavras do island e do fim do apagamento (preâmbulo e guarda da imagem)
const ISLAND_AT: usize = 8;
const TAIL: usize = 5;

/// Escreve no apagamento da linha absoluta `abs`, na pista `lane`, o island e o fim dele. A linha
/// está saindo, e o DMA ainda está na imagem: `buffer` é de onde ele a lê.
///
/// # Safety
/// Só o tratador do DMA, com `buffer` sendo uma linha inteira (imagem e apagamento).
unsafe fn patch(abs: u32, lane: usize, buffer: *mut u32, words: usize) {
    // SAFETY: garantido por quem chama; NOW é só daqui.
    unsafe {
        let now = &mut *addr_of_mut!(NOW);
        let l = abs % V_TOTAL;
        if now.line != abs {
            now.line = abs;
            let vsync = (V_ACTIVE + V_FRONT..V_ACTIVE + V_FRONT + V_SYNC).contains(&l);
            now.empty = match now.packet(l) {
                Some(packet) => {
                    packet.encode(&mut now.island, vsync);
                    None
                }
                None => Some(usize::from(vsync)),
            };
        }
        let at = buffer.add(active() + ISLAND_AT);
        let island = match now.empty {
            Some(v) => &(*addr_of!(EMPTY))[v],
            None => &now.island,
        };
        for (k, &w) in island[lane].iter().enumerate() {
            at.add(k).write_volatile(w);
        }
        // antes de uma linha de imagem vão o preâmbulo dela (4 palavras) e a guarda (1)
        let video = (l + 1) % V_TOTAL < V_ACTIVE;
        let quiet = ctrl(
            lane,
            false,
            (V_ACTIVE + V_FRONT..V_ACTIVE + V_FRONT + V_SYNC).contains(&l),
        );
        let preamble = match lane {
            1 => word(CTRL[1], CTRL[1]),
            _ => quiet,
        };
        let tail = buffer.add(words - TAIL);
        for k in 0..TAIL - 1 {
            tail.add(k)
                .write_volatile(if video { preamble } else { quiet });
        }
        tail.add(TAIL - 1).write_volatile(if video {
            hdmi::VIDEO_GUARD[lane]
        } else {
            quiet
        });
    }
}

/// as palavras da imagem numa linha
fn active() -> usize {
    H_ACTIVE.load(Ordering::Relaxed) as usize / 2
}
/// linhas por quadro do 640x480 a 60 Hz (VESA), e quantas por segundo
const LINES_PER_SECOND: u32 = 60 * V_TOTAL;
const V_ACTIVE: u32 = 480;
const V_FRONT: u32 = 10;
const V_SYNC: u32 = 2;
const V_TOTAL: u32 = 525;
/// onde a imagem do NES começa na tela: (320 - 256) / 2
const NES_X: usize = (WIDTH - W) / 2;
/// preto da paleta do NES (os índices 0-63 da tela são as cores do NES)
const BLACK: u8 = 0x0F;

/// pinos (GPIO) das pistas 0 (azul, sincronismos), 1 (verde), 2 (vermelho) e do clock
const PIN_LANE: [u8; 3] = [36, 34, 32];
const PIN_CLOCK: u8 = 38;
/// o PIO0 enxerga os GPIO 16-47 como 0-31
const GPIO_BASE: u8 = 16;

/// símbolos de controle (C1 C0) = 00, 01, 10, 11
const CTRL: [u16; 4] = [
    0b11_0101_0100,
    0b00_1010_1011,
    0b01_0101_0100,
    0b10_1010_1011,
];

/// As duas telas do frontend: a mostrada (índices da paleta) e o rascunho dele. Com um jogo de SNES,
/// a imagem dele fica no lugar ([`snes_screen`]), e uma parte do código do console depois dela
/// (`memory.x`).
#[repr(C)]
struct Screens {
    /// O núcleo 0 escreve só a partir da linha 480 da saída (ver [`show_nes`] e [`show_canvas`]);
    /// o núcleo 1 só volta a ler na linha 520.
    display: [[u8; WIDTH]; HEIGHT],
    canvas: Canvas,
}
#[unsafe(link_section = ".image")]
static mut IMAGE: MaybeUninit<Screens> = MaybeUninit::uninit();

fn display() -> *mut [[u8; WIDTH]; HEIGHT] {
    // SAFETY: só o endereço.
    unsafe { &raw mut (*addr_of_mut!(IMAGE).cast::<Screens>()).display }
}

/// O rascunho do frontend.
pub fn canvas() -> *mut Canvas {
    // SAFETY: só o endereço.
    unsafe { &raw mut (*addr_of_mut!(IMAGE).cast::<Screens>()).canvas }
}

/// A imagem do SNES. Só pode ser escrita com a tela em [`Show::Black`] ou [`Show::Snes`].
pub fn snes_screen() -> *mut Screen {
    addr_of_mut!(IMAGE).cast()
}

/// O que sai no vídeo. O núcleo 1 confere a cada quadro.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    Menu,
    Nes,
    Snes,
    /// nada: a memória da imagem está trocando de uso
    Black,
}
static SHOW: AtomicU32 = AtomicU32::new(Show::Menu as u32);

fn set_show(show: Show) {
    SHOW.store(show as u32, Ordering::Release);
}

/// a primeira linha da tela com a imagem do SNES, e quantas ela tem (224 ou 239)
static SNES_ROWS: [AtomicU32; 2] = [AtomicU32::new(8), AtomicU32::new(224)];
/// buffers de linha: [buffer][pista][palavra]
static mut LINES: [[[u32; MAX_WORDS]; 3]; 2] = [[[0; MAX_WORDS]; 3]; 2];
/// Linha de apagamento vertical e linha de sincronismo vertical da pista 0, a que leva os
/// sincronismos.
static mut BLANK: [u32; MAX_WORDS] = [0; MAX_WORDS];
static mut VSYNC: [u32; MAX_WORDS] = [0; MAX_WORDS];
/// A linha preta das scanlines, com o apagamento de uma linha de imagem: uma para a pista 0, a
/// dos sincronismos, e uma para as outras duas.
static mut DARK: [[u32; MAX_WORDS]; 3] = [[0; MAX_WORDS]; 3];
/// As pistas 1 e 2 também levam o island no apagamento vertical, e precisam da linha toda.
static mut BLANK12: [[u32; MAX_WORDS]; 2] = [[0; MAX_WORDS]; 2];
/// de onde cada canal de DMA está lendo
static mut SOURCE: [u32; 6] = [0; 6];
/// cor da paleta (256) -> palavra de cada pista, com o mesmo símbolo duas vezes
static mut COLOR: [[[u32; 3]; 256]; 2] = [[[0; 3]; 256]; 2];
/// Os 32 níveis de cor do SNES, iguais para as três pistas: com as cores cheias e com as das linhas
/// escurecidas, nas duas ordens de [`COLOR`].
static mut LEVEL15: [[[u32; 32]; 2]; 2] = [[[0; 32]; 2]; 2];

/// A palavra com os dois pontos em ordem trocada. Os dois pontos de uma palavra diferem em um
/// nível de cor, e sempre na mesma ordem isso vira listras verticais finas na tela; a segunda
/// tabela de [`COLOR`] tem a ordem trocada, e alternar as duas por linha e por quadro
/// ([`encode_row`]) faz a diferença sumir na média.
const fn swapped(w: u32) -> u32 {
    w >> 10 | (w & FIRST) << 10
}
const _: () = assert!(swapped(word(0x155, 0x2AA)) == word(0x2AA, 0x155));
/// Quantos pontos da linha de saída ocupam os menus e o jogo (ver [`set_picture`]); o núcleo 1
/// confere a cada quadro.
static IMAGE_W: AtomicU32 = AtomicU32::new(h_active(false) as u32);
static GAME_W: AtomicU32 = AtomicU32::new(h_active(false) as u32);
/// As scanlines no máximo: as linhas ímpares saem da linha preta pronta.
static BLACK_LINES: AtomicBool = AtomicBool::new(false);
/// As scanlines num nível do meio. `DIMMED` é o pedido do menu, e `FINE` o que o quadro em curso
/// faz: cada linha de saída codificada no buffer da paridade dela, um só de antecedência.
static DIMMED: AtomicBool = AtomicBool::new(false);
static FINE: AtomicBool = AtomicBool::new(false);
/// o nível das scanlines, índice de `video::SCANLINES`
static LEVEL_OF_LINES: AtomicU32 = AtomicU32::new(0);
/// As cores das linhas ímpares, nas duas ordens de [`COLOR`], e a paleta de onde elas saem. A
/// tela só usa as cores do NES (0-63) e as poucas do tema (a partir de 64), todas abaixo de 128.
const DIM_COLORS: usize = 128;
static mut DIM: [[[u32; 3]; DIM_COLORS]; 2] = [[[0; 3]; DIM_COLORS]; 2];
static mut PALETTE: [[u8; 3]; DIM_COLORS] = [[0; 3]; DIM_COLORS];

/// Refaz [`DIM`] com a paleta e o nível de agora.
// fora da RAM: só roda quando os ajustes mudam
#[inline(never)]
#[unsafe(link_section = ".text.settings.build_dim")]
fn build_dim() {
    let most = SCANLINES.len() - 1;
    let left = most - (LEVEL_OF_LINES.load(Ordering::Relaxed) as usize).min(most);
    // SAFETY: só o núcleo 0 escreve (e o 1 antes de o vídeo ligar); o que o núcleo 1 lê no meio
    // são cores válidas.
    let ([straight, flipped], palette) = unsafe { (&mut *addr_of_mut!(DIM), &*addr_of!(PALETTE)) };
    for ((out, back), rgb) in straight.iter_mut().zip(flipped).zip(palette) {
        let level = |c: usize| LEVEL[usize::from(rgb[c]) * left / most];
        // pista 0 = azul, 1 = verde, 2 = vermelho
        *out = [level(2), level(1), level(0)];
        *back = out.map(swapped);
    }
    // SAFETY: como acima.
    let shades = unsafe { &mut *addr_of_mut!(LEVEL15) };
    for ([straight, flipped], left) in shades.iter_mut().zip([most, left]) {
        for (v, (out, back)) in straight.iter_mut().zip(flipped).enumerate() {
            *out = LEVEL[(v << 3 | v >> 2) * left / most];
            *back = swapped(*out);
        }
    }
}

/// linha de tela (contagem absoluta, sem voltar a zero) que está saindo agora
static LINE: AtomicU32 = AtomicU32::new(0);
/// linha absoluta que cada canal de DMA vai mandar na próxima vez
static mut NEXT: [u32; 6] = [0; 6];
/// linhas da tela que ficaram prontas tarde demais (saíram com o conteúdo de duas antes)
static LATE: AtomicU32 = AtomicU32::new(0);

/// Símbolo TMDS do valor `d`, sempre com os bits 8 e 9 diferentes um do outro.
const fn tmds(d: u8) -> u16 {
    let n1 = d.count_ones();
    let xnor = n1 > 4 || (n1 == 4 && d & 1 == 0);
    let mut q = (d & 1) as u16;
    let mut i = 1;
    while i < 8 {
        q |= ((q >> (i - 1) ^ (d >> i) as u16 ^ xnor as u16) & 1) << i;
        i += 1;
    }
    if xnor { !q & 0xFF | 0x200 } else { q | 0x100 }
}

/// Uma palavra do FIFO com os símbolos de dois pontos. O primeiro a sair fica nos bits de baixo
/// ([`FIRST`]).
const fn word(first: u16, second: u16) -> u32 {
    first as u32 | (second as u32) << 10
}
/// os bits do primeiro dos dois pontos de uma palavra
const FIRST: u32 = 0x3FF;

/// A palavra de cada nível de cor (0-255), calculada na compilação: trocar a paleta é só consulta.
/// O segundo símbolo é o primeiro com os 8 bits de dados trocados, que é o código do valor com o
/// bit mais baixo trocado: um nível de diferença, que não se vê.
const LEVEL: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut v = 0;
    while v < 256 {
        let sym = tmds(v as u8);
        t[v] = word(sym, sym ^ 0xFF);
        // dez uns e dez zeros
        assert!(t[v].count_ones() == 10);
        v += 1;
    }
    t
};

/// Quantas palavras dura uma linha com o relógio do sistema em `sys_hz`. A 252 MHz são os 800
/// pontos do padrão; com mais relógio cabem mais pontos na mesma duração, todos apagados.
const fn line_words(sys_hz: u32) -> usize {
    // 10 bits por ponto, 2 pontos por palavra, arredondado
    let per_second = 20 * LINES_PER_SECOND;
    ((sys_hz + per_second / 2) / per_second) as usize
}

/// Refaz a tabela de cores a partir de uma paleta RGB.
///
/// # Safety
/// O núcleo 1 não pode estar lendo COLOR: antes do vídeo ligar, ou entre as linhas 480 e 519.
unsafe fn set_palette(p: &[[u8; 3]; 256]) {
    // SAFETY: garantido por quem chama.
    let color = unsafe { &mut *core::ptr::addr_of_mut!(COLOR) };
    let [straight, flipped] = color;
    for ((c, s), rgb) in straight.iter_mut().zip(flipped).zip(p) {
        // pista 0 = azul, 1 = verde, 2 = vermelho
        *c = [
            LEVEL[usize::from(rgb[2])],
            LEVEL[usize::from(rgb[1])],
            LEVEL[usize::from(rgb[0])],
        ];
        *s = c.map(swapped);
    }
    // SAFETY: como acima.
    unsafe { (&mut *addr_of_mut!(PALETTE)).copy_from_slice(&p[..DIM_COLORS]) };
    build_dim();
}

/// Controle da pista `lane` com os sincronismos no nível dado (true = pulso, polaridade negativa).
fn ctrl(lane: usize, hsync: bool, vsync: bool) -> u32 {
    if lane == 0 {
        let sym = CTRL[usize::from(!vsync) << 1 | usize::from(!hsync)];
        word(sym, sym)
    } else {
        word(CTRL[0], CTRL[0])
    }
}

/// Fim da linha (apagamento horizontal), depois dos pontos da imagem. A borda e o pulso são a
/// mesma parte da linha que no 640x480 comum (16 e 96 de 800 pontos); o resto fica depois. Com a
/// imagem larga o apagamento é curto: 16 pontos de borda, que o preâmbulo do island pede, e 44 de
/// pulso, onde o island cabe inteiro.
#[inline(never)]
fn hblank(line: &mut [u32], active: usize, lane: usize, vsync: bool) {
    let (front, pulse) = if active == MAX_ACTIVE {
        (8, 22)
    } else {
        (line.len() / 50, line.len() * 3 / 25)
    };
    let sync = front..front + pulse;
    for (i, w) in line[active..].iter_mut().enumerate() {
        *w = ctrl(lane, sync.contains(&i), vsync);
    }
}

/// Monta as tabelas e as linhas fixas, com `words` palavras por linha.
fn build_tables(words: usize) {
    // SAFETY: isto roda antes do vídeo ligar; o núcleo 0 só escreve na tela depois da linha 480,
    // que ainda não passou.
    unsafe {
        set_palette(&interface::theme::default_palette());
        for l in (*display()).iter_mut() {
            l.fill(BLACK);
        }
    }
    build_lines(words);
}

/// As linhas fixas e o apagamento de todos os buffers de linha, para a largura de [`active`].
/// Com o vídeo ligado (troca de largura) saem umas linhas erradas, num quadro em que o monitor
/// já perde o sinal de qualquer jeito.
// roda uma vez: embutida em `run` ela cresce 2,5 KB na RAM, que é a pilha do núcleo 0
#[inline(never)]
#[unsafe(link_section = ".text.boot.build_lines")]
fn build_lines(words: usize) {
    let black = LEVEL[0];
    let active = active();
    // SAFETY: só o núcleo 1 escreve nestes buffers; o DMA pode ler uma linha pela metade (acima).
    unsafe {
        let lines = &mut *core::ptr::addr_of_mut!(LINES);
        for buf in lines.iter_mut() {
            for (lane, line) in buf.iter_mut().enumerate() {
                line[..active].fill(black);
                hblank(&mut line[..words], active, lane, false);
            }
        }
        for (lane, line) in (*core::ptr::addr_of_mut!(DARK)).iter_mut().enumerate() {
            line[..active].fill(black);
            hblank(&mut line[..words], active, lane, false);
        }
        for (k, line) in (*addr_of_mut!(BLANK12)).iter_mut().enumerate() {
            line[..active].fill(ctrl(k + 1, false, false));
            hblank(&mut line[..words], active, k + 1, false);
        }
        let blank = &mut *core::ptr::addr_of_mut!(BLANK);
        let vsync = &mut *core::ptr::addr_of_mut!(VSYNC);
        for (line, on) in [(blank, false), (vsync, true)] {
            line[..active].fill(ctrl(0, false, on));
            hblank(&mut line[..words], active, 0, on);
        }
        // o preâmbulo do island, nas pistas 1 e 2: os 8 pontos antes do pulso horizontal
        let preamble = word(CTRL[1], CTRL[1]);
        let lines = &mut *addr_of_mut!(LINES);
        let dark = &mut *addr_of_mut!(DARK);
        let blank = &mut *addr_of_mut!(BLANK12);
        let lanes = lines
            .iter_mut()
            .flat_map(|b| &mut b[1..])
            .chain(&mut dark[1..])
            .map(|l| &mut l[..])
            .chain(blank.iter_mut().map(|l| &mut l[..]));
        for line in lanes {
            line[active + ISLAND_AT / 2..active + ISLAND_AT].fill(preamble);
        }
    }
}

/// De onde o DMA da pista `lane` tira a linha absoluta `abs`: o endereço, e se ele anda (`false`:
/// a mesma palavra a linha toda).
fn line_source(abs: u32, lane: usize) -> (u32, bool) {
    let l = abs % V_TOTAL;
    // SAFETY: só se tira o endereço; o conteúdo é escrito pelo núcleo 1 fora da janela de leitura.
    unsafe {
        if l < V_ACTIVE
            && l % 2 == 1
            && BLACK_LINES.load(Ordering::Relaxed)
            && !FINE.load(Ordering::Relaxed)
        {
            (core::ptr::addr_of!(DARK[lane]) as u32, true)
        } else if l < V_ACTIVE {
            let buffer = if FINE.load(Ordering::Relaxed) {
                l & 1
            } else {
                (l / 2) & 1
            };
            let line = core::ptr::addr_of!(LINES[buffer as usize][lane]);
            (line as u32, true)
        } else if lane != 0 {
            (core::ptr::addr_of!(BLANK12[lane - 1]) as u32, true)
        } else if (V_ACTIVE + V_FRONT..V_ACTIVE + V_FRONT + V_SYNC).contains(&l) {
            (core::ptr::addr_of!(VSYNC) as u32, true)
        } else {
            (core::ptr::addr_of!(BLANK) as u32, true)
        }
    }
}

/// Prepara o canal de DMA `ch`, parado, para a linha absoluta `abs`.
///
/// # Safety
/// Só o núcleo 1, e só com o canal parado.
unsafe fn aim(dma: &pac::dma::RegisterBlock, ch: usize, abs: u32) {
    let lane = ch / 2;
    let (addr, moves) = line_source(abs, lane);
    let c = dma.ch(ch);
    // SAFETY: só o núcleo 1 usa SOURCE.
    unsafe { SOURCE[ch] = addr };
    // SAFETY: garantido por quem chama; o registrador `al1_ctrl` não dispara o canal.
    unsafe {
        c.ch_read_addr().write(|w| w.bits(addr));
        c.ch_al1_ctrl().write(|w| {
            w.en()
                .set_bit()
                .high_priority()
                .set_bit()
                .data_size()
                .size_word()
                .incr_read()
                .bit(moves)
                .incr_write()
                .clear_bit()
                // os dois canais da pista se revezam: cada um encadeia no outro
                .chain_to()
                .bits((ch ^ 1) as u8)
                .treq_sel()
                .bits(lane as u8) // DREQ_PIO0_TX0 + pista
        });
    }
}

/// Onde a tela entra na linha de saída. Só o núcleo 1 usa.
struct Layout {
    /// as palavras da linha que a imagem ocupa
    image: Range<usize>,
    /// cada palavra é uma coluna inteira da tela, a partir desta; `None`: usa a tabela
    doubled: Option<usize>,
    /// a coluna da tela em cada um dos dois pontos de cada palavra
    columns: [[u16; 2]; MAX_ACTIVE],
}

impl Layout {
    const EMPTY: Layout = Layout {
        image: 0..0,
        doubled: None,
        columns: [[0; 2]; MAX_ACTIVE],
    };

    /// Põe as `view` colunas do meio da tela em `width` pontos da linha. Refaz a tabela no lugar:
    /// cópias dela estouram a pilha do núcleo 1.
    fn set(&mut self, width: u32, view: usize) {
        let active = active();
        let words = (width as usize).clamp(WIDTH, 2 * active) / 2;
        let first = (WIDTH - view) / 2;
        for (k, word) in self.columns[..words].iter_mut().enumerate() {
            *word = [2 * k, 2 * k + 1].map(|x| (first + column(x, 2 * words, view)) as u16);
        }
        let x0 = (active - words) / 2;
        self.image = x0..x0 + words;
        self.doubled = (words == view).then_some(first);
    }
}

/// Refaz os dois: o do frontend, com a tela inteira, e o do jogo, só com as colunas do NES.
fn set_layouts(layouts: &mut [Layout; 2], [menu, game]: [u32; 2]) {
    layouts[0].set(menu, WIDTH);
    layouts[1].set(game, W);
}

/// As larguras pedidas por [`set_picture`].
fn widths() -> [u32; 2] {
    [&IMAGE_W, &GAME_W].map(|w| w.load(Ordering::Relaxed))
}

/// Pinta de preto, nos dois buffers de linha, o que fica fora da imagem.
///
/// # Safety
/// Nenhum buffer de linha pode estar saindo: antes do vídeo ligar ou no apagamento vertical.
unsafe fn clear_sides(layout: &Layout) {
    let black = LEVEL[0];
    // SAFETY: garantido por quem chama.
    let lines = unsafe { &mut *core::ptr::addr_of_mut!(LINES) };
    for lane in lines.iter_mut().flatten() {
        lane[..layout.image.start].fill(black);
        lane[layout.image.end..active()].fill(black);
    }
}

/// Codifica a linha `row` da tela no buffer de linha `buffer`, com as colunas onde `layout` manda;
/// `dim` pede as cores escurecidas de [`DIM`]. `frame` é o número do quadro: com a linha, escolhe a
/// ordem dos dois pontos de cada palavra ([`swapped`]).
// Sem inline: é chamada em vários lugares, e cada cópia a mais sai da pilha do núcleo 0 (as duas
// dividem a RAM).
#[inline(never)]
fn encode_row(row: usize, buffer: usize, layout: &Layout, frame: u32, dim: bool) {
    // SAFETY: o buffer não está saindo agora (ver `Encoder`), e a tela, COLOR e DIM só são escritos
    // pelo núcleo 0 quando este não os lê, ou com cores válidas.
    unsafe {
        let order = (row ^ frame as usize) & 1;
        let (color, limit): (&[[u32; 3]], u8) = if dim {
            (&(&*addr_of!(DIM))[order], (DIM_COLORS - 1) as u8)
        } else {
            (&(&*addr_of!(COLOR))[order], u8::MAX)
        };
        let src = &(*display())[row];
        let lines = &mut (*addr_of_mut!(LINES))[buffer];
        let [b, g, r] = lines;
        let image = layout.image.clone();
        let out = b[image.clone()]
            .iter_mut()
            .zip(&mut g[image.clone()])
            .zip(&mut r[image]);
        if let Some(first) = layout.doubled {
            for (((b, g), r), &c) in out.zip(&src[first..]) {
                [*b, *g, *r] = color[usize::from(c & limit)];
            }
        } else {
            for (((b, g), r), &[x, y]) in out.zip(&layout.columns) {
                // SAFETY: `columns` só tem colunas da tela (`Layout::set`), e `limit` é o último
                // índice da tabela de cores em uso.
                let first =
                    color.get_unchecked(usize::from(*src.get_unchecked(usize::from(x)) & limit));
                if x == y {
                    // os dois pontos da mesma coluna: a palavra pronta
                    [*b, *g, *r] = *first;
                    continue;
                }
                let second =
                    color.get_unchecked(usize::from(*src.get_unchecked(usize::from(y)) & limit));
                let mix = |lane: usize| first[lane] & FIRST | second[lane] & !FIRST;
                [*b, *g, *r] = [mix(0), mix(1), mix(2)];
            }
        }
    }
}

/// [`encode_row`] para a imagem do SNES.
#[inline(never)]
fn encode_snes(row: usize, buffer: usize, layout: &Layout, frame: u32, dim: bool) {
    let [top, rows] = [0, 1].map(|k: usize| SNES_ROWS[k].load(Ordering::Relaxed) as usize);
    let Some(row) = row
        .checked_sub(top)
        .filter(|&r| r < rows.min(snes_core::line::H))
    else {
        encode_black(buffer, layout);
        return;
    };
    // SAFETY: o buffer não está saindo agora, e o jogo só volta a escrever nesta linha da imagem
    // depois de ela ser codificada (`Pace`).
    unsafe {
        let order = (row ^ frame as usize) & 1;
        let level = &(*addr_of!(LEVEL15))[usize::from(dim)][order];
        let src = &(*snes_screen()).px[row];
        // pista 0 = azul, 1 = verde, 2 = vermelho
        let three = |x: usize| {
            let c = usize::from(*src.get_unchecked(x));
            [level[c >> 10 & 31], level[c >> 5 & 31], level[c & 31]]
        };
        let [b, g, r] = &mut (*addr_of_mut!(LINES))[buffer];
        let image = layout.image.clone();
        let out = b[image.clone()]
            .iter_mut()
            .zip(&mut g[image.clone()])
            .zip(&mut r[image]);
        if layout.doubled.is_some() {
            for (((b, g), r), x) in out.zip(0..W) {
                [*b, *g, *r] = three(x);
            }
            return;
        }
        // cada coluna é convertida uma vez só: a segunda de uma palavra é a primeira da seguinte,
        // ou a de antes dela
        let (mut at, mut held) = (0, three(0));
        for (((b, g), r), &[x, y]) in out.zip(&layout.columns) {
            // SAFETY: `columns` só tem as colunas do jogo (`Layout::set`), de NES_X a NES_X + 255
            let (x, y) = (usize::from(x) - NES_X, usize::from(y) - NES_X);
            if x != at {
                (at, held) = (x, three(x));
            }
            if x == y {
                [*b, *g, *r] = held;
                continue;
            }
            let second = three(y);
            let mix = |lane: usize| held[lane] & FIRST | second[lane] & !FIRST;
            [*b, *g, *r] = [mix(0), mix(1), mix(2)];
            (at, held) = (y, second);
        }
    }
}

/// Uma linha preta no buffer de linha `buffer`.
#[inline(never)]
fn encode_black(buffer: usize, layout: &Layout) {
    // SAFETY: o buffer não está saindo agora.
    for lane in unsafe { &mut (*addr_of_mut!(LINES))[buffer] } {
        lane[layout.image.clone()].fill(LEVEL[0]);
    }
}

/// Configura PIO0 e DMA, com linhas de `words` palavras, e liga o vídeo. Roda no núcleo 1.
#[inline(never)]
#[unsafe(link_section = ".text.boot.start")]
fn start(words: usize) {
    // SAFETY: o núcleo 1 é dono do PIO0, dos canais de DMA 0-5 e dos pinos 32-39 (o núcleo 0 não
    // os toca); os registradores são escritos como o datasheet manda, com o PIO e o DMA parados.
    unsafe {
        let p = pac::Peripherals::steal();
        let resets = &p.RESETS;
        resets
            .reset()
            .modify(|_, w| w.pio0().clear_bit().dma().clear_bit());
        while resets.reset_done().read().pio0().bit_is_clear()
            || resets.reset_done().read().dma().bit_is_clear()
        {}

        // pinos 32-39: função PIO0, saída rápida e forte
        for gpio in 32..40usize {
            p.PADS_BANK0.gpio(gpio).write(|w| {
                w.drive()
                    ._12m_a()
                    .slewfast()
                    .set_bit()
                    .ie()
                    .clear_bit()
                    .iso()
                    .clear_bit()
            });
            p.IO_BANK0
                .gpio(gpio)
                .gpio_ctrl()
                .write(|w| w.funcsel().bits(6)); // F6 = PIO0
        }

        let pio = &p.PIO0;
        pio.ctrl().write(|w| w.bits(0));
        pio.gpiobase().write(|w| w.bits(u32::from(GPIO_BASE)));
        // Pistas, nas instruções 0 e 1: `out pc, 1` com o lado 10 na 0 e 01 na 1. O bit que sai é
        // o endereço da próxima, e o lado dela é o par diferencial desse bit (o primeiro pino é o
        // positivo).
        // Relógio, nas 2 e 3: `set pins, 01 [4]`, `set pins, 10 [4]`.
        for (at, code) in [0x70A1, 0x68A1, 0xE401, 0xE402].into_iter().enumerate() {
            pio.instr_mem(at).write(|w| w.bits(code));
        }
        #[expect(
            clippy::needless_range_loop,
            reason = "sm é o número da máquina do PIO"
        )]
        for sm in 0..4usize {
            let s = pio.sm(sm);
            s.sm_clkdiv().write(|w| w.bits(1 << 16));
            let (pin, lane, wrap_bottom, wrap_top, start) = if sm < 3 {
                (PIN_LANE[sm] - GPIO_BASE, true, 0u32, 1u32, 0u32)
            } else {
                (PIN_CLOCK - GPIO_BASE, false, 2, 3, 2)
            };
            s.sm_execctrl()
                .write(|w| w.bits((wrap_top << 12) | (wrap_bottom << 7)));
            // saída para a direita, autopull com 20 bits, FIFO de transmissão dobrado
            s.sm_shiftctrl()
                .write(|w| w.bits((1 << 30) | (20 << 25) | (1 << 19) | (1 << 17)));
            let pin = u32::from(pin);
            // pistas: 2 pinos de lado (SIDESET); relógio: 2 pinos de SET
            let pinctrl = if lane {
                (2 << 29) | (pin << 10)
            } else {
                (2 << 26) | (pin << 5)
            };
            // direção dos 2 pinos: `set pindirs, 3` com a base de SET neles
            s.sm_pinctrl().write(|w| w.bits((2 << 26) | (pin << 5)));
            s.sm_instr().write(|w| w.bits(0xE083));
            s.sm_pinctrl().write(|w| w.bits(pinctrl));
            s.sm_instr().write(|w| w.bits(start)); // jmp para o começo do programa
        }

        // DMA: canais 2*pista e 2*pista+1 se revezam
        let dma = &p.DMA;
        for lane in 0..3usize {
            for k in 0..2usize {
                let ch = lane * 2 + k;
                let c = dma.ch(ch);
                c.ch_write_addr()
                    .write(|w| w.bits(pio.txf(lane).as_ptr() as u32));
                c.ch_trans_count().write(|w| w.bits(words as u32));
                aim(dma, ch, k as u32);
                NEXT[ch] = k as u32 + 2;
            }
        }
        dma.inte0().write(|w| w.bits(0b11_1111));
        LINE.store(0, Ordering::Relaxed);
        // dispara os canais da linha 0; os FIFOs enchem antes das máquinas andarem
        dma.multi_chan_trigger().write(|w| w.bits(0b01_0101));
        while (0..3).any(|sm| pio.fstat().read().bits() & (1 << (16 + sm)) == 0) {} // TX cheio
        // liga as 4 máquinas juntas (enable + restart + divisor)
        pio.ctrl().write(|w| w.bits(0xF | (0xF << 4) | (0xF << 8)));
        cortex_m::peripheral::NVIC::unmask(pac::Interrupt::DMA_IRQ_0);
    }
}

#[interrupt]
fn DMA_IRQ_0() {
    // SAFETY: só este tratador (núcleo 1) escreve NEXT e os endereços dos canais parados; um canal
    // que acabou de terminar está parado até o parceiro encadear nele, uma linha inteira depois.
    unsafe {
        let p = pac::Peripherals::steal();
        let dma = &p.DMA;
        let done = dma.ints0().read().bits() & 0b11_1111;
        dma.ints0().write(|w| w.bits(done));
        let next = &mut *core::ptr::addr_of_mut!(NEXT);
        for ch in 0..6usize {
            if done & (1 << ch) != 0 {
                if ch / 2 == 0 {
                    // a linha que este canal acabou de mandar + 1 é a que sai agora
                    LINE.store(next[ch] - 1, Ordering::Release);
                    cortex_m::peripheral::SCB::set_pendsv();
                }
                // a linha que o parceiro deste canal está mandando agora
                let (now, buffer) = (next[ch] - 1, SOURCE[ch ^ 1]);
                aim(dma, ch, next[ch]);
                next[ch] += 2;
                patch(
                    now,
                    ch / 2,
                    buffer as *mut u32,
                    WORDS.load(Ordering::Relaxed) as usize,
                );
            }
        }
    }
}

/// De qual console o núcleo 1 desenha linhas no tempo que sobra do vídeo.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Rest,
    Nes,
    Snes,
}
/// o que o núcleo 0 pediu, e o que o núcleo 1 está fazendo
static WORK: AtomicU32 = AtomicU32::new(Work::Rest as u32);
static DOING: AtomicU32 = AtomicU32::new(u32::MAX);

/// Troca o trabalho do núcleo 1 e espera ele largar o anterior: o código dos consoles e a memória
/// deles só podem mudar em [`Work::Rest`]. A fila do console tem que estar vazia.
pub fn set_work(work: Work) {
    WORK.store(work as u32, Ordering::SeqCst);
    while DOING.load(Ordering::SeqCst) != work as u32 {
        core::hint::spin_loop();
    }
}

/// O laço do núcleo 1 por baixo das interrupções do vídeo.
#[inline(never)]
fn help() -> ! {
    loop {
        let work = WORK.load(Ordering::SeqCst);
        DOING.store(work, Ordering::SeqCst);
        if work == Work::Nes as u32 {
            draw_nes_line();
        } else if work == Work::Snes as u32 {
            // SAFETY: em `Work::Snes` o console existe, e este é o pintor deste núcleo.
            unsafe {
                let ram = crate::console::snes_ram();
                let snes = (&raw const (*ram).snes).cast::<snes_core::Snes>();
                let painter = &mut (*ram).painter;
                snes_core::ppu::Ppu::help_other(&raw const (*snes).bus.ppu, painter);
            }
        }
    }
}

/// Desenha uma linha do NES, se há alguma na fila da PPU ([`nes_core::line::Queue`]): é a parte
/// do console que roda neste núcleo. Uma linha leva menos de 10 us.
fn draw_nes_line() {
    // SAFETY: só campos da PPU, um a um, e nunca a PPU inteira, que o núcleo 0 está usando. A
    // fila é feita para dois núcleos. Enquanto há linha nela o núcleo 0 não escreve `vram`,
    // `bg_lut` nem `palette` (ver `Ppu::settle`), e a linha de `fb` que sai daqui é só desta
    // linha da fila: ele só volta a tocar nela depois do `finish`.
    unsafe {
        let ppu = addr_of_mut!(crate::console::NES.bus.ppu);
        let queue = &*addr_of!((*ppu).queue);
        let Some(line) = queue.next() else { return };
        let out = &mut *addr_of_mut!((*ppu).fb[line.row()]);
        line.draw(
            &*addr_of!((*ppu).vram),
            &*addr_of!((*ppu).bg_lut),
            &*addr_of!((*ppu).palette),
            out,
        );
        queue.finish();
    }
}

/// O que a codificação das linhas guarda de uma interrupção para a outra. Só o núcleo 1 usa.
struct Encoder {
    /// o quadro de tela e a linha absoluta em que ele começa
    frame: u32,
    base: u32,
    /// A próxima linha a codificar: da tela, ou da saída com `fine`. A 0 são as duas primeiras
    /// juntas, feitas no fim do apagamento.
    next: u32,
    fine: bool,
    sizes: [u32; 2],
    layouts: [Layout; 2],
    show: u32,
}

#[unsafe(link_section = ".sram4")]
static mut ENCODER: MaybeUninit<Encoder> = MaybeUninit::uninit();

impl Encoder {
    /// A linha absoluta em que o buffer da próxima fica livre.
    fn due(&self) -> u32 {
        if self.next == 0 {
            // o núcleo 0 copia a tela antes disto
            self.base - 5
        } else if self.fine {
            // linha a linha: o buffer da linha l fica livre quando a tela passa para a l-1
            self.base + self.next - 1
        } else {
            // o buffer da linha k da tela fica livre quando a varredura chega na 2k-2
            self.base + 2 * self.next - 2
        }
    }

    fn encode(&self, row: u32, buffer: u32, dim: bool) {
        let (row, buffer) = (row as usize, buffer as usize);
        let layout = &self.layouts[usize::from(self.show != Show::Menu as u32)];
        if self.show == Show::Snes as u32 {
            encode_snes(row, buffer, layout, self.frame, dim);
        } else if self.show == Show::Black as u32 {
            encode_black(buffer, layout);
        } else {
            encode_row(row, buffer, layout, self.frame, dim);
        }
    }

    fn step(&mut self) {
        let next = self.next;
        if next == 0 {
            // troca de tela ou de ajuste: só aqui, com os buffers de linha parados. O jogo pode
            // ser mais estreito que os menus, e o que sobra dos lados volta a ser preto.
            let now = (widths(), SHOW.load(Ordering::Acquire));
            if now != (self.sizes, self.show) {
                if now.0 != self.sizes {
                    set_layouts(&mut self.layouts, now.0);
                }
                (self.sizes, self.show) = now;
                // SAFETY: no apagamento vertical nenhum buffer de linha está saindo.
                unsafe { clear_sides(&self.layouts[usize::from(now.1 != Show::Menu as u32)]) };
            }
            self.fine = DIMMED.load(Ordering::Relaxed);
            FINE.store(self.fine, Ordering::Relaxed);
            self.encode(0, 0, false);
            self.encode(u32::from(!self.fine), 1, self.fine);
            self.next = 2;
            return;
        }
        let (out, last) = if self.fine {
            self.encode(next / 2, next & 1, next & 1 == 1);
            (self.base + next, V_ACTIVE)
        } else {
            self.encode(next, next & 1, false);
            (self.base + 2 * next, HEIGHT as u32)
        };
        if LINE.load(Ordering::Acquire).wrapping_sub(out) as i32 >= 0 {
            LATE.store(LATE.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
        self.next = next + 1;
        if self.next == last {
            self.next = 0;
            self.frame = self.frame.wrapping_add(1);
            self.base = self.base.wrapping_add(V_TOTAL);
        }
    }
}

/// Codifica as linhas da tela cujo buffer já está livre. O tratador do DMA a pede a cada linha de
/// saída; ela interrompe o desenho dos jogos, e ele a interrompe.
#[exception]
fn PendSV() {
    // SAFETY: só este tratador usa ENCODER depois de o vídeo ligar, e só o núcleo 1 o chama.
    let encoder = unsafe { (*addr_of_mut!(ENCODER)).assume_init_mut() };
    while LINE.load(Ordering::Acquire).wrapping_sub(encoder.due()) as i32 >= 0 {
        encoder.step();
    }
}

/// Liga o vídeo no núcleo 1 e fica nele.
#[unsafe(link_section = ".text.boot.run")]
pub fn run(sys_hz: u32) -> ! {
    let words = line_words(sys_hz).min(MAX_WORDS);
    WORDS.store(words as u32, Ordering::Relaxed);
    build_tables(words);
    // SAFETY: o vídeo ainda não ligou, e o tratador do DMA não roda.
    for (v, island) in unsafe { &mut *addr_of_mut!(EMPTY) }.iter_mut().enumerate() {
        Packet::default().encode(island, v == 1);
    }
    // SAFETY: como acima.
    let encoder = unsafe {
        (*addr_of_mut!(ENCODER)).write(Encoder {
            frame: 0,
            base: 0,
            next: 2,
            fine: false,
            sizes: widths(),
            layouts: [Layout::EMPTY; 2],
            show: Show::Menu as u32,
        })
    };
    set_layouts(&mut encoder.layouts, encoder.sizes);
    // SAFETY: o vídeo ainda não ligou.
    unsafe { clear_sides(&encoder.layouts[0]) };
    for row in 0..2 {
        encoder.encode(row, row, false);
    }
    // SAFETY: a prioridade mais baixa, para o tratador do DMA a interromper.
    unsafe {
        let mut p = cortex_m::Peripherals::steal();
        p.SCB
            .set_priority(cortex_m::peripheral::scb::SystemHandler::PendSV, 0xFF);
    }
    start(words);
    help()
}

/// Os ajustes de imagem de `ui` (monitor, pixel perfeito e scanlines), a partir do próximo quadro.
/// Pode ser chamado a qualquer hora.
pub fn set_picture(ui: &Menu) {
    // A linha de 512 pontos só do jogo (pixel perfeito esticado até o 4:3 pelo monitor) saiu: o
    // monitor do usuário ficou sem vídeo com ela. Está no histórico (commit 1168633).
    let h = 2 * active();
    IMAGE_W.store(ui.monitor.width(h) as u32, Ordering::Relaxed);
    let game = game_width(ui.monitor, ui.pixel_perfect, h);
    GAME_W.store(game as u32, Ordering::Relaxed);
    let level = ui.scanlines as u32;
    if LEVEL_OF_LINES.swap(level, Ordering::Relaxed) != level {
        build_dim();
    }
    let most = SCANLINES.len() - 1;
    BLACK_LINES.store(ui.scanlines == most, Ordering::Relaxed);
    DIMMED.store(ui.scanlines > 0 && ui.scanlines < most, Ordering::Relaxed);
}

/// Quantas linhas saíram atrasadas desde o boot.
pub fn late() -> u32 {
    LATE.load(Ordering::Relaxed)
}

/// Espera a varredura entrar na linha `line` da tela (0 a 524).
pub fn wait_screen_line(line: u32) {
    let there = || LINE.load(Ordering::Acquire) % V_TOTAL == line % V_TOTAL;
    while there() {}
    while !there() {}
}

/// Quantas linhas depois do começo do apagamento a cópia do jogo ainda pode começar. O núcleo 1
/// só volta a ler a tela na linha 520, e a cópia leva umas 9 linhas.
const COPY_LATE: u32 = 28;

/// Espera o começo do apagamento vertical (linha 480). Um quadro que chega até `late` linhas
/// atrasado ainda entra neste apagamento, em vez de esperar o próximo.
fn wait_blank(late: u32) {
    let now = LINE.load(Ordering::Acquire);
    let f = now / V_TOTAL;
    let mut target = f * V_TOTAL + V_ACTIVE;
    if now >= target + late {
        target += V_TOTAL;
    }
    while (LINE.load(Ordering::Acquire).wrapping_sub(target) as i32) < 0 {}
}

/// Mostra o quadro do NES no meio da tela. Chamado pelo núcleo 0 uma vez por quadro, espera o
/// apagamento; a cópia (61 KB) acaba antes da linha 520. Um quadro que chega até [`COPY_LATE`]
/// linhas atrasado (0,9 ms) ainda entra neste apagamento, em vez de esperar o próximo e cair para
/// metade da velocidade.
pub fn show_nes(fb: &[[u8; W]; H]) {
    wait_blank(COPY_LATE);
    copy_nes(fb);
}

/// A cópia de [`show_nes`], sem esperar o apagamento: fora dele a imagem pode sair com metade de
/// um quadro e metade do outro. Direto, só o autoteste usa.
pub fn copy_nes(fb: &[[u8; W]; H]) {
    // SAFETY: entre as linhas 480 e 519 o núcleo 1 não lê a tela (ver `Encoder`); no autoteste ele
    // pode ler um byte antigo ou novo, e as duas coisas são cores válidas.
    let display = unsafe { &mut *display() };
    for (d, s) in display.iter_mut().zip(fb) {
        d[NES_X..NES_X + W].copy_from_slice(s);
    }
    set_show(Show::Nes);
}

/// Tira a imagem da tela e espera o núcleo 1 largar a memória dela, que vai trocar de uso.
pub fn black() {
    set_show(Show::Black);
    // ele confere na linha 520: um fim de quadro que começou depois do pedido
    wait_screen_line(V_ACTIVE);
    wait_screen_line(V_TOTAL - 1);
}

/// Mostra a imagem do SNES, que tem que estar inteira, com `rows` linhas (224 ou 239).
pub fn show_snes(rows: u32) {
    SNES_ROWS[0].store((HEIGHT as u32 - rows) / 2, Ordering::Relaxed);
    SNES_ROWS[1].store(rows, Ordering::Relaxed);
    set_show(Show::Snes);
}

/// O passo dos jogos de SNES. A imagem é uma só: o quadro do jogo que começa durante o quadro f da
/// tela desenha cada linha depois que a varredura de f passou por ela ([`open`]), e tem até a
/// varredura de f + 1 chegar lá.
pub struct Pace {
    /// a linha absoluta em que começa o próximo quadro do jogo
    due: u32,
    skipped: bool,
}

/// a linha da tela em que o quadro do jogo começa: no meio da janela dele, com folga para os dois
/// lados
const GAME_START: u32 = 200;
/// com mais linhas de atraso que isto as últimas do jogo sairiam na frente da varredura: o quadro
/// roda sem desenhar
const TOO_LATE: u32 = 280;
/// a linha absoluta em que começa o quadro da tela de [`Pace`]
static GATE: AtomicU32 = AtomicU32::new(0);

impl Pace {
    pub fn new() -> Self {
        let frame = LINE.load(Ordering::Acquire) / V_TOTAL;
        Pace {
            due: (frame + 1) * V_TOTAL + GAME_START,
            skipped: false,
        }
    }

    /// Espera a hora do próximo quadro do jogo, com a fila do console vazia. `false`: ele está
    /// atrasado, e deve rodar sem desenhar.
    pub fn wait(&mut self) -> bool {
        while (LINE.load(Ordering::Acquire).wrapping_sub(self.due) as i32) < 0 {}
        let late = LINE.load(Ordering::Acquire).wrapping_sub(self.due);
        if late > V_TOTAL {
            // ficou para trás de vez (o jogo gravou no cartão, por exemplo): recomeça daqui
            self.due = self.due.wrapping_add(late / V_TOTAL * V_TOTAL);
        }
        let late = LINE.load(Ordering::Acquire).wrapping_sub(self.due);
        // nunca dois seguidos: com o jogo sempre atrasado a imagem tem que andar
        let draw = late <= TOO_LATE || self.skipped;
        self.skipped = !draw;
        GATE.store(self.due.wrapping_sub(GAME_START), Ordering::Release);
        self.due = self.due.wrapping_add(V_TOTAL);
        draw
    }
}

/// A linha `row` do SNES já pode ser desenhada por cima: a varredura codificou a de antes
/// (`Queue::gate`).
pub fn open(row: usize) -> bool {
    let row = row as u32 + SNES_ROWS[0].load(Ordering::Relaxed);
    let free = GATE.load(Ordering::Acquire).wrapping_add(2 * row + 2);
    LINE.load(Ordering::Acquire).wrapping_sub(free) as i32 >= 0
}

/// Mostra a tela do frontend inteira, com a paleta dela. Espera o apagamento sem atraso nenhum:
/// a cópia (77 KB) leva umas 12 linhas.
pub fn show_canvas(t: &Canvas) {
    wait_blank(0);
    // SAFETY: entre as linhas 480 e 519 o núcleo 1 não lê a tela nem COLOR (ver `Encoder`).
    unsafe {
        set_palette(&t.palette);
        *display() = t.px;
    }
    set_show(Show::Menu);
}

/// [`show_nes`] com o menu do jogo desenhado em `t` por cima ([`Canvas::overlay`]): a imagem sai na
/// largura e nas cores do jogo. As cores do tema já estão na paleta, da tela que abriu o jogo.
pub fn show_nes_menu(fb: &[[u8; W]; H], t: &Canvas, key: u8) {
    wait_blank(COPY_LATE);
    // SAFETY: como em [`copy_nes`]; cada byte é escrito uma vez, com o valor final.
    let display = unsafe { &mut *display() };
    // SAFETY: no apagamento, como em `show_canvas`; o tema pode ter mudado desde a última tela.
    unsafe { set_palette(&t.palette) };
    let lines = display.iter_mut().map(|l| &mut l[NES_X..NES_X + W]);
    t.overlay(key, fb, lines, |c| c);
    set_show(Show::Nes);
}
