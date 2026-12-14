//! Vídeo DVI 640x480 a 60 Hz pelo PIO0 nos GPIO 32-39 da Waveshare RP2350-PiZero (pares TMDS em
//! 36/37, 34/35, 32/33 e o clock em 38/39, como o pico-infonesPlus). Roda inteiro no núcleo 1.
//!
//! - Relógio do sistema = 252 MHz = 10 x 25,2 MHz: o PIO solta um bit TMDS por ciclo.
//! - Cada pista tem uma máquina do PIO que faz `out pins, 2`: cada palavra do FIFO leva um
//!   símbolo TMDS de 10 bits já expandido em pares (bit, bit negado) = 20 bits, um por pixel.
//! - Só se usam símbolos TMDS com 5 uns e 5 zeros (as cores são levadas ao valor mais próximo que
//!   tem um): o sinal fica balanceado sem contar disparidade, e cada pixel vira uma consulta de
//!   tabela.
//! - A tela é a do frontend (`interface::canvas`): 320x240 índices numa paleta de 256 cores, que
//!   sai dobrada (640x480). No jogo, a imagem do NES (256x240) fica no meio dela, preto dos lados.
//! - Monitor que estica o 640x480 para a largura toda (16:9, 21:9): a tela sai apertada no meio
//!   da linha, com faixas pretas dos lados, e o monitor a devolve a 4:3 ([`set_monitor`]).
//! - Por pista, dois canais de DMA se revezam linha a linha (um encadeia no outro); quando um
//!   termina, a interrupção aponta-o para a linha depois da seguinte. Uma linha inteira de folga.
//! - O núcleo 1 codifica cada linha da tela num de dois buffers, duas linhas de saída à frente.
//!   No tempo que sobra ele desenha as linhas do NES que o núcleo 0 deixa na fila da PPU
//!   ([`draw_line`]).
//!
//! Tudo aqui é acesso direto a registrador: o `unsafe` fica isolado neste arquivo, cada bloco com
//! o seu `SAFETY`.

use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use interface::canvas::{Canvas, HEIGHT, WIDTH};
use interface::video::Monitor;
use nes_core::ppu::{H, W};
use rp235x_hal::pac;
use rp235x_hal::pac::interrupt;

/// pontos por linha e linhas por quadro (VESA 640x480@60, pixel de 25,2 MHz)
const H_ACTIVE: usize = 640;
const H_FRONT: usize = 16;
const H_SYNC: usize = 96;
const H_TOTAL: usize = 800;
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
static mut LINES: [[[u32; H_TOTAL]; 3]; 2] = [[[0; H_TOTAL]; 3]; 2];
/// linha de apagamento vertical e linha de sincronismo vertical, por pista
static mut BLANK: [[u32; H_TOTAL]; 3] = [[0; H_TOTAL]; 3];
static mut VSYNC: [[u32; H_TOTAL]; 3] = [[0; H_TOTAL]; 3];
/// cor da paleta (256) -> palavra de cada pista
static mut COLOR: [[u32; 3]; 256] = [[0; 3]; 256];
/// As colunas da tela fora da imagem do NES têm o que um menu deixou: o jogo só copia a imagem
/// dele, e apaga os lados uma vez. Só o núcleo 0 usa.
static SIDES_DIRTY: AtomicBool = AtomicBool::new(true);

/// Quantos pontos da linha de saída a tela ocupa (ver [`set_monitor`]); o núcleo 1 confere a cada
/// quadro.
static IMAGE_W: AtomicU32 = AtomicU32::new(H_ACTIVE as u32);

/// linha de tela (contagem absoluta, sem voltar a zero) que está saindo agora
static LINE: AtomicU32 = AtomicU32::new(0);
/// linha absoluta que cada canal de DMA vai mandar na próxima vez
static mut NEXT: [u32; 6] = [0; 6];

