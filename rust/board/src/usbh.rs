//! Host USB pela porta "PIO-USB" da placa (D+ no GPIO 28, D- no 29, com os 5 V vindos da outra
//! porta), para ligar um controle direto nela. O chip só tem um controlador USB, que fica com a
//! porta serial; aqui os sinais são feitos pelo PIO1.
//!
//! Porte do Pico-PIO-USB, de sekigon-gonnoc (licença MIT): os três programas do PIO e a ordem de
//! cada passo das transações são os dele. O que muda é o resto: um aparelho só, sem hub, uma
//! transação por quadro de 1 ms, e a enumeração feita aqui mesmo em vez do TinyUSB.
//!
//! - PIO1, máquina 0: transmissor. Consome símbolos de 2 bits (`usb_core::packet::symbol`), um
//!   por tempo de bit.
//! - PIO1, máquina 2: detector de bordas. Acha o começo e o fim (SE0) de cada pacote que chega e
//!   dá o compasso à máquina 1, o decodificador NRZI, que entrega os bytes.
//! - TIMER0, alarme 0: a cada 1 ms manda o início de quadro (SOF, ou o keep-alive em baixa
//!   velocidade) e faz no máximo uma transação. Tudo isso roda na interrupção, no núcleo 0.
//! - O laço principal chama [`pad`] uma vez por quadro de vídeo: é ali que um controle recém
//!   ligado é enumerado (a tela para por uns 100 ms) e que o relatório vira botões.
//!
//! Nesta placa a porta vazia não se distingue de um aparelho parado: o resistor R22 (2,2 k do D+
//! ao 3V3) segura o D+ em 1, que é como um aparelho de plena velocidade se anuncia. Por isso
//! ninguém conta como ligado pelo estado dos fios: a interrupção sonda a porta de tempos em
//! tempos (reset e um pedido), e só quem responde é entregue ao laço principal. Pelo mesmo
//! resistor, aparelho de baixa velocidade não funciona nela (ver [`SE1`]).
//!
//! O que roda com a resposta do aparelho na linha fica na RAM (seção `.data.usbh_code`): o prazo para
//! responder é de poucos microssegundos, e uma busca na flash pode levar mais que isso.
//!
//! shortcut: um aparelho, sem hub; controles HID e XInput; para o controle só vão comandos curtos
//! (até 8 bytes, [`send`]).

use crate::serial::log;
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, Ordering};
use rp235x_hal::pac::{self, interrupt};
use usb_core::descriptor::{self, PadEndpoint, PadKind, kind, request};
use usb_core::packet::{self, pid};
use usb_core::pad::{ButtonMap, Layout};

const PIN_DP: usize = 28;
const PIN_DM: usize = 29;
/// máquinas do PIO1
const TX: usize = 0;
const RX: usize = 1;
const EOP: usize = 2;
/// canal de DMA que alimenta o transmissor (o vídeo usa os canais 0 a 5)
const DMA_CH: usize = 6;
/// DREQ do FIFO de transmissão da máquina 0 do PIO1
const DREQ_PIO1_TX0: u8 = 8;

/// Transmissor para plena velocidade (repouso = D+ em 1). `out pc, 2` salta para a instrução
/// do símbolo: 0 = SE0 por dois bits e avisa o fim, 1 = J, 2 = solta a linha, 3 = K.
const TX_FS: [u16; 5] = [0xC700, 0x6BA2, 0xEB80, 0x73A2, 0xE883];
/// O mesmo para baixa velocidade (repouso = D- em 1).
const TX_LS: [u16; 5] = [0xC700, 0x73A2, 0xF380, 0x6BA2, 0xF083];
/// Decodificador NRZI: a cada disparo do detector lê o fio, tira o bit stuffing e junta os bits.
const DECODER: [u16; 10] = [
    0xE046, 0x20C4, 0x0066, 0x00C7, 0x0028, 0x4061, 0xA029, 0x0025, 0x40E1, 0x0081,
];
/// Detector de bordas e de fim de pacote. Fica parado na instrução 0 até a flag do fim de pacote
/// ser limpa; daí espera o começo do pacote e dispara o decodificador no meio de cada bit.
const DETECTOR: [u16; 17] = [
    0xC022, 0x00C1, 0xC103, 0xC104, 0x00CC, 0x00CC, 0x00CC, 0x00CC, 0x00CC, 0x00CC, 0xA126, 0x0040,
    0xA1C3, 0xC004, 0x4001, 0x00CA, 0x0006,
];
/// onde cada programa fica na memória do PIO1 (o transmissor tem que estar no endereço 0)
const OFF_RX: u16 = 5;
const OFF_EOP: u16 = 15;

/// flags de IRQ do PIO1 (só usadas entre as máquinas e lidas pelo firmware)
const IRQ_TX_EOP: u32 = 1 << 0;
const IRQ_RX_EOP: u32 = 1 << 2;
const IRQ_RX_START: u32 = 1 << 3;
const IRQ_RX_ALL: u32 = 0b1_1110;

/// A instrução 0 do transmissor como ela é (`irq 0`: avisa o fim do pacote enviado) e trocada por
/// `irq clear 2`: o fim do pacote enviado solta o detector na hora certa de ouvir a resposta.
const SLOT0: u32 = 0xC700;
const SLOT0_ARM: u32 = 0xC742;
/// A instrução 0 do detector com 7 ciclos de espera depois de solta: a primeira leitura já pega
/// o SE0 enviado, e não o último bit do pacote.
const DETECTOR_PARK: u16 = 0xC722;
/// `set x, 0` e `mov osr, ~null`, executadas direto no decodificador
const SET_X_0: u16 = 0xE020;
const OSR_ONES: u16 = 0xA0EB;

/// estado dos fios: (D- << 1) | D+
const SE0: u8 = 0b00;
const FS_IDLE: u8 = 0b01;
const LS_IDLE: u8 = 0b10;
/// Os dois fios em 1, que a norma não prevê: é um aparelho de baixa velocidade (ele segura o D-
/// em 1) numa placa com o R22 (que segura o D+). Sem o repouso certo nada do que ele manda é
/// entendido; só tirando o resistor.
const SE1: u8 = 0b11;

/// SYNC, PID, até 64 bytes de dados e o CRC
const RX_LEN: usize = 68;
/// um token ou um SOF (4 bytes) codificado: 32 bits, o bit stuffing e o fim de pacote
const TOKEN_LEN: usize = 12;
/// maior resposta de um pedido de controle (descritores)
const CONTROL_LEN: usize = 256;
/// espera máxima, em quadros, por um aparelho que responde NAK num pedido de controle
const NAK_LIMIT: u16 = 500;
/// trava de segurança dos laços de espera, em microssegundos (um pacote dura menos de 0,5 ms)
const GUARD_US: u32 = 2000;
/// de quanto em quanto tempo uma porta sem aparelho confirmado é sondada, em milissegundos
const PROBE_MS: u16 = 500;
/// duração do reset do barramento (a norma pede pelo menos 50 ms)
const RESET_MS: u16 = 50;
/// tempo que o aparelho tem para se recuperar do reset antes do primeiro pedido (a norma dá 10)
const SETTLE_MS: u8 = 50;
/// de quanto em quanto tempo um aparelho que não é controle é sondado de novo
const REPROBE_MS: u16 = 3000;
/// tempo sem resposta nenhuma do controle para ele ser dado como tirado
const MISS_MS: u16 = 250;
/// falhas de enumeração que vão para o log antes de o aparelho responder de novo ou sair
const FAIL_LOGS: u8 = 4;

/// Tabela do CRC16 na RAM (ver `usb_core::packet::CRC16_TABLE`).
#[unsafe(link_section = ".data.usbh_crc")]
static CRC16: [u16; 256] = packet::CRC16_TABLE;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// nenhum aparelho confirmado: com os fios em repouso, sonda a cada [`PROBE_MS`]
    Detached,
    /// reset do barramento: os dois fios em 0
    Reset,
    /// barramento funcionando: um SOF por milissegundo
    Active,
    /// aparelho que não é um controle: fica quieto e volta a ser sondado depois de [`REPROBE_MS`]
    Ignored,
}

