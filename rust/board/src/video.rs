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
//! - Monitor que estica o 640x480 para a largura toda (16:9, 21:9): a imagem sai apertada no meio
//!   da linha, com faixas pretas dos lados, e o monitor a devolve a 4:3 ([`set_picture`]).
//! - Scanlines: em 100% as linhas ímpares da saída saem de uma linha preta pronta, sem trabalho a
//!   mais. Num nível do meio, cada linha de saída é codificada sozinha, a ímpar com as cores
//!   escurecidas ([`DIM`]).
//! - Por pista, dois canais de DMA se revezam linha a linha (um encadeia no outro); quando um
//!   termina, a interrupção aponta-o para a linha depois da seguinte. Uma linha inteira de folga.
//! - O sinal é HDMI, com som, nos dois relógios: cada apagamento horizontal leva um data island
//!   ([`interface::hdmi`]), que a interrupção escreve no buffer da linha que acabou de começar.
//! - O núcleo 1 codifica cada linha da tela num de dois buffers, duas linhas de saída à frente.
//!   No tempo que sobra ele desenha as linhas do NES que o núcleo 0 deixa na fila da PPU
//!   ([`draw_line`]).
//!
//! Tudo aqui é acesso direto a registrador: o `unsafe` fica isolado neste arquivo, cada bloco com
//! o seu `SAFETY`.

use crate::clock;
use core::ops::Range;
use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicBool, AtomicI16, AtomicU32, Ordering};
use interface::canvas::{Canvas, HEIGHT, WIDTH};
use interface::hdmi::{self, Island, Packet};
use interface::menu::Menu;
use interface::video::{Monitor, SCANLINES, column, game_width, h_active};
use nes_core::ppu::{H, W};
use rp235x_hal::pac;
use rp235x_hal::pac::interrupt;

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
    LONG.store(
        line_words(sys_hz) >= MAX_ACTIVE + WIDE_BLANK,
        Ordering::Relaxed,
    );
}
/// a linha deste relógio é a longa, a do overclock
static LONG: AtomicBool = AtomicBool::new(false);
/// Os pontos de imagem da linha cheia, nos dois relógios: o monitor mostra a imagem conforme os
/// pontos que conta, e com 960 no overclock a proporção mudava de um relógio para o outro.
// shortcut: a linha de 960 pontos ficou sem uso (MAX_ACTIVE, o ramo curto de `hblank`); apagar
// quando o usuário confirmar no monitor que assim a proporção é a mesma nos dois relógios
const FULL: usize = h_active(false);
/// os pontos de imagem pedidos por [`set_picture`]; o núcleo 1 troca no apagamento vertical. Com
/// pixel perfeito a linha leva menos pontos (512 ou 768), todos do jogo: cada coluna dele sai com
/// 2 ou 3 pontos iguais, e é o monitor que estica a linha até o 4:3.
static WANT: AtomicU32 = AtomicU32::new(h_active(false) as u32);

/// a linha longa está em uso (overclock)
fn wide() -> bool {
    LONG.load(Ordering::Relaxed)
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

/// A tela mostrada (índices da paleta). O núcleo 0 escreve só a partir da linha 480 da saída (ver
/// [`show_nes`] e [`show_canvas`]); o núcleo 1 só volta a ler na linha 520.
static mut DISPLAY: [[u8; WIDTH]; HEIGHT] = [[0; WIDTH]; HEIGHT];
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
}
/// A tela está com um jogo, e não com o frontend; o núcleo 1 confere a cada quadro.
static IN_GAME: AtomicBool = AtomicBool::new(false);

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
fn hblank(line: &mut [u32], active: usize, lane: usize, vsync: bool) {
    let (front, pulse) = if active == MAX_ACTIVE {
        (8, 22)
    } else {
        // a borda de 8 palavras deixa o island inteiro dentro do pulso
        (8, line.len() * 3 / 25)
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
        for l in (*core::ptr::addr_of_mut!(DISPLAY)).iter_mut() {
            l.fill(BLACK);
        }
    }
    build_lines(words);
}