/// Codificação TMDS de `d` com disparidade 0; `Some` só se o símbolo tem 5 uns.
const fn tmds_balanced(d: u8) -> Option<u16> {
    let n1 = d.count_ones();
    let xnor = n1 > 4 || (n1 == 4 && d & 1 == 0);
    let mut q: u16 = (d & 1) as u16;
    let mut i = 1;
    while i < 8 {
        let prev = (q >> (i - 1)) & 1;
        let di = ((d >> i) & 1) as u16;
        let b = if xnor { !(prev ^ di) & 1 } else { prev ^ di };
        q |= b << i;
        i += 1;
    }
    let q8: u16 = if xnor { 0 } else { 1 };
    let low = q & 0xFF;
    let data = if q8 == 1 { low } else { !low & 0xFF };
    let sym = data | (q8 << 8) | ((1 - q8) << 9);
    if sym.count_ones() == 5 {
        Some(sym)
    } else {
        None
    }
}

/// Símbolo balanceado do valor mais próximo de `v`.
const fn tmds_near(v: u8) -> u16 {
    let mut dist = 0u16;
    loop {
        if v as u16 >= dist
            && let Some(s) = tmds_balanced((v as u16 - dist) as u8)
        {
            return s;
        }
        if v as u16 + dist <= 255
            && let Some(s) = tmds_balanced((v as u16 + dist) as u8)
        {
            return s;
        }
        dist += 1;
    }
}

/// Símbolo de 10 bits -> 20 bits em pares (bit, bit negado), o primeiro a sair no bit 0.
const fn expand(sym: u16) -> u32 {
    let mut w = 0u32;
    let mut i = 0;
    while i < 10 {
        let b = ((sym >> i) & 1) as u32;
        w |= (b << (2 * i)) | ((1 - b) << (2 * i + 1));
        i += 1;
    }
    w
}

/// A palavra de cada nível de cor (0-255), calculada na compilação: trocar a paleta é só consulta.
const LEVEL: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut v = 0;
    while v < 256 {
        t[v] = expand(tmds_near(v as u8));
        v += 1;
    }
    t
};

/// Refaz a tabela de cores a partir de uma paleta RGB.
///
/// # Safety
/// O núcleo 1 não pode estar lendo COLOR: antes do vídeo ligar, ou entre as linhas 480 e 519.
unsafe fn set_palette(p: &[[u8; 3]; 256]) {
    // SAFETY: garantido por quem chama.
    let color = unsafe { &mut *core::ptr::addr_of_mut!(COLOR) };
    for (c, rgb) in color.iter_mut().zip(p) {
        // pista 0 = azul, 1 = verde, 2 = vermelho
        *c = [
            LEVEL[usize::from(rgb[2])],
            LEVEL[usize::from(rgb[1])],
            LEVEL[usize::from(rgb[0])],
        ];
    }
}

/// Controle da pista `lane` com os sincronismos no nível dado (true = pulso, polaridade negativa).
fn ctrl(lane: usize, hsync: bool, vsync: bool) -> u32 {
    if lane == 0 {
        let c0 = u16::from(!hsync);
        let c1 = u16::from(!vsync);
        expand(CTRL[usize::from((c1 << 1) | c0)])
    } else {
        expand(CTRL[0])
    }
}

/// Fim da linha (apagamento horizontal) a partir da posição 640.
fn hblank(line: &mut [u32; H_TOTAL], lane: usize, vsync: bool) {
    for (i, w) in line[H_ACTIVE..].iter_mut().enumerate() {
        let in_sync = (H_FRONT..H_FRONT + H_SYNC).contains(&i);
        *w = ctrl(lane, in_sync, vsync);
    }
}