/// Como acabou a última espera por uma resposta do aparelho, para o log.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Trace {
    /// passo do pedido de controle: 1 = SETUP, 2 = dados, 3 = status de saída, 4 = de entrada
    stage: u8,
    /// flags de IRQ do PIO no fim da espera (bit 2 = fim de pacote, bit 3 = começo)
    flags: u8,
    /// bytes recebidos, e os dois primeiros (SYNC e PID)
    n: u8,
    first: [u8; 2],
}

impl Trace {
    const NONE: Trace = Trace {
        stage: 0,
        flags: 0,
        n: 0,
        first: [0; 2],
    };
}

/// O barramento: velocidade, o que depende dela e o buffer de recepção.
struct Port {
    state: State,
    low_speed: bool,
    /// revisão A2 ou anterior do chip: os fios precisam do contorno do erratum E9 para serem lidos
    e9: bool,
    /// milissegundos no estado atual (em `Detached`, com os fios como estão em `line`)
    seen: u16,
    /// último estado dos fios visto em `Detached`
    line: u8,
    /// quadros que faltam para o primeiro pedido depois do reset
    settle: u8,
    /// o pedido de controle em andamento é a sondagem
    probing: bool,
    /// o laço principal foi avisado deste aparelho (e será avisado quando ele sair)
    announced: bool,
    /// consultas seguidas ao controle sem resposta nenhuma
    misses: u8,
    frame: u16,
    /// divisores de clock das máquinas (inteiro << 16 | fração << 8)
    div_tx: [u32; 2],
    div_eop: [u32; 2],
    /// `jmp 4` com J nos pinos laterais: começa um pacote
    tx_start: u16,
    rx: [u8; RX_LEN],
    sof: [u8; TOKEN_LEN],
    sof_len: u8,
    keepalive: [u8; 1],
    ack: [u8; 5],
    /// o ACK pronto para sair pelo FIFO, a partir do terceiro bit (ver `prepare_fs_ack`)
    ack_tail: [u32; 5],
    /// DATA1 vazio, do estágio de status
    zlp: [u8; 12],
    zlp_len: u8,
    /// o pedido da sondagem (os 8 primeiros bytes do descritor do dispositivo), já codificado
    probe: [u8; 32],
    probe_len: u8,
    /// como acabou a última espera por resposta, a da última sondagem que falhou e a da consulta
    /// que deu o controle como tirado
    trace: Trace,
    failed: Trace,
    missed: Trace,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Idle,
    Setup,
    DataIn,
    StatusOut,
    StatusIn,
    Done,
    Failed,
}

/// Um pedido de controle em andamento (o laço principal monta, a interrupção executa).
struct Control {
    stage: Stage,
    addr: u8,
    /// tamanho do pacote do endpoint 0
    max0: u8,
    /// o pacote DATA0 com os 8 bytes do pedido, já codificado
    setup: [u8; 32],
    setup_len: u8,
    /// bytes pedidos no estágio de dados (0 = pedido sem dados)
    want: u16,
    got: u16,
    data1: bool,
    errors: u8,
    waits: u16,
    /// a resposta ao último passo
    trace: Trace,
    data: [u8; CONTROL_LEN],
}

/// O endpoint de interrupção do controle: consultado a cada `interval` quadros.
struct Poll {
    active: bool,
    addr: u8,
    endpoint: u8,
    interval: u8,
    countdown: u8,
    data1: bool,
    report: [u8; 64],
    len: u8,
    /// soma 1 a cada relatório novo
    seq: u32,
    /// endpoint de interrupção de saída (0 = o controle não tem)
    out_endpoint: u8,
    /// um comando para o controle, já codificado, e quantas tentativas ainda tem (0 = nada a mandar)
    out: [u8; 32],
    out_len: u8,
    out_tries: u8,
    out_data1: bool,
    /// o último comando foi confirmado pelo controle
    out_ok: bool,
}

static mut PORT: Port = Port {
    state: State::Detached,
    low_speed: false,
    e9: false,
    seen: 0,
    line: SE0,
    settle: 0,
    probing: false,
    announced: false,
    misses: 0,
    frame: 0,
    div_tx: [0; 2],
    div_eop: [0; 2],
    tx_start: 0,
    rx: [0; RX_LEN],
    sof: [0; TOKEN_LEN],
    sof_len: 0,
    keepalive: [0; 1],
    ack: [0; 5],
    ack_tail: [0; 5],
    zlp: [0; 12],
    zlp_len: 0,
    probe: [0; 32],
    probe_len: 0,
    trace: Trace::NONE,
    failed: Trace::NONE,
    missed: Trace::NONE,
};
static mut CONTROL: Control = Control {
    stage: Stage::Idle,
    addr: 0,
    max0: 8,
    setup: [0; 32],
    setup_len: 0,
    want: 0,
    got: 0,
    data1: false,
    errors: 0,
    waits: 0,
    trace: Trace::NONE,
    data: [0; CONTROL_LEN],
};
static mut POLL: Poll = Poll {
    active: false,
    addr: 0,
    endpoint: 0,
    interval: 1,
    countdown: 0,
    data1: false,
    report: [0; 64],
    len: 0,
    seq: 0,
    out_endpoint: 0,
    out: [0; 32],
    out_len: 0,
    out_tries: 0,
    out_data1: false,
    out_ok: false,
};
/// avisos da interrupção para o laço principal
static CONNECTED: AtomicBool = AtomicBool::new(false);
static DISCONNECTED: AtomicBool = AtomicBool::new(false);
/// uma sondagem acabou sem resposta (o motivo fica em `PORT.failed`)
static PROBE_FAILED: AtomicBool = AtomicBool::new(false);
/// entrou um aparelho de baixa velocidade numa placa em que ele não funciona ([`SE1`])
static BLOCKED: AtomicBool = AtomicBool::new(false);
/// o controle foi dado como tirado por falta de resposta (o motivo fica em `PORT.missed`)
static MISSED: AtomicBool = AtomicBool::new(false);

/// O controle enumerado e os botões dele (só o laço principal mexe).
struct Pad {
    device: Option<Device>,
    bits: u16,
    seq: u32,
    /// relatórios ainda a mostrar no log (os primeiros depois de ligar, para acertar os mapas)
    to_log: u8,
    /// falhas de enumeração já postas no log (ver [`FAIL_LOGS`])
    fail_logs: u8,
    /// VID e PID do aparelho que está na porta: sondado de novo, não repete o log
    last_id: Option<(u16, u16)>,
    /// a última sondagem sem resposta que foi para o log
    last_trace: Option<Trace>,
    /// ainda não chegou relatório deste controle (o primeiro vai sempre para o log)
    fresh: bool,
}

enum Device {
    Hid(Layout, &'static ButtonMap),
    Xinput,
}

static mut PAD: Pad = Pad {
    device: None,
    bits: 0,
    seq: 0,
    to_log: 0,
    fail_logs: 0,
    last_id: None,
    last_trace: None,
    fresh: false,
};

// ---- registradores ----

#[inline(always)]
fn pio() -> &'static pac::pio0::RegisterBlock {
    // SAFETY: o PIO1 é só deste módulo; os registradores são acessados sem referência exclusiva,
    // e quem escreve neles é a interrupção ou o laço principal com ela parada.
    unsafe { &*pac::PIO1::ptr() }
}

/// microssegundos desde o boot (os 32 bits baixos)
#[inline(always)]
fn now() -> u32 {
    // SAFETY: só lê o contador do TIMER0.
    unsafe { (*pac::TIMER0::ptr()).timerawl().read().bits() }
}

#[inline(always)]
fn wait_us(us: u32) {
    let start = now();
    while now().wrapping_sub(start) < us {}
}

/// Escreve `mask` no registrador `set` (0x2000), `clear` (0x3000) ou `xor` (0x1000) que todo
/// registrador do chip tem ao lado: mexe só nos bits pedidos, de uma vez.
#[inline(always)]
fn alias_write(reg: *mut u32, alias: usize, mask: u32) {
    // SAFETY: os chamadores passam registradores do PIO1 e dos pinos 28 e 29, deste módulo.
    unsafe { ((reg as usize + alias) as *mut u32).write_volatile(mask) }
}

#[inline(always)]
fn sm_enable(sm: usize, on: bool) {
    alias_write(
        pio().ctrl().as_ptr(),
        if on { 0x2000 } else { 0x3000 },
        1 << sm,
    );
}