/// As linhas fixas e o apagamento de todos os buffers de linha, para a largura de [`active`].
/// Com o vídeo ligado (troca de largura) saem umas linhas erradas, num quadro em que o monitor
/// já perde o sinal de qualquer jeito.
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
    // o menu do jogo sai na largura do jogo: o quadro parado atrás dele não muda de tamanho
    let menu = if OVER_GAME.load(Ordering::Relaxed) {
        &GAME_W
    } else {
        &IMAGE_W
    };
    [menu, &GAME_W].map(|w| w.load(Ordering::Relaxed))
}
/// a tela do frontend que está saindo é o menu do jogo ([`show_over_game`])
static OVER_GAME: AtomicBool = AtomicBool::new(false);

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
// Sem inline: `run` chama em vários lugares, e cada cópia a mais sai da pilha do núcleo 0 (as duas
// dividem a RAM).
#[inline(never)]
fn encode_row(row: usize, buffer: usize, layout: &Layout, frame: u32, dim: bool) {
    // SAFETY: o buffer não está saindo agora (ver `run`), e DISPLAY, COLOR e DIM só são escritos
    // pelo núcleo 0 quando este não os lê, ou com cores válidas.
    unsafe {
        let order = (row ^ frame as usize) & 1;
        let (color, limit): (&[[u32; 3]], u8) = if dim {
            (&(&*addr_of!(DIM))[order], (DIM_COLORS - 1) as u8)
        } else {
            (&(&*addr_of!(COLOR))[order], u8::MAX)
        };
        let src = &(*addr_of!(DISPLAY))[row];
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

/// Configura PIO0 e DMA, com linhas de `words` palavras, e liga o vídeo. Roda no núcleo 1.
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

/// Se o núcleo 1 desenha linhas do NES no quadro que vai começar; o núcleo 0 pergunta com a fila
/// da PPU vazia e põe a resposta em `queue.shared`. Com as scanlines no meio do curso cada linha
/// de saída é codificada sozinha, com uma linha de prazo, e o desenho no meio disso atrasava o
/// vídeo (no overclock, quatro linhas em dez). Aí o núcleo 0 desenha todas: o pior quadro medido
/// foi de 15,5 ms, dos 16,6 que há.
pub fn core1_draws() -> bool {
    let help = !DIMMED.load(Ordering::Relaxed);
    HELP.store(help, Ordering::Relaxed);
    help
}
static HELP: AtomicBool = AtomicBool::new(true);

/// Desenha uma linha do NES, se há alguma na fila da PPU ([`nes_core::line::Queue`]): é a parte
/// do console que roda neste núcleo. Uma linha leva menos de 10 us.
fn draw_line() {
    if !HELP.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: só campos da PPU, um a um, e nunca a PPU inteira, que o núcleo 0 está usando. A
    // fila é feita para dois núcleos. Enquanto há linha nela o núcleo 0 não escreve `vram`,
    // `bg_lut` nem `palette` (ver `Ppu::settle`), e a linha de `fb` que sai daqui é só desta
    // linha da fila: ele só volta a tocar nela depois do `finish`.
    unsafe {
        let ppu = addr_of_mut!(crate::NES.bus.ppu);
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

/// Espera a varredura chegar à linha absoluta `abs`, desenhando linhas do NES enquanto isso.
fn wait_line(abs: u32) {
    while (LINE.load(Ordering::Acquire).wrapping_sub(abs) as i32) < 0 {
        draw_line();
    }
}

/// Começo do quadro de tela `f` (linha absoluta da primeira linha visível).
fn frame_start(f: u32) -> u32 {
    f * V_TOTAL
}

/// Laço do núcleo 1: liga o vídeo e codifica as linhas da tela à frente da varredura.
pub fn run(sys_hz: u32) -> ! {
    let words = line_words(sys_hz).min(MAX_WORDS);
    WORDS.store(words as u32, Ordering::Relaxed);
    build_tables(words);
    // SAFETY: o vídeo ainda não ligou, e o tratador do DMA não roda.
    for (v, island) in unsafe { &mut *addr_of_mut!(EMPTY) }.iter_mut().enumerate() {
        Packet::default().encode(island, v == 1);
    }
    let mut sizes = widths();
    let mut layouts = [Layout::EMPTY; 2];
    set_layouts(&mut layouts, sizes);
    // qual está na tela: 0 o frontend, 1 o jogo
    let mut shown = 0;
    // SAFETY: o vídeo ainda não ligou.
    unsafe { clear_sides(&layouts[shown]) };
    for row in 0..2 {
        encode_row(row, row, &layouts[shown], 0, false);
    }
    start(words);
    let mut f = 0u32;
    let mut fine = false;
    let late_if_past = |out: u32| {
        if LINE.load(Ordering::Acquire).wrapping_sub(out) as i32 >= 0 {
            LATE.store(LATE.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
    };
    loop {
        let base = frame_start(f);
        if fine {
            // linha a linha: o buffer da linha l fica livre quando a tela passa para a l-1
            for line in 2..V_ACTIVE {
                // Sem desenhar linhas do NES na espera: uma começada perto da virada come o tempo
                // da codificação, que aqui só tem uma linha de prazo.
                while (LINE.load(Ordering::Acquire).wrapping_sub(base + line - 1) as i32) < 0 {}
                let odd = line % 2 == 1;
                encode_row(
                    (line / 2) as usize,
                    usize::from(odd),
                    &layouts[shown],
                    f,
                    odd,
                );
                late_if_past(base + line);
                draw_line();
            }
        } else {
            // linhas 2..239: o buffer da linha k fica livre quando a tela passa da linha 2k-2
            for row in 2..HEIGHT {
                wait_line(base + 2 * row as u32 - 2);
                encode_row(row, row & 1, &layouts[shown], f, false);
                late_if_past(base + 2 * row as u32);
                // Ao menos uma linha do NES por linha da tela, haja folga ou não: sem isto, um
                // vídeo atrasado para de desenhar o jogo, e o núcleo 0 espera para sempre.
                draw_line();
            }
        }
        // linhas 0 e 1 do próximo quadro, no fim do apagamento (o núcleo 0 copia antes)
        let next = frame_start(f + 1);
        wait_line(next - 5);
        // troca de tela ou de ajuste: só aqui, com os buffers de linha parados. O jogo pode ser
        // mais estreito que os menus, e o que sobra dos lados volta a ser preto.
        let want = WANT.load(Ordering::Relaxed);
        if want != H_ACTIVE.load(Ordering::Relaxed) {
            H_ACTIVE.store(want, Ordering::Relaxed);
            build_lines(words);
            // obriga a refazer as tabelas de colunas logo abaixo
            sizes = [0; 2];
        }
        let now = (widths(), usize::from(IN_GAME.load(Ordering::Relaxed)));
        if now != (sizes, shown) {
            if now.0 != sizes {
                set_layouts(&mut layouts, now.0);
            }
            (sizes, shown) = now;
            // SAFETY: no apagamento vertical nenhum buffer de linha está saindo.
            unsafe { clear_sides(&layouts[shown]) };
        }
        fine = DIMMED.load(Ordering::Relaxed);
        FINE.store(fine, Ordering::Relaxed);
        encode_row(0, 0, &layouts[shown], f + 1, false);
        if fine {
            encode_row(0, 1, &layouts[shown], f + 1, true);
        } else {
            encode_row(1, 1, &layouts[shown], f + 1, false);
        }
        f += 1;
    }
}

/// Os ajustes de imagem de `ui` (monitor, pixel perfeito e scanlines), a partir do próximo quadro.
/// Pode ser chamado a qualquer hora.
pub fn set_picture(ui: &Menu) {
    // pixel perfeito num monitor 4:3: a linha encolhe para um múltiplo de 256 (512)
    let h = if ui.pixel_perfect && ui.monitor == Monitor::Standard {
        FULL * 4 / 5
    } else {
        FULL
    };
    WANT.store(h as u32, Ordering::Relaxed);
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
/// só volta a ler `DISPLAY` na linha 520, e a cópia leva umas 9 linhas.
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
    // SAFETY: entre as linhas 480 e 519 o núcleo 1 não lê DISPLAY (ver `run`); no autoteste ele
    // pode ler um byte antigo ou novo, e as duas coisas são cores válidas.
    let display = unsafe { &mut *core::ptr::addr_of_mut!(DISPLAY) };
    for (d, s) in display.iter_mut().zip(fb) {
        d[NES_X..NES_X + W].copy_from_slice(s);
    }
    IN_GAME.store(true, Ordering::Relaxed);
}

/// Mostra a tela do frontend inteira, com a paleta dela. Espera o apagamento sem atraso nenhum:
/// a cópia (77 KB) leva umas 12 linhas.
pub fn show_canvas(t: &Canvas) {
    OVER_GAME.store(false, Ordering::Relaxed);
    put_canvas(t);
}

/// [`show_canvas`] para o menu do jogo: a tela sai na largura do jogo (com pixel perfeito ela não
/// é a dos menus).
pub fn show_over_game(t: &Canvas) {
    OVER_GAME.store(true, Ordering::Relaxed);
    put_canvas(t);
}

fn put_canvas(t: &Canvas) {
    wait_blank(0);
    // SAFETY: entre as linhas 480 e 519 o núcleo 1 não lê DISPLAY nem COLOR (ver `run`).
    unsafe {
        set_palette(&t.palette);
        *core::ptr::addr_of_mut!(DISPLAY) = t.px;
    }
    IN_GAME.store(false, Ordering::Relaxed);
}