/// Monta as tabelas e as linhas fixas.
fn build_tables() {
    let black = LEVEL[0];
    // SAFETY: isto roda antes do vídeo ligar; o núcleo 0 só escreve na tela depois da linha 480,
    // que ainda não passou.
    unsafe {
        set_palette(&interface::theme::default_palette());
        for l in (*core::ptr::addr_of_mut!(DISPLAY)).iter_mut() {
            l.fill(BLACK);
        }
        let lines = &mut *core::ptr::addr_of_mut!(LINES);
        let blank = &mut *core::ptr::addr_of_mut!(BLANK);
        let vsync = &mut *core::ptr::addr_of_mut!(VSYNC);
        for lane in 0..3 {
            for buf in lines.iter_mut() {
                buf[lane][..H_ACTIVE].fill(black);
                hblank(&mut buf[lane], lane, false);
            }
            blank[lane][..H_ACTIVE].fill(ctrl(lane, false, false));
            hblank(&mut blank[lane], lane, false);
            vsync[lane][..H_ACTIVE].fill(ctrl(lane, false, true));
            hblank(&mut vsync[lane], lane, true);
        }
    }
}

/// Endereço da linha absoluta `abs` para a pista `lane`.
fn line_addr(abs: u32, lane: usize) -> u32 {
    let l = abs % V_TOTAL;
    // SAFETY: só se tira o endereço; o conteúdo é escrito pelo núcleo 1 fora da janela de leitura.
    unsafe {
        if l < V_ACTIVE {
            core::ptr::addr_of!(LINES[((l / 2) & 1) as usize][lane]) as u32
        } else if (V_ACTIVE + V_FRONT..V_ACTIVE + V_FRONT + V_SYNC).contains(&l) {
            core::ptr::addr_of!(VSYNC[lane]) as u32
        } else {
            core::ptr::addr_of!(BLANK[lane]) as u32
        }
    }
}

/// Onde a tela entra na linha de saída. Só o núcleo 1 usa.
struct Layout {
    /// o pedido em [`IMAGE_W`] de que saiu
    width: u32,
    /// pontos antes da imagem e onde ela acaba
    x0: usize,
    end: usize,
    /// pontos de saída de cada coluna da tela: 2 no 4:3 cheio; 1 ou 2 quando ela sai apertada
    rep: [u8; WIDTH],
}

impl Layout {
    fn new(width: u32) -> Self {
        let w = (width as usize).clamp(WIDTH, H_ACTIVE);
        let mut rep = [0u8; WIDTH];
        for (x, r) in rep.iter_mut().enumerate() {
            *r = ((x + 1) * w / WIDTH - x * w / WIDTH) as u8;
        }
        let x0 = (H_ACTIVE - w) / 2;
        Layout {
            width,
            x0,
            end: x0 + w,
            rep,
        }
    }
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
        lane[..layout.x0].fill(black);
        lane[layout.end..H_ACTIVE].fill(black);
    }
}

/// Codifica a linha `row` da tela no buffer dela, cada ponto repetido como `layout` manda.
fn encode_row(row: usize, layout: &Layout) {
    // SAFETY: o buffer `row & 1` não está saindo agora (ver `run`), e DISPLAY e COLOR só são
    // escritos pelo núcleo 0 fora da janela em que o núcleo 1 lê.
    unsafe {
        let color = &*core::ptr::addr_of!(COLOR);
        let src = &(*core::ptr::addr_of!(DISPLAY))[row];
        let buf = &mut (*core::ptr::addr_of_mut!(LINES))[row & 1];
        let mut j = layout.x0;
        // sempre dois pontos, sem desvio no laço; com 1 o segundo é coberto pelo ponto seguinte
        for (&c, &n) in src.iter().zip(&layout.rep) {
            let w = color[usize::from(c)];
            for lane in 0..3 {
                buf[lane][j] = w[lane];
                buf[lane][j + 1] = w[lane];
            }
            j += usize::from(n);
        }
        // o segundo ponto da última coluna, se ela tem um só, caiu na faixa preta
        if layout.end < H_ACTIVE {
            for lane in buf.iter_mut() {
                lane[layout.end] = LEVEL[0];
            }
        }
    }
}