#[inline(always)]
fn sm_restart(sm: usize) {
    alias_write(pio().ctrl().as_ptr(), 0x2000, 1 << (4 + sm));
}

/// Esvazia os dois FIFOs da máquina (trocar a junção dos FIFOs e destrocar faz isso).
#[inline(always)]
fn sm_clear_fifos(sm: usize) {
    let reg = pio().sm(sm).sm_shiftctrl().as_ptr();
    alias_write(reg, 0x1000, 1 << 31);
    alias_write(reg, 0x1000, 1 << 31);
}

/// Executa uma instrução na máquina, na hora.
#[inline(always)]
fn sm_exec(sm: usize, instr: u16) {
    // SAFETY: qualquer valor é uma instrução válida para o registrador.
    pio()
        .sm(sm)
        .sm_instr()
        .write(|w| unsafe { w.bits(u32::from(instr)) });
}

#[inline(always)]
fn set_slot(slot: usize, instr: u32) {
    // SAFETY: idem.
    pio().instr_mem(slot).write(|w| unsafe { w.bits(instr) });
}

#[inline(always)]
fn irq_flags() -> u32 {
    pio().irq().read().bits()
}

#[inline(always)]
fn irq_clear(mask: u32) {
    // SAFETY: escrever 1 limpa a flag.
    pio().irq().write(|w| unsafe { w.bits(mask) });
}

/// O transmissor parou por falta de símbolos (flag que fica marcada até ser limpa).
#[inline(always)]
fn tx_stalled() -> bool {
    pio().fdebug().read().bits() & (1 << (24 + TX)) != 0
}

#[inline(always)]
fn tx_stall_clear() {
    // SAFETY: escrever 1 limpa a flag.
    pio().fdebug().write(|w| unsafe { w.bits(1 << (24 + TX)) });
}

/// Os dois fios: (D- << 1) | D+.
#[inline(always)]
fn line_state(port: &Port) -> u8 {
    // SAFETY: registradores dos pinos 28 e 29 (deste módulo) e a leitura das entradas do SIO.
    unsafe {
        if port.e9 {
            // erratum E9: desligar e religar a entrada escoa a corrente que prende o fio em 1
            let pads = &*pac::PADS_BANK0::ptr();
            for pin in [PIN_DP, PIN_DM] {
                alias_write(pads.gpio(pin).as_ptr(), 0x3000, 1 << 6);
            }
            for _ in 0..8 {
                cortex_m::asm::nop();
            }
            for pin in [PIN_DP, PIN_DM] {
                alias_write(pads.gpio(pin).as_ptr(), 0x2000, 1 << 6);
            }
        }
        // as entradas chegam invertidas (o decodificador quer assim)
        let pins = !(*pac::SIO::ptr()).gpio_in().read().bits();
        (((pins >> PIN_DM) & 1) << 1 | ((pins >> PIN_DP) & 1)) as u8
    }
}

// ---- pacotes na linha (RAM) ----

/// Manda os símbolos de `data` e espera o pacote acabar. Com `arm`, o fim deste pacote solta o
/// detector para ouvir a resposta (ele tem que estar parado: [`park_receiver`]).
#[inline(always)]
fn transfer(port: &Port, data: *const u8, len: usize, arm: bool) {
    // SAFETY: o canal de DMA 6 é só deste módulo, e `data` vale por `len` bytes até o fim da
    // transferência, que esta função espera.
    let ch = unsafe { (*pac::DMA::ptr()).ch(DMA_CH) };
    sm_exec(TX, port.tx_start);
    // SAFETY: endereço e tamanho de um buffer vivo; escrever o tamanho dispara o canal.
    unsafe {
        ch.ch_read_addr().write(|w| w.bits(data as u32));
        ch.ch_al1_trans_count_trig().write(|w| w.bits(len as u32));
    }
    irq_clear(IRQ_TX_EOP);
    if arm {
        // a instrução 0 só roda no fim do pacote, um pacote inteiro depois daqui
        set_slot(0, SLOT0_ARM);
    }
    let start = now();
    let late = || now().wrapping_sub(start) > GUARD_US;
    while ch.ch_ctrl_trig().read().busy().bit_is_set() && !late() {}
    tx_stall_clear();
    if arm {
        // o fim do pacote enviado limpa a flag do detector (ou ele já achou o começo da resposta)
        while irq_flags() & (IRQ_RX_EOP | IRQ_RX_START) == IRQ_RX_EOP && !late() {}
        set_slot(0, SLOT0);
    } else {
        while irq_flags() & IRQ_TX_EOP == 0 && !tx_stalled() && !late() {}
        irq_clear(IRQ_TX_EOP);
    }
    // até a instrução que solta a linha (em baixa velocidade, mais o J que fecha o pacote)
    let done = 2 + u32::from(port.low_speed);
    while pio().sm(TX).sm_addr().read().bits() < done && !tx_stalled() && !late() {}
}

/// Deixa o detector parado na espera do fim de pacote e o decodificador zerado e ligado.
#[inline(always)]
fn park_receiver() {
    sm_enable(EOP, false);
    sm_restart(EOP);
    sm_exec(EOP, OFF_EOP);
    // com o detector parado: uma flag de disparo que sobrou viraria um bit a mais antes do SYNC
    irq_clear(IRQ_RX_ALL);
    sm_enable(RX, false);
    sm_clear_fifos(RX);
    sm_restart(RX);
    sm_exec(RX, OFF_RX);
    sm_exec(RX, SET_X_0);
    sm_enable(RX, true);
    sm_enable(EOP, true);
}

/// Espera o começo da resposta: 3 us em plena velocidade, 12 us em baixa (o prazo da norma é de
/// 16 a 18 tempos de bit).
#[inline(always)]
fn wait_rx_start(port: &Port) -> bool {
    let (start, limit) = (now(), if port.low_speed { 12 } else { 3 });
    while now().wrapping_sub(start) <= limit {
        if irq_flags() & IRQ_RX_START != 0 {
            return true;
        }
    }
    false
}

#[inline(always)]
fn rx_byte() -> Option<u8> {
    if pio().fstat().read().bits() & (1 << (8 + RX)) != 0 {
        return None;
    }
    Some((pio().rxf(RX).read().bits() >> 24) as u8)
}

/// Anota em `port.trace` como acabou uma espera por resposta em que chegaram `n` bytes.
#[inline(always)]
fn note(port: &mut Port, n: usize) {
    port.trace = Trace {
        stage: 0,
        flags: irq_flags() as u8,
        n: n.min(255) as u8,
        first: [
            if n > 0 { port.rx[0] } else { 0 },
            if n > 1 { port.rx[1] } else { 0 },
        ],
    };
}

/// Lê a resposta curta (ACK, NAK ou STALL) a um pacote enviado; 0 se não veio nenhuma.
#[inline(always)]
fn wait_handshake(port: &mut Port) -> u8 {
    if !wait_rx_start(port) {
        note(port, 0);
        return 0;
    }
    let (mut n, mut start) = (0, now());
    // 7 us sem byte e sem fim de pacote: o aparelho saiu no meio
    while now().wrapping_sub(start) <= 7 {
        if n < 2
            && let Some(b) = rx_byte()
        {
            port.rx[n] = b;
            n += 1;
            start = now();
        } else if irq_flags() & IRQ_RX_EOP != 0 {
            break;
        }
    }
    note(port, n);
    if n == 2 && port.rx[0] == packet::SYNC {
        port.rx[1]
    } else {
        0
    }
}

/// Com a resposta já chegando em plena velocidade, deixa o ACK pronto no transmissor parado: é
/// só ligá-lo quando o pacote acabar. A instrução 4 passa a pôr o primeiro bit (K) e a 1 o
/// segundo (J); o FIFO leva do terceiro em diante.
#[inline(always)]
fn prepare_fs_ack(port: &Port) -> bool {
    let start = now();
    // o enchimento do token enviado tem que ter acabado
    while !tx_stalled() {
        if now().wrapping_sub(start) > 1 {
            return false;
        }
    }
    sm_enable(TX, false);
    set_slot(4, u32::from(TX_FS[4] ^ 0x1800 | 0x0300));
    sm_exec(TX, port.tx_start);
    for word in port.ack_tail {
        // SAFETY: qualquer valor serve para o FIFO.
        pio().txf(TX).write(|w| unsafe { w.bits(word) });
    }
    irq_clear(IRQ_TX_EOP);
    tx_stall_clear();
    true
}

/// Desfaz [`prepare_fs_ack`]. Se o ACK não saiu, joga-o fora e deixa o transmissor parado, com a
/// linha solta.
#[inline(always)]
fn restore_fs_tx(port: &Port, sent: bool) {
    set_slot(4, u32::from(TX_FS[4]));
    if !sent {
        sm_clear_fifos(TX);
        sm_exec(TX, 1 | (port.tx_start & 0x1800));
        sm_enable(TX, true);
    }
}

/// Recebe um pacote de dados e responde ACK se o CRC confere. Devolve o tamanho dos dados
/// (`port.rx[2..]`), ou -1 se não veio pacote de dados bom; `port.rx[1]` fica com o PID recebido.
#[inline(always)]
fn receive_and_ack(port: &mut Port) -> i32 {
    let direct = !port.low_speed;
    if !wait_rx_start(port) {
        note(port, 0);
        return -1;
    }
    if direct && !prepare_fs_ack(port) {
        note(port, 0);
        return -1;
    }
    let (mut crc, mut n, mut start) = (packet::CRC16_INIT, 0usize, now());
    loop {
        if let Some(b) = rx_byte() {
            if n < RX_LEN {
                port.rx[n] = b;
            }
            start = now();
            if n >= 2 {
                // sem SYNC e PID; com os dois bytes do CRC, sobra o resíduo
                crc = (crc >> 8) ^ CRC16[usize::from((crc ^ u16::from(b)) & 0xFF)];
            }
            n += 1;
        } else if irq_flags() & IRQ_RX_EOP != 0 {
            // fim do pacote: a resposta tem de 2 a 7 tempos de bit para começar
            if n >= 4 && crc == packet::CRC16_RESIDUE {
                if direct {
                    // espera os fios voltarem ao repouso (J) depois do SE0, até 1 us
                    let wait = now();
                    while line_state(port) != FS_IDLE {
                        if now().wrapping_sub(wait) > 1 {
                            note(port, n);
                            restore_fs_tx(port, false);
                            return -1;
                        }
                    }
                    // liga o transmissor e zera o divisor de clock dele de uma vez
                    alias_write(pio().ctrl().as_ptr(), 0x2000, (1 << TX) | (1 << (8 + TX)));
                    let sent = now();
                    let late = || now().wrapping_sub(sent) > GUARD_US;
                    while irq_flags() & IRQ_TX_EOP == 0 && !late() {}
                    irq_clear(IRQ_TX_EOP);
                    while pio().sm(TX).sm_addr().read().bits() < 2 && !tx_stalled() && !late() {}
                    restore_fs_tx(port, true);
                } else {
                    // baixa velocidade: 2 tempos de bit de folga e o ACK pelo caminho normal
                    wait_us(2);
                    transfer(port, port.ack.as_ptr(), port.ack.len(), false);
                }
                return n as i32 - 4;
            }
            break;
        } else if now().wrapping_sub(start) > 7 {
            break;
        }
    }
    note(port, n);
    if direct {
        restore_fs_tx(port, false);
    }
    -1
}

enum In {
    /// pacote de dados com esse tamanho, já confirmado
    Data(usize),
    /// o aparelho ainda não tem o que mandar
    Nak,
    Stall,
    /// pacote repetido (o ACK anterior se perdeu): confirmado e descartado
    Repeat,
    /// sem resposta, ou resposta com erro
    Error,
}

/// Pede um pacote de dados ao endpoint (token IN) e confirma o que chegar.
#[unsafe(link_section = ".data.usbh_code")]
#[inline(never)]
fn in_transaction(port: &mut Port, addr: u8, endpoint: u8, data1: bool) -> In {
    let mut token = [0u8; TOKEN_LEN];
    let len = packet::encode(&packet::token(pid::IN, addr, endpoint), &mut token);
    park_receiver();
    transfer(port, token.as_ptr(), len, true);
    let got = receive_and_ack(port);
    let got_pid = port.rx[1];
    sm_enable(RX, false);
    port.rx[0] = 0;
    port.rx[1] = 0;
    let expected = if data1 { pid::DATA1 } else { pid::DATA0 };
    match (got, got_pid) {
        (0.., p) if p == expected => In::Data((got as usize).min(RX_LEN - 4)),
        (0.., _) => In::Repeat,
        (_, pid::NAK) => In::Nak,
        (_, pid::STALL) => In::Stall,
        _ => In::Error,
    }
}

/// Manda um token (SETUP ou OUT) ao endpoint e o pacote de dados já codificado; devolve a
/// resposta do aparelho (ACK, NAK, STALL ou 0).
#[unsafe(link_section = ".data.usbh_code")]
#[inline(never)]
fn out_transaction(
    port: &mut Port,
    token_pid: u8,
    addr: u8,
    endpoint: u8,
    data: *const u8,
    len: usize,
) -> u8 {
    let mut token = [0u8; TOKEN_LEN];
    let token_len = packet::encode(&packet::token(token_pid, addr, endpoint), &mut token);
    park_receiver();
    transfer(port, token.as_ptr(), token_len, false);
    transfer(port, data, len, true);
    let answer = wait_handshake(port);
    sm_enable(RX, false);
    port.rx[1] = 0;
    answer
}

/// Guarda em `c.trace` a resposta ao passo `stage` e devolve `answer` como veio.
#[inline(always)]
fn traced(answer: In, port: &Port, c: &mut Control, stage: u8) -> In {
    c.trace = Trace {
        stage,
        ..port.trace
    };
    answer
}

/// Um passo do pedido de controle em andamento.
#[unsafe(link_section = ".data.usbh_code")]
#[inline(never)]
fn control_step(port: &mut Port, c: &mut Control) {
    let fail = |c: &mut Control| {
        c.errors += 1;
        if c.errors >= 3 {
            c.stage = Stage::Failed;
        }
    };
    let wait = |c: &mut Control| {
        c.waits += 1;
        if c.waits > NAK_LIMIT {
            c.stage = Stage::Failed;
        }
    };
    match c.stage {
        Stage::Setup => {
            let len = usize::from(c.setup_len);
            let answer = out_transaction(port, pid::SETUP, c.addr, 0, c.setup.as_ptr(), len);
            c.trace = Trace {
                stage: 1,
                ..port.trace
            };
            if answer == pid::ACK {
                // dados e status começam sempre em DATA1
                c.data1 = true;
                c.errors = 0;
                c.stage = if c.want > 0 {
                    Stage::DataIn
                } else {
                    Stage::StatusIn
                };
            } else {
                fail(c);
            }
        }
        Stage::DataIn => match traced(in_transaction(port, c.addr, 0, c.data1), port, c, 2) {
            In::Data(n) => {
                let at = usize::from(c.got);
                let n_kept = n.min(CONTROL_LEN - at);
                c.data[at..at + n_kept].copy_from_slice(&port.rx[2..2 + n_kept]);
                c.got += n_kept as u16;
                c.data1 = !c.data1;
                c.errors = 0;
                // pacote menor que o do endpoint, ou tudo o que foi pedido: acabou
                if n < usize::from(c.max0) || c.got >= c.want {
                    c.stage = Stage::StatusOut;
                }
            }
            In::Nak | In::Repeat => wait(c),
            In::Stall => c.stage = Stage::Failed,
            In::Error => fail(c),
        },
        Stage::StatusOut => {
            let len = usize::from(port.zlp_len);
            let answer = out_transaction(port, pid::OUT, c.addr, 0, port.zlp.as_ptr(), len);
            c.trace = Trace {
                stage: 3,
                ..port.trace
            };
            match answer {
                pid::ACK => c.stage = Stage::Done,
                pid::NAK => wait(c),
                pid::STALL => c.stage = Stage::Failed,
                _ => fail(c),
            }
        }
        Stage::StatusIn => match traced(in_transaction(port, c.addr, 0, true), port, c, 4) {
            In::Data(_) => c.stage = Stage::Done,
            In::Nak | In::Repeat => wait(c),
            In::Stall => c.stage = Stage::Failed,
            In::Error => fail(c),
        },
        Stage::Idle | Stage::Done | Stage::Failed => {}
    }
}