/// Configura PIO0 e DMA e liga o vídeo. Roda no núcleo 1.
fn start() {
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
        // programa 0 (pistas): `out pins, 2`; programa 1-2 (clock): `set pins, 01 [4]`, `set pins, 10 [4]`
        pio.instr_mem(0).write(|w| w.bits(0x6002));
        pio.instr_mem(1).write(|w| w.bits(0xE401));
        pio.instr_mem(2).write(|w| w.bits(0xE402));
        #[expect(
            clippy::needless_range_loop,
            reason = "sm é o número da máquina do PIO"
        )]
        for sm in 0..4usize {
            let s = pio.sm(sm);
            s.sm_clkdiv().write(|w| w.bits(1 << 16));
            let (pin, out, wrap_bottom, wrap_top, start) = if sm < 3 {
                (PIN_LANE[sm] - GPIO_BASE, true, 0u32, 0u32, 0u32)
            } else {
                (PIN_CLOCK - GPIO_BASE, false, 1, 2, 1)
            };
            s.sm_execctrl()
                .write(|w| w.bits((wrap_top << 12) | (wrap_bottom << 7)));
            // saída para a direita, autopull com 20 bits, FIFO de transmissão dobrado
            s.sm_shiftctrl()
                .write(|w| w.bits((1 << 30) | (20 << 25) | (1 << 19) | (1 << 17)));
            let pin = u32::from(pin);
            let pinctrl = if out {
                (2 << 20) | pin
            } else {
                (2 << 26) | (pin << 5)
            };
            // direção dos 2 pinos: `set pindirs, 3` com a base de SET neles
            s.sm_pinctrl().write(|w| w.bits((2 << 26) | (pin << 5)));
            s.sm_instr().write(|w| w.bits(0xE083));
            s.sm_pinctrl().write(|w| w.bits(pinctrl));
            s.sm_instr().write(|w| w.bits(start)); // jmp para o começo do programa
        }

        // DMA: canais 2*pista e 2*pista+1 se revezam; cada um encadeia no outro
        let dma = &p.DMA;
        for lane in 0..3usize {
            for k in 0..2usize {
                let ch = lane * 2 + k;
                let partner = lane * 2 + (1 - k);
                let c = dma.ch(ch);
                c.ch_write_addr()
                    .write(|w| w.bits(pio.txf(lane).as_ptr() as u32));
                c.ch_trans_count().write(|w| w.bits(H_TOTAL as u32));
                NEXT[ch] = k as u32;
                c.ch_read_addr()
                    .write(|w| w.bits(line_addr(k as u32, lane)));
                NEXT[ch] = k as u32 + 2;
                c.ch_al1_ctrl().write(|w| {
                    w.en()
                        .set_bit()
                        .high_priority()
                        .set_bit()
                        .data_size()
                        .size_word()
                        .incr_read()
                        .set_bit()
                        .incr_write()
                        .clear_bit()
                        .chain_to()
                        .bits(partner as u8)
                        .treq_sel()
                        .bits(lane as u8) // DREQ_PIO0_TX0 + pista
                });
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
        #[expect(clippy::needless_range_loop, reason = "ch é o número do canal de DMA")]
        for ch in 0..6usize {
            if done & (1 << ch) != 0 {
                let lane = ch / 2;
                if lane == 0 {
                    // a linha que este canal acabou de mandar + 1 é a que sai agora
                    LINE.store(next[ch] - 1, Ordering::Release);
                }
                dma.ch(ch)
                    .ch_read_addr()
                    .write(|w| w.bits(line_addr(next[ch], lane)));
                next[ch] += 2;
            }
        }
    }
}