/// Força os dois fios em 0 por cima do PIO (o reset do barramento), ou devolve-os a ele.
#[inline(always)]
fn drive_se0(on: bool) {
    // SAFETY: registradores dos pinos 28 e 29, deste módulo.
    let io = unsafe { &*pac::IO_BANK0::ptr() };
    // saída forçada em 0 (2) e habilitada (3), ou as duas de volta ao normal
    let (out, oe) = if on { (2, 3) } else { (0, 0) };
    for pin in [PIN_DP, PIN_DM] {
        // SAFETY: os dois campos aceitam qualquer valor de 2 bits; o resto do registrador fica.
        io.gpio(pin)
            .gpio_ctrl()
            .modify(|_, w| unsafe { w.outover().bits(out).oeover().bits(oe) });
    }
}

/// O aparelho saiu (ou nunca esteve lá): para tudo e volta a sondar.
#[inline(always)]
fn detach(port: &mut Port, control: &mut Control, poll: &mut Poll) {
    port.seen = 0;
    port.settle = 0;
    port.state = State::Detached;
    poll.active = false;
    if port.probing {
        port.probing = false;
        control.stage = Stage::Idle;
    } else if !matches!(control.stage, Stage::Idle | Stage::Done) {
        control.stage = Stage::Failed;
    }
    if port.announced {
        port.announced = false;
        DISCONNECTED.store(true, Ordering::Release);
    }
}

/// Um quadro de 1 ms: sonda a porta, mantém o barramento vivo e faz uma transação.
#[unsafe(link_section = ".data.usbh_code")]
#[inline(never)]
fn frame(port: &mut Port, control: &mut Control, poll: &mut Poll) {
    match port.state {
        State::Detached => {
            let line = line_state(port);
            if line != port.line {
                port.line = line;
                port.seen = 0;
            }
            port.seen = port.seen.saturating_add(1);
            match line {
                // porta vazia numa placa sem o R22
                SE0 => {}
                SE1 => {
                    if port.seen == 100 {
                        BLOCKED.store(true, Ordering::Release);
                    }
                }
                _ => {
                    if port.seen >= PROBE_MS {
                        port.low_speed = line == LS_IDLE;
                        port.seen = 0;
                        port.state = State::Reset;
                        drive_se0(true);
                    }
                }
            }
        }
        State::Reset => {
            port.seen += 1;
            if port.seen >= RESET_MS {
                drive_se0(false);
                configure(port);
                port.seen = 0;
                port.settle = SETTLE_MS;
                // os SOF começam já: mais de 3 ms de linha parada e o aparelho se suspende
                port.state = State::Active;
            }
        }
        State::Ignored => {
            port.seen += 1;
            if port.seen >= REPROBE_MS || line_state(port) == SE0 {
                port.seen = 0;
                port.state = State::Detached;
            }
        }
        State::Active => {
            if line_state(port) == SE0 {
                wait_us(1);
                if line_state(port) == SE0 {
                    // tirado da porta (só se vê assim numa placa sem o R22)
                    detach(port, control, poll);
                    return;
                }
            }
            if port.low_speed {
                transfer(port, port.keepalive.as_ptr(), 1, false);
            } else {
                transfer(port, port.sof.as_ptr(), usize::from(port.sof_len), false);
            }
            if port.settle > 0 {
                port.settle -= 1;
                if port.settle == 0 {
                    // a sondagem: quem responder a este pedido está mesmo na porta
                    control.setup = port.probe;
                    control.setup_len = port.probe_len;
                    control.addr = 0;
                    control.max0 = 8;
                    control.want = 8;
                    control.got = 0;
                    control.errors = 0;
                    control.waits = 0;
                    control.stage = Stage::Setup;
                    port.probing = true;
                }
            } else if !matches!(control.stage, Stage::Idle | Stage::Done | Stage::Failed) {
                // o pedido de controle tem a vez
                control_step(port, control);
                if port.probing {
                    match control.stage {
                        Stage::Done => {
                            port.probing = false;
                            port.announced = true;
                            CONNECTED.store(true, Ordering::Release);
                        }
                        Stage::Failed => {
                            port.failed = control.trace;
                            PROBE_FAILED.store(true, Ordering::Release);
                            detach(port, control, poll);
                            return;
                        }
                        _ => {}
                    }
                }
            } else if poll.active {
                // o endpoint do controle; um comando do host para ele tem a vez sobre a consulta
                if poll.out_tries > 0 {
                    let (data, len) = (poll.out.as_ptr(), usize::from(poll.out_len));
                    let answer =
                        out_transaction(port, pid::OUT, poll.addr, poll.out_endpoint, data, len);
                    if answer == pid::ACK {
                        poll.out_data1 = !poll.out_data1;
                        poll.out_ok = true;
                        poll.out_tries = 0;
                    } else {
                        poll.out_tries -= 1;
                    }
                } else if poll.countdown > 0 {
                    poll.countdown -= 1;
                } else {
                    poll.countdown = poll.interval - 1;
                    match in_transaction(port, poll.addr, poll.endpoint, poll.data1) {
                        In::Data(n) => {
                            let n = n.min(poll.report.len());
                            poll.report[..n].copy_from_slice(&port.rx[2..2 + n]);
                            poll.len = n as u8;
                            poll.data1 = !poll.data1;
                            poll.seq = poll.seq.wrapping_add(1);
                            port.misses = 0;
                        }
                        In::Error => {
                            // com o R22 os fios não mostram que o controle saiu: o silêncio mostra
                            port.misses = port.misses.saturating_add(1);
                            if u16::from(port.misses) * u16::from(poll.interval) >= MISS_MS {
                                port.missed = port.trace;
                                MISSED.store(true, Ordering::Release);
                                detach(port, control, poll);
                                return;
                            }
                        }
                        In::Nak | In::Stall | In::Repeat => port.misses = 0,
                    }
                }
            }
            if !port.low_speed {
                // o SOF do próximo quadro
                port.frame = (port.frame + 1) & 0x7FF;
                port.sof_len = packet::encode(&packet::sof(port.frame), &mut port.sof) as u8;
            }
        }
    }
}

#[interrupt]
fn TIMER0_IRQ_0() {
    // SAFETY: PORT, CONTROL e POLL são usados aqui e pelo laço principal só com esta
    // interrupção parada (`cortex_m::interrupt::free`), tudo no núcleo 0; o alarme 0 do TIMER0 é
    // só deste módulo.
    unsafe {
        let timer = &*pac::TIMER0::ptr();
        timer.intr().write(|w| w.bits(1));
        // de 1 em 1 ms sobre o alvo anterior; se um quadro atrasou, recomeça a partir de agora
        let mut next = timer.alarm0().read().bits().wrapping_add(1000);
        let now = timer.timerawl().read().bits();
        if (next.wrapping_sub(now) as i32) < 100 {
            next = now.wrapping_add(1000);
        }
        timer.alarm0().write(|w| w.bits(next));
        frame(
            &mut *addr_of_mut!(PORT),
            &mut *addr_of_mut!(CONTROL),
            &mut *addr_of_mut!(POLL),
        );
    }
}

// ---- daqui para baixo roda no laço principal ----

/// Tira o PIO1 do reset. Chamar antes do núcleo 1 ligar: ele mexe no mesmo registrador.
pub fn unreset(resets: &pac::RESETS) {
    resets.reset().modify(|_, w| w.pio1().clear_bit());
    while resets.reset_done().read().pio1().bit_is_clear() {}
}

/// Divisor de clock de uma máquina do PIO para `hz`, no formato do registrador.
fn clkdiv(sys_hz: u32, hz: u32) -> u32 {
    let div = (u64::from(sys_hz) << 8) / u64::from(hz);
    (((div >> 8) as u32) << 16) | (((div & 0xFF) as u32) << 8)
}

/// Monta o host: programas no PIO1, pinos, DMA e o alarme de 1 ms. `sys_hz` é o clock do sistema
/// (tem que ser múltiplo de 12 MHz). Chamar depois do vídeo ligar (ele tira o DMA do reset).
pub fn init(sys_hz: u32) {
    // SAFETY: o PIO1, o canal de DMA 6, os GPIO 28 e 29 e o alarme 0 do TIMER0 são só deste
    // módulo; a interrupção só é ligada no fim, com tudo pronto.
    unsafe {
        let p = pac::Peripherals::steal();
        while p.RESETS.reset_done().read().dma().bit_is_clear() {}
        let port = &mut *addr_of_mut!(PORT);
        // revisão do chip nos 4 bits altos do CHIP_ID: até a A2 vale o erratum E9
        port.e9 = p.SYSINFO.chip_id().read().bits() >> 28 <= 2;
        port.div_tx = [clkdiv(sys_hz, 48_000_000), clkdiv(sys_hz, 6_000_000)];
        port.div_eop = [clkdiv(sys_hz, 96_000_000), clkdiv(sys_hz, 12_000_000)];
        port.keepalive = [0];
        packet::encode(&[], &mut port.keepalive);
        packet::encode(&[packet::SYNC, pid::ACK], &mut port.ack);
        // a instrução 4 põe o primeiro símbolo e a 1 o segundo: o FIFO começa no terceiro, 4
        // símbolos por palavra nos bits altos (2 deste byte, 2 do próximo; no fim, J de sobra)
        for i in 0..port.ack.len() {
            let next = port.ack.get(i + 1).map_or(0b0101, |b| u32::from(b >> 4));
            port.ack_tail[i] = (u32::from(port.ack[i]) << 28) | (next << 24);
        }
        let zlp = [packet::SYNC, pid::DATA1, 0, 0];
        port.zlp_len = packet::encode(&zlp, &mut port.zlp) as u8;
        let probe = descriptor::setup(0x80, request::GET_DESCRIPTOR, 0x0100, 0, 8);
        port.probe_len = packet::encode(&data0(&probe), &mut port.probe) as u8;
        port.sof_len = packet::encode(&packet::sof(0), &mut port.sof) as u8;

        // pinos: PIO1, entrada invertida (o decodificador quer assim), pull-down (o resistor de
        // host), saída forte e rápida
        for pin in [PIN_DP, PIN_DM] {
            p.PADS_BANK0.gpio(pin).write(|w| {
                w.ie()
                    .set_bit()
                    .od()
                    .clear_bit()
                    .pde()
                    .set_bit()
                    .pue()
                    .clear_bit()
                    .schmitt()
                    .set_bit()
                    .slewfast()
                    .set_bit()
                    .drive()
                    ._12m_a()
                    .iso()
                    .clear_bit()
            });
            p.IO_BANK0
                .gpio(pin)
                .gpio_ctrl()
                .write(|w| w.funcsel().bits(7).inover().bits(1));
        }

        let pio = &p.PIO1;
        pio.ctrl().write(|w| w.bits(0));
        for (i, &instr) in DECODER.iter().enumerate() {
            pio.instr_mem(usize::from(OFF_RX) + i)
                .write(|w| w.bits(u32::from(relocate(instr, OFF_RX))));
        }
        for (i, &instr) in DETECTOR.iter().enumerate() {
            pio.instr_mem(usize::from(OFF_EOP) + i)
                .write(|w| w.bits(u32::from(relocate(instr, OFF_EOP))));
        }
        set_slot(usize::from(OFF_EOP), u32::from(DETECTOR_PARK));

        let (dp, base) = (PIN_DP as u32, PIN_DP as u32);
        // transmissor: 2 pinos laterais, de `set` e de `out` a partir do D+; desloca para a
        // esquerda com reposição automática a cada 8 bits; FIFO dobrado
        let tx = pio.sm(TX);
        tx.sm_execctrl().write(|w| w.bits((4 << 12) | (1 << 7)));
        tx.sm_shiftctrl()
            .write(|w| w.bits((1 << 30) | (8 << 25) | (1 << 17)));
        tx.sm_pinctrl().write(|w| {
            w.bits((2 << 29) | (2 << 26) | (2 << 20) | (base << 10) | (base << 5) | base)
        });
        // decodificador: desloca para a direita, entrega a cada 8 bits, FIFO dobrado, clock cheio
        let rx = pio.sm(RX);
        rx.sm_clkdiv().write(|w| w.bits(1 << 16));
        rx.sm_execctrl().write(|w| {
            w.bits((dp << 24) | ((u32::from(OFF_RX) + 6) << 12) | (u32::from(OFF_RX) << 7))
        });
        rx.sm_shiftctrl()
            .write(|w| w.bits((1 << 31) | (8 << 20) | (1 << 18) | (1 << 16)));
        rx.sm_pinctrl().write(|w| w.bits(dp << 15));
        // zera o estado das três máquinas e dos divisores de clock delas
        alias_write(pio.ctrl().as_ptr(), 0x2000, (0x7 << 4) | (0x7 << 8));
        sm_exec(RX, OFF_RX);
        sm_exec(RX, OSR_ONES);
        // detector: desloca para a esquerda, sem entrega automática
        let eop = pio.sm(EOP);
        eop.sm_shiftctrl().write(|w| w.bits(8 << 20));
        sm_exec(EOP, OFF_EOP);

        // DMA: bytes do buffer para o FIFO do transmissor, no ritmo dele, sem encadear
        let ch = p.DMA.ch(DMA_CH);
        ch.ch_write_addr()
            .write(|w| w.bits(pio.txf(TX).as_ptr() as u32));
        ch.ch_al1_ctrl().write(|w| {
            w.en()
                .set_bit()
                .data_size()
                .size_byte()
                .incr_read()
                .set_bit()
                .incr_write()
                .clear_bit()
                .chain_to()
                .bits(DMA_CH as u8)
                .treq_sel()
                .bits(DREQ_PIO1_TX0)
        });
        configure(port);
        sm_enable(TX, true);
        sm_enable(EOP, true);
        let (echo, n) = loopback(port);
        log!(
            "usb: chip rev {}, fios {:02b}, autoteste {:02x?} ({} bytes)",
            p.SYSINFO.chip_id().read().bits() >> 28,
            line_state(port),
            echo,
            n
        );

        p.TIMER0
            .alarm0()
            .write(|w| w.bits(now().wrapping_add(1000)));
        p.TIMER0.inte().modify(|_, w| w.alarm_0().set_bit());
        cortex_m::peripheral::NVIC::unmask(pac::Interrupt::TIMER0_IRQ_0);
    }
}

/// Manda um SOF com o receptor ouvindo e devolve o que ele entendeu (e quantos bytes vieram): o
/// certo é `80 a5 00 10`. Confere o transmissor, o receptor e os pinos sem depender de aparelho.
fn loopback(port: &mut Port) -> ([u8; 4], usize) {
    park_receiver();
    // o detector parado já marcou a flag de fim de pacote; limpa, ele passa a esperar um começo
    wait_us(2);
    irq_clear(IRQ_RX_EOP);
    wait_us(2);
    transfer(port, port.sof.as_ptr(), usize::from(port.sof_len), false);
    wait_us(20);
    let (mut echo, mut n) = ([0u8; 4], 0);
    while let Some(b) = rx_byte() {
        if n < echo.len() {
            echo[n] = b;
        }
        n += 1;
    }
    sm_enable(RX, false);
    (echo, n)
}

/// O pacote DATA0 com os 8 bytes de um pedido de controle e o CRC, pronto para codificar.
fn data0(setup: &[u8; 8]) -> [u8; 12] {
    let mut packet = [0u8; 12];
    packet[0] = packet::SYNC;
    packet[1] = pid::DATA0;
    packet[2..10].copy_from_slice(setup);
    packet[10..].copy_from_slice(&packet::crc16(setup).to_le_bytes());
    packet
}

/// Soma o endereço do programa aos saltos (`jmp`, os 3 bits altos em 0).
fn relocate(instr: u16, offset: u16) -> u16 {
    if instr >> 13 == 0 {
        instr + offset
    } else {
        instr
    }
}