/// Desenha uma linha do NES, se há alguma na fila da PPU ([`nes_core::line::Queue`]): é a parte
/// do console que roda neste núcleo. Uma linha leva menos de 10 us.
fn draw_line() {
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
pub fn run() -> ! {
    build_tables();
    let mut layout = Layout::new(IMAGE_W.load(Ordering::Relaxed));
    // SAFETY: o vídeo ainda não ligou.
    unsafe { clear_sides(&layout) };
    for row in 0..2 {
        encode_row(row, &layout);
    }
    start();
    let mut f = 0u32;
    loop {
        let base = frame_start(f);
        // linhas 2..239: o buffer da linha k fica livre quando a tela passa da linha 2k-2
        for row in 2..HEIGHT {
            wait_line(base + 2 * row as u32 - 2);
            encode_row(row, &layout);
        }
        // linhas 0 e 1 do próximo quadro, no fim do apagamento (o núcleo 0 copia antes)
        let next = frame_start(f + 1);
        wait_line(next - 5);
        // troca de monitor: só aqui, com os buffers de linha parados
        let w = IMAGE_W.load(Ordering::Relaxed);
        if w != layout.width {
            layout = Layout::new(w);
            // SAFETY: no apagamento vertical nenhum buffer de linha está saindo.
            unsafe { clear_sides(&layout) };
        }
        encode_row(0, &layout);
        encode_row(1, &layout);
        f += 1;
    }
}

/// Formato do monitor: a partir do próximo quadro a tela sai na largura que ele pede, no meio da
/// linha (ver `interface::video::Monitor`). Pode ser chamado a qualquer hora.
pub fn set_monitor(m: Monitor) {
    IMAGE_W.store(m.width(H_ACTIVE) as u32, Ordering::Relaxed);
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

/// Mostra o quadro do NES no meio da tela; com `crop` somem os 8 pontos de cada lado
/// (`interface::canvas::Overscan`). Chamado pelo núcleo 0 uma vez por quadro, espera o
/// apagamento; a cópia (61 KB) acaba antes da linha 520. Um quadro que chega até [`COPY_LATE`]
/// linhas atrasado (0,9 ms) ainda entra neste apagamento, em vez de esperar o próximo e cair para
/// metade da velocidade.
pub fn show_nes(fb: &[[u8; W]; H], crop: bool) {
    wait_blank(COPY_LATE);
    copy_nes(fb, crop);
}

/// A cópia de [`show_nes`], sem esperar o apagamento: fora dele a imagem pode sair com metade de
/// um quadro e metade do outro. Direto, só o autoteste usa.
pub fn copy_nes(fb: &[[u8; W]; H], crop: bool) {
    let sides = SIDES_DIRTY.swap(false, Ordering::Relaxed);
    let cut = if crop { 8 } else { 0 };
    // SAFETY: entre as linhas 480 e 519 o núcleo 1 não lê DISPLAY (ver `run`); no autoteste ele
    // pode ler um byte antigo ou novo, e as duas coisas são cores válidas.
    let display = unsafe { &mut *core::ptr::addr_of_mut!(DISPLAY) };
    for (d, s) in display.iter_mut().zip(fb) {
        if sides {
            d[..NES_X].fill(BLACK);
            d[NES_X + W..].fill(BLACK);
        }
        let (left, rest) = d[NES_X..NES_X + W].split_at_mut(cut);
        let (image, right) = rest.split_at_mut(W - 2 * cut);
        left.fill(BLACK);
        image.copy_from_slice(&s[cut..W - cut]);
        right.fill(BLACK);
    }
}

/// Mostra a tela do frontend inteira, com a paleta dela. Espera o apagamento sem atraso nenhum:
/// a cópia (77 KB) leva umas 12 linhas.
pub fn show_canvas(t: &Canvas) {
    wait_blank(0);
    // SAFETY: entre as linhas 480 e 519 o núcleo 1 não lê DISPLAY nem COLOR (ver `run`).
    unsafe {
        set_palette(&t.palette);
        *core::ptr::addr_of_mut!(DISPLAY) = t.px;
    }
    SIDES_DIRTY.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    #[test]
    fn balanced_symbols() {
        for v in 0..=255u8 {
            if let Some(s) = super::tmds_balanced(v) {
                assert_eq!(s.count_ones(), 5);
            }
        }
    }
}