/// Ajusta as três máquinas para a velocidade do aparelho (`port.low_speed`). O barramento tem
/// que estar parado.
fn configure(port: &mut Port) {
    let ls = usize::from(port.low_speed);
    let program = if port.low_speed { &TX_LS } else { &TX_FS };
    // (pino do salto, pino de entrada) do detector; o decodificador salta pelo fio de dados
    let (data, other) = if port.low_speed {
        (PIN_DM as u32, PIN_DP as u32)
    } else {
        (PIN_DP as u32, PIN_DM as u32)
    };
    // J nos pinos laterais: bits 12-11 da instrução (1 = D+, 2 = D-)
    let side_j: u16 = if port.low_speed { 0x1000 } else { 0x0800 };
    port.tx_start = 4 | side_j;
    sm_clear_fifos(TX);
    for (i, &instr) in program.iter().enumerate() {
        set_slot(i, u32::from(instr));
    }
    let pio = pio();
    // SAFETY: valores montados conforme o datasheet, com o barramento parado.
    unsafe {
        pio.sm(TX).sm_clkdiv().write(|w| w.bits(port.div_tx[ls]));
        // solta a linha e para na espera de símbolos
        sm_exec(TX, 2 | side_j);
        pio.sm(RX)
            .sm_execctrl()
            .modify(|r, w| w.bits(r.bits() & !(0x1F << 24) | (data << 24)));
        pio.sm(EOP).sm_execctrl().write(|w| {
            w.bits(
                (other << 24) | ((u32::from(OFF_EOP) + 9) << 12) | ((u32::from(OFF_EOP) + 3) << 7),
            )
        });
        pio.sm(EOP).sm_pinctrl().write(|w| w.bits(data << 15));
        pio.sm(EOP).sm_clkdiv().write(|w| w.bits(port.div_eop[ls]));
    }
}

#[derive(Clone, Copy)]
enum Fail {
    /// o aparelho recusou, sumiu ou respondeu com erro (com a resposta ao último passo)
    Device(Trace),
    /// passou de 1 s
    Timeout,
}

/// Faz um pedido de controle e espera a resposta (até 1 s). Os dados recebidos ficam em `out`.
fn control(addr: u8, max0: u8, setup: [u8; 8], out: &mut [u8]) -> Result<usize, Fail> {
    let started = cortex_m::interrupt::free(|_| {
        // SAFETY: com a interrupção parada, só este código mexe em PORT e CONTROL.
        let (port, c) = unsafe { (&*addr_of_mut!(PORT), &mut *addr_of_mut!(CONTROL)) };
        if port.state != State::Active || port.probing {
            // o aparelho saiu entre um pedido e outro
            return false;
        }
        c.setup_len = packet::encode(&data0(&setup), &mut c.setup) as u8;
        c.addr = addr;
        c.max0 = max0;
        // só pedidos de leitura têm estágio de dados aqui
        let want = u16::from_le_bytes([setup[6], setup[7]]);
        c.want = if setup[0] & 0x80 != 0 {
            want.min(CONTROL_LEN as u16)
        } else {
            0
        };
        c.got = 0;
        c.errors = 0;
        c.waits = 0;
        c.trace = Trace::NONE;
        c.stage = Stage::Setup;
        true
    });
    if !started {
        return Err(Fail::Device(Trace::NONE));
    }
    let start = now();
    loop {
        // SAFETY: como acima.
        let (stage, trace) = cortex_m::interrupt::free(|_| unsafe {
            let c = &*addr_of_mut!(CONTROL);
            (c.stage, c.trace)
        });
        match stage {
            Stage::Done => break,
            Stage::Failed => return Err(Fail::Device(trace)),
            _ if now().wrapping_sub(start) > 1_000_000 => {
                // SAFETY: como acima.
                cortex_m::interrupt::free(|_| unsafe {
                    (*addr_of_mut!(CONTROL)).stage = Stage::Idle;
                });
                return Err(Fail::Timeout);
            }
            _ => {}
        }
    }
    cortex_m::interrupt::free(|_| {
        // SAFETY: como acima.
        let c = unsafe { &mut *addr_of_mut!(CONTROL) };
        let n = usize::from(c.got).min(out.len());
        out[..n].copy_from_slice(&c.data[..n]);
        c.stage = Stage::Idle;
        Ok(n)
    })
}

/// Endereço, descritores e configuração de um aparelho que respondeu à sondagem (os 8 primeiros
/// bytes do descritor dele estão em `CONTROL.data`). Devolve o controle pronto para ser lido.
/// `Err(true)`: é um aparelho, mas não um controle (não adianta insistir); `Err(false)`: algo
/// falhou no caminho, e a porta volta a ser sondada.
fn enumerate(pad: &mut Pad) -> Result<Device, bool> {
    let (low_speed, max0) = cortex_m::interrupt::free(|_| {
        // SAFETY: com a interrupção parada, só este código mexe em PORT e CONTROL.
        unsafe {
            (
                (*addr_of_mut!(PORT)).low_speed,
                (*addr_of_mut!(CONTROL)).data[7],
            )
        }
    });
    // o byte 7 do descritor é o tamanho do pacote do endpoint 0
    let max0 = if matches!(max0, 8 | 16 | 32 | 64) {
        max0
    } else {
        8
    };
    let mut buf = [0u8; CONTROL_LEN];
    // GET_DESCRIPTOR: ao dispositivo (0x80) ou, para o de relatório HID, à interface (0x81)
    let get = |addr, to: u8, value: u16, index, len: usize, buf: &mut [u8; CONTROL_LEN]| {
        let setup = descriptor::setup(to, request::GET_DESCRIPTOR, value, index, len as u16);
        control(addr, max0, setup, &mut buf[..len])
    };
    let fail_logs = &mut pad.fail_logs;
    let mut step = |what: &str, r: Result<usize, Fail>| {
        if let Err(e) = r
            && *fail_logs < FAIL_LOGS
        {
            *fail_logs += 1;
            match e {
                Fail::Device(trace) => log!("usb: {} falhou ({:?})", what, trace),
                Fail::Timeout => log!("usb: {} nao terminou em 1 s", what),
            }
        }
        r.map_err(|_| false)
    };
    let set_address = descriptor::setup(0, request::SET_ADDRESS, 1, 0, 0);
    step("endereco", control(0, max0, set_address, &mut []))?;
    wait_us(5000);
    step(
        "descritor do dispositivo",
        get(1, 0x80, 0x0100, 0, 18, &mut buf),
    )?;
    let id = (
        u16::from_le_bytes([buf[8], buf[9]]),
        u16::from_le_bytes([buf[10], buf[11]]),
    );
    // um aparelho que não é controle é sondado de novo de tempos em tempos: não repete o log
    let known = pad.last_id == Some(id);
    pad.last_id = Some(id);
    if !known {
        log!(
            "usb: {:04x}:{:04x} de {} velocidade, endpoint 0 de {} bytes",
            id.0,
            id.1,
            if low_speed { "baixa" } else { "plena" },
            max0
        );
    }
    // Os nomes do aparelho (idiomas, fabricante, produto e série), que todo computador pede ao
    // ligar um aparelho. O texto não é usado, mas os controles que trocam de modo sozinhos
    // (8BitDo) só ficam no modo em que se apresentaram se o aparelho pedir: sem isto, saem da
    // porta meio segundo depois de configurados e voltam como controle de Switch.
    let names = [buf[14], buf[15], buf[16]];
    let _ = get(1, 0x80, 0x0300, 0, 255, &mut buf);
    for index in names {
        if index != 0 {
            // 0x0409: inglês dos EUA, o idioma que todo aparelho tem
            let _ = get(1, 0x80, 0x0300 | u16::from(index), 0x0409, 255, &mut buf);
        }
    }
    step(
        "configuracao (9 bytes)",
        get(1, 0x80, 0x0200, 0, 9, &mut buf),
    )?;
    let total = usize::from(u16::from_le_bytes([buf[2], buf[3]])).clamp(9, CONTROL_LEN);
    let n = step("configuracao", get(1, 0x80, 0x0200, 0, total, &mut buf))?;
    let Some(found) = descriptor::find_pad(&buf[..n]) else {
        if !known {
            log!("usb: nao e um controle (configuracao: {:02x?})", &buf[..n]);
        }
        return Err(true);
    };
    if !known {
        log!("usb: {:?}", found);
    }
    let configure = descriptor::setup(
        0,
        request::SET_CONFIGURATION,
        u16::from(found.configuration),
        0,
        0,
    );
    step(
        "ativar a configuracao",
        control(1, max0, configure, &mut []),
    )?;
    arm(&found);
    let device = match found.kind {
        PadKind::Xinput => {
            // O que o xpad do Linux faz ao ligar um controle de Xbox 360, na mesma ordem: acende
            // a luz do jogador 1 e faz o pedido que o driver de XInput do Windows faz. Controles de
            // terceiros (HORI, GameSir) só começam a mandar os botões depois desse pedido; o 8BitDo
            // o recusa, e tanto faz.
            let led = send(&[0x01, 0x03, 0x02]);
            let hello = descriptor::setup(0xC1, 0x01, 0x0100, 0, 20);
            let answer = control(1, max0, hello, &mut buf[..20]);
            if !known {
                log!(
                    "usb: luz do jogador {}, pedido do XInput {}",
                    if led { "aceita" } else { "sem resposta" },
                    if answer.is_ok() { "aceito" } else { "recusado" }
                );
            }
            Device::Xinput
        }
        PadKind::Hid { report_len } => {
            // relatórios só quando algo muda (o aparelho pode recusar: tanto faz)
            let idle = descriptor::setup(0x21, request::SET_IDLE, 0, u16::from(found.interface), 0);
            let _ = control(1, max0, idle, &mut []);
            let len = usize::from(report_len).min(CONTROL_LEN);
            let value = u16::from(kind::HID_REPORT) << 8;
            let n = step(
                "descritor de relatorio",
                get(1, 0x81, value, u16::from(found.interface), len, &mut buf),
            )?;
            if !known {
                log!("usb: descritor de relatorio: {:02x?}", &buf[..n]);
            }
            let Some(layout) = Layout::parse(&buf[..n]) else {
                if !known {
                    log!("usb: o descritor de relatorio nao tem botoes de controle");
                }
                return Err(true);
            };
            Device::Hid(layout, usb_core::pad::button_map(id.0, id.1))
        }
    };
    Ok(device)
}

/// Manda um comando de até 8 bytes ao controle, pelo endpoint de interrupção de saída, e espera
/// a confirmação dele (até 150 ms). Só depois de [`arm`].
fn send(data: &[u8]) -> bool {
    let queued = cortex_m::interrupt::free(|_| {
        // SAFETY: com a interrupção parada, só este código mexe em PORT e POLL.
        let (port, poll) = unsafe { (&*addr_of_mut!(PORT), &mut *addr_of_mut!(POLL)) };
        if port.state != State::Active || !poll.active || poll.out_endpoint == 0 || data.len() > 8 {
            return false;
        }
        let mut packet = [0u8; 12];
        let end = 2 + data.len();
        packet[0] = packet::SYNC;
        packet[1] = if poll.out_data1 {
            pid::DATA1
        } else {
            pid::DATA0
        };
        packet[2..end].copy_from_slice(data);
        packet[end..end + 2].copy_from_slice(&packet::crc16(data).to_le_bytes());
        poll.out_len = packet::encode(&packet[..end + 2], &mut poll.out) as u8;
        poll.out_ok = false;
        // NAK conta como tentativa: 100 quadros dão 100 ms para o controle aceitar
        poll.out_tries = 100;
        true
    });
    if !queued {
        return false;
    }
    let start = now();
    loop {
        // SAFETY: como acima.
        let (tries, ok) = cortex_m::interrupt::free(|_| unsafe {
            let poll = &mut *addr_of_mut!(POLL);
            if now().wrapping_sub(start) > 150_000 {
                // o controle saiu no meio
                poll.out_tries = 0;
            }
            (poll.out_tries, poll.out_ok)
        });
        if tries == 0 {
            return ok;
        }
    }
}

/// Começa a consultar o endpoint do controle.
fn arm(pad: &PadEndpoint) {
    cortex_m::interrupt::free(|_| {
        // SAFETY: com a interrupção parada, só este código mexe em POLL.
        let poll = unsafe { &mut *addr_of_mut!(POLL) };
        poll.addr = 1;
        poll.endpoint = pad.endpoint;
        poll.interval = pad.interval.clamp(1, 32);
        poll.countdown = 0;
        poll.data1 = false;
        poll.len = 0;
        poll.out_endpoint = pad.out_endpoint;
        poll.out_tries = 0;
        poll.out_data1 = false;
        poll.active = true;
        // SAFETY: como acima, para PORT.
        unsafe { (*addr_of_mut!(PORT)).misses = 0 };
    });
}

/// Os botões do controle USB no formato do SNES (0 sem controle). Chamar uma vez por quadro de
/// vídeo: também é aqui que um controle que acabou de entrar é enumerado.
pub fn pad() -> u16 {
    // SAFETY: PAD só é usado aqui, pelo laço principal.
    let pad = unsafe { &mut *addr_of_mut!(PAD) };
    if MISSED.swap(false, Ordering::AcqRel) {
        // SAFETY: com a interrupção parada, só este código mexe em PORT e POLL.
        let (trace, reports) = cortex_m::interrupt::free(|_| unsafe {
            ((*addr_of_mut!(PORT)).missed, (*addr_of_mut!(POLL)).seq)
        });
        log!(
            "usb: o controle parou de responder ({:?}, {} relatorios ate aqui)",
            trace,
            reports
        );
    }
    if DISCONNECTED.swap(false, Ordering::AcqRel) {
        log!("usb: aparelho tirado");
        pad.device = None;
        pad.bits = 0;
    }
    if BLOCKED.swap(false, Ordering::AcqRel) {
        log!(
            "usb: aparelho de baixa velocidade: nao funciona nesta porta sem tirar o resistor R22"
        );
    }
    if PROBE_FAILED.swap(false, Ordering::AcqRel) {
        // SAFETY: com a interrupção parada, só este código mexe em PORT.
        let trace = cortex_m::interrupt::free(|_| unsafe { (*addr_of_mut!(PORT)).failed });
        // a porta está vazia: o próximo aparelho é outro
        pad.last_id = None;
        pad.fail_logs = 0;
        if pad.last_trace != Some(trace) {
            pad.last_trace = Some(trace);
            log!("usb: nenhum aparelho respondeu na porta ({:?})", trace);
        }
    }
    if CONNECTED.swap(false, Ordering::AcqRel) {
        match enumerate(pad) {
            Ok(device) => {
                pad.device = Some(device);
                pad.to_log = 40;
                pad.fresh = true;
                pad.fail_logs = 0;
                pad.last_trace = None;
                log!("usb: controle pronto");
            }
            Err(ignore) => {
                pad.device = None;
                cortex_m::interrupt::free(|_| {
                    // SAFETY: com a interrupção parada, só este código mexe em PORT e POLL.
                    let (port, poll) =
                        unsafe { (&mut *addr_of_mut!(PORT), &mut *addr_of_mut!(POLL)) };
                    poll.active = false;
                    port.announced = false;
                    // se o aparelho saiu no meio, a interrupção já pôs a porta em `Detached`
                    if port.state == State::Active {
                        port.seen = 0;
                        port.state = if ignore {
                            State::Ignored
                        } else {
                            State::Detached
                        };
                    }
                });
            }
        }
    }
    let Some(device) = &pad.device else {
        return 0;
    };
    let mut report = [0u8; 64];
    let (seq, len) = cortex_m::interrupt::free(|_| {
        // SAFETY: com a interrupção parada, só este código mexe em POLL.
        let poll = unsafe { &*addr_of_mut!(POLL) };
        report = poll.report;
        (poll.seq, usize::from(poll.len))
    });
    if seq != pad.seq {
        pad.seq = seq;
        let report = &report[..len];
        let bits = match device {
            Device::Hid(layout, map) => layout.decode(map, report),
            Device::Xinput => usb_core::pad::decode_xinput(report),
        };
        // o primeiro relatório e os que mudam os botões (ou que não deram para entender)
        if pad.to_log > 0 && (pad.fresh || bits != Some(pad.bits)) {
            pad.to_log -= 1;
            pad.fresh = false;
            log!("usb: relatorio {:02x?} -> botoes {:04x?}", report, bits);
        }
        if let Some(bits) = bits {
            pad.bits = bits;
        }
    }
    pad.bits
}
