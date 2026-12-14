//! PPU 2C02 (NTSC), por ponto: 341 pontos x 262 linhas, 3 pontos por ciclo de CPU.
//! Referências: NESdev Wiki (PPU rendering, PPU scrolling) e o NesPpu do Mesen.
//! Porte de `firmware/src/nes/ppu.c`: [`Ppu::step`] é a referência ponto a ponto e [`Ppu::run`]
//! o caminho rápido, que tem que dar exatamente o mesmo resultado.
//!
//! Diferenças de forma em relação ao C, sem mudar o comportamento:
//! - as páginas de CHR e de tabela de nomes são deslocamentos (em `chr_rom` e em `vram`) em vez
//!   de ponteiros;
//! - a subida de A12 que o MMC3 conta não chama o mapper: soma em `a12_rises`, que o sistema
//!   consome logo depois de andar com a PPU ([`Ppu::take_a12_rises`]). O mapper só muda de estado
//!   em escrita do CPU, e o sistema sincroniza a PPU antes de cada uma, então a ordem é a mesma.
//!
//! As linhas em que o CPU não mexe no meio não são desenhadas aqui: vão para a fila de
//! [`crate::line`], e `fb` só está em dia no fim do quadro (ou depois de [`Ppu::settle`]).

use crate::line::{Line, Lut, NO_CHR, Queue, Sprites, Tile, VRAM};

/// paleta 2C02 comum aos emuladores (RGB), para mostrar o `fb`
#[rustfmt::skip]
pub const PALETTE: [[u8; 3]; 64] = [
    [84,84,84],[0,30,116],[8,16,144],[48,0,136],[68,0,100],[92,0,48],[84,4,0],[60,24,0],
    [32,42,0],[8,58,0],[0,64,0],[0,60,0],[0,50,60],[0,0,0],[0,0,0],[0,0,0],
    [152,150,152],[8,76,196],[48,50,236],[92,30,228],[136,20,176],[160,20,100],[152,34,32],[120,60,0],
    [84,90,0],[40,114,0],[8,124,0],[0,118,40],[0,102,120],[0,0,0],[0,0,0],[0,0,0],
    [236,238,236],[76,154,236],[120,124,236],[176,98,236],[228,84,236],[236,88,180],[236,106,100],[212,136,32],
    [160,170,0],[116,196,0],[76,208,32],[56,204,108],[56,180,204],[60,60,60],[0,0,0],[0,0,0],
    [236,238,236],[168,204,236],[188,188,236],[212,178,236],[236,174,236],[236,174,212],[236,180,176],[228,196,144],
    [204,210,120],[180,222,120],[168,226,144],[152,226,180],[160,214,228],[160,162,160],[0,0,0],[0,0,0],
];

pub const W: usize = 256;
pub const H: usize = 240;
const PRE_LINE: i32 = 261;
const LINE_DOTS: i32 = 341;
const FRAME_DOTS: i32 = 262 * LINE_DOTS;

/// bit b de i vai para o bit 2b: junta dois planos de padrão em pares de bits
const SPREAD: [u16; 256] = {
    let mut t = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut b = 0;
        while b < 8 {
            if i & (1 << b) != 0 {
                t[i] |= 1 << (b * 2);
            }
            b += 1;
        }
        i += 1;
    }
    t
};

/// Quantas linhas a previsão de A12 olha de uma vez com sprites 8x16; passou disso, ela é refeita
/// de lá (uma escrita no meio da tela a joga fora, e olhar a tela toda cada vez sairia caro).
const A12_LINES: u32 = 32;

/// A12 seguido busca a busca, como em [`Ppu::track_a12`], para contar as subidas que faltam.
struct A12Walk {
    a12: bool,
    low_since: u32,
    /// o contador de pontos de agora
    dots: u32,
    need: u32,
}

impl A12Walk {
    /// Um bloco de 8 pontos de buscas que começa daqui a `k` pontos (1 = o próximo) ou já
    /// começou, com o padrão em $1000 se `high`. Devolve em quantos pontos sai a última subida
    /// que faltava, se for nele.
    fn tile(&mut self, k: i32, high: bool) -> Option<u32> {
        if self.a12 {
            // a leitura do nome ou, se ela já passou, a do atributo
            let fall = if k >= 1 { k } else { k + 2 };
            if fall >= 1 {
                self.a12 = false;
                self.low_since = self.dots.wrapping_add(fall as u32);
            }
        }
        if high && !self.a12 {
            // os dois planos do padrão
            let rise = if k >= -3 { k + 4 } else { k + 6 };
            if rise >= 1 {
                self.a12 = true;
                let dots = self.dots.wrapping_add(rise as u32);
                if dots.wrapping_sub(self.low_since) > 10 {
                    self.need -= 1;
                    return (self.need == 0).then_some(rise as u32);
                }
            }
        }
        None
    }
}

/// Para cada rolagem fina (0-7), os pixels do bloco que ainda são do tile que está saindo: um
/// byte 0xFF por pixel, os pixels 0-3 na primeira palavra e os 4-7 na segunda (o pixel mais à
/// esquerda no byte mais baixo).
const BLEND: [(u32, u32); 8] = [
    (0xFFFF_FFFF, 0xFFFF_FFFF),
    (0xFFFF_FFFF, 0x00FF_FFFF),
    (0xFFFF_FFFF, 0x0000_FFFF),
    (0xFFFF_FFFF, 0x0000_00FF),
    (0xFFFF_FFFF, 0),
    (0x00FF_FFFF, 0),
    (0x0000_FFFF, 0),
    (0x0000_00FF, 0),
];

/// pontos entre a escrita em $2006 e `v` mudar (medido no Visual 2C02, segundo o Mesen)
const V_DELAY: u8 = 3;

/// onde ficam, em [`Ppu::vram`], as quatro tabelas de nomes de 1 KB
pub const NAMES: u16 = 0x8000;

/// A paleta ao ligar: a que o blargg leu no console dele (teste `power_up_palette`), como no
/// Mesen. No chip real ela varia.
#[rustfmt::skip]
const POWER_ON_PALETTE: [u8; 32] = [
    0x09,0x01,0x00,0x01,0x00,0x02,0x02,0x0D,0x08,0x10,0x08,0x24,0x00,0x00,0x04,0x2C,
    0x09,0x01,0x34,0x03,0x00,0x04,0x00,0x14,0x08,0x3A,0x00,0x02,0x00,0x20,0x2C,0x08,
];

/// Onde a flag de sprites demais ($2002, bit 5) liga, da linha `from` em diante: a linha (H = não
/// liga mais) e o ponto dela.
#[derive(Clone, Copy)]
struct Crowded {
    from: u8,
    line: u8,
    dot: u8,
}

/// nenhuma linha está entre `from` e `line`: ninguém procurou ainda
const CROWDED_UNKNOWN: Crowded = Crowded {
    from: 0xFF,
    line: 0,
    dot: 0,
};

/// quantas vezes por quadro a tabela de cores do fundo pode ser refeita; passou disso (paleta
/// trocada linha a linha), o resto do quadro sai pixel a pixel
const LUT_BUILDS_PER_FRAME: u8 = 4;

/// O incremento de Y do "loopy" sobre um valor de `v` (ver [`Ppu::inc_y`]).
#[inline(always)]
fn inc_y_of(mut v: u16) -> u16 {
    if v & 0x7000 != 0x7000 {
        return v + 0x1000;
    }
    v &= !0x7000;
    let mut y = (v & 0x03E0) >> 5;
    if y == 29 {
        y = 0;
        v ^= 0x0800;
    } else if y == 31 {
        y = 0;
    } else {
        y += 1;
    }
    (v & !0x03E0) | (y << 5)
}

/// Os pixels de sprite de um bloco por cima do fundo que já está em `out`. `solid` tem um bit
/// por pixel do fundo que não é transparente (o bit 7 é o da esquerda). Devolve se o sprite 0
/// acertou o fundo (não vale na última coluna da tela).
#[inline(never)]
fn overlay_sprites(
    out: &mut [u8; 8],
    sprites: &[u8; 8],
    palette: &[u8; 32],
    grey: u8,
    solid: u8,
    last_column: bool,
) -> bool {
    let mut hit = false;
    for (k, (o, &sp)) in out.iter_mut().zip(sprites).enumerate() {
        if sp & 3 == 0 {
            continue;
        }
        let on_bg = solid & (0x80 >> k) != 0;
        if sp & 0x40 != 0 && on_bg && !(last_column && k == 7) {
            hit = true;
        }
        // o sprite só fica atrás de fundo que não é transparente
        if !(on_bg && sp & 0x20 != 0) {
            // com cor, o índice nunca cai nos espelhos $3F10/14/18/1C
            *o = palette[usize::from(0x10 | (sp & 0x0F))] & grey;
        }
    }
    hit
}

#[inline(always)]
fn pal_index(a: u16) -> usize {
    let i = a & 0x1F;
    // $3F10/14/18/1C espelham $3F00/04/08/0C
    usize::from(if i & 0x13 == 0x10 { i & !0x10 } else { i })
}

#[inline(always)]
fn reverse8(b: u8) -> u8 {
    b.reverse_bits()
}

/// O byte do registrador de atributos para um tile: todos os bits iguais ao bit `bit` de `att`.
#[inline(always)]
fn att_byte(att: u8, bit: u8) -> u16 {
    if att & bit != 0 { 0xFF } else { 0 }
}

#[repr(C)]
pub struct Ppu<'a> {
    // registradores
    pub ctrl: u8,
    pub mask: u8,
    pub status: u8,
    pub oam_addr: u8,
    /// endereço de VRAM atual e temporário ("loopy")
    pub v: u16,
    pub t: u16,
    pub fine_x: u8,
    /// trava de 1ª/2ª escrita em $2005/$2006
    pub w: bool,
    /// O endereço escrito em $2006 só chega a `v` [`V_DELAY`] pontos depois: o valor que espera
    /// e quantos pontos faltam (0 = nada esperando).
    v_next: u16,
    v_wait: u8,
    /// Um acesso a $2007 à vista (ver [`Ppu::port_seen`]): em quantos pontos ele acaba, com `v`
    /// andando (0 = nenhum), e a escrita que ele leva.
    port_wait: u8,
    port_data: Option<u8>,
    /// a última leitura de $2002 não mudou nada na PPU: outra igual logo depois daria no mesmo
    pub quiet_poll: bool,
    /// buffer de leitura de $2007
    pub read_buf: u8,
    /// barramento de dados interno (open bus da PPU)
    pub io_db: u8,
    /// quadro em que cada bit de `io_db` foi renovado (o bit volta a 0 depois de ~600 ms)
    pub db_stamp: [u32; 8],

    // memória: padrões e nomes em páginas de 1 KB, mapeadas pelo mapper
    /// deslocamento de cada página de 1 KB de $0000-$1FFF (em `vram` se `chr_writable`);
    /// mudar só por [`Ppu::set_chr`]
    pub chr: [u32; 8],
    /// as páginas de CHR-ROM, como a tabela de ponteiros do C (tamanho fixo: sem checagem de
    /// limite na busca de padrões)
    chr_page: [&'a [u8; 0x400]; 8],
    /// As páginas de CHR-ROM das buscas de sprites: as mesmas de `chr_page`, menos no MMC5, que
    /// tem bancos só para elas ([`Ppu::set_spr_chr`]).
    spr_page: [&'a [u8; 0x400]; 8],
    pub chr_writable: bool,
    /// deslocamento em `vram` de cada tabela de nomes
    pub nt: [u16; 4],
    /// a quarta tabela de `vram` é a de preenchimento do MMC5: a PPU só lê
    pub fill_table: bool,
    /// MMC2 e MMC4: buscar o plano alto do tile $FD ou $FE troca o banco de 4 KB da metade dele
    /// ([`Ppu::latch_check`])
    pub latch_hook: bool,
    /// no MMC2, em $0000-$0FFF só a linha 0 do tile troca
    pub latch_narrow: bool,
    /// por metade da CHR: qual dos dois bancos está à vista (0 = o do tile $FD, 1 = o do $FE)
    pub latch: [u8; 2],
    /// por metade da CHR: o deslocamento dos dois bancos
    pub latch_chr: [[u32; 2]; 2],
    /// o cartucho conta as linhas pelo começo das buscas (MMC5)
    pub line_hook: bool,
    /// MMC5: as buscas do fim da linha anterior saíram, e o começo desta vai contar
    line_ready: bool,
    /// MMC5: linhas contadas neste quadro (0 = a PPU não está desenhando)
    pub line_count: u16,
    /// MMC5: a linha que o jogo espera (0 = nenhuma)
    pub line_target: u16,
    /// MMC5: a contagem passou por `line_target`; quem consome é o sistema
    pub line_hit: bool,
    /// Quantas subidas de A12 (`a12_hook`) ou passagens por `line_target` (`line_hook`) faltam
    /// para o cartucho pedir a IRQ; 0 = ele não vai pedir. Só serve para
    /// [`Ppu::dots_to_event`].
    pub irq_need: u32,
    /// o cartucho conta subidas de A12 (MMC3)
    pub a12_hook: bool,
    pub a12_rises: u32,
    pub a12: bool,
    /// contador de pontos, para o filtro do A12
    pub dots: u32,
    pub a12_low_since: u32,
    /// `dots` absoluto do próximo evento previsto
    pub next_event_dot: u32,
    pub event_valid: bool,
    pub palette: [u8; 32],

    // temporização
    /// 0-239 visível, 240 pós, 241-260 vblank, 261 pré-render
    pub scanline: i16,
    /// 0-340
    pub dot: u16,
    pub odd_frame: bool,
    pub frame: u32,
    /// nível da linha NMI (ativa quando vblank e NMI habilitado)
    pub nmi_out: bool,
    /// $2002 lido 1 ponto antes do vblank: o flag não sobe neste quadro
    pub prevent_vbl: bool,
    /// fundo ou sprites ligados, com o atraso de 1 ponto do chip real
    pub rendering: bool,
    /// o mesmo com mais um ponto de atraso: é o que os incrementos e as cópias de `v` seguem
    scrolling: bool,
    pub frame_done: bool,

    // pipeline de fundo
    pub bg_lo: u16,
    pub bg_hi: u16,
    pub at_lo: u16,
    pub at_hi: u16,
    pub nt_byte: u8,
    pub at_byte: u8,
    /// endereço do padrão do tile que está sendo buscado, montado na leitura do nome: trocar a
    /// tabela em $2000 no meio do tile só vale para o próximo
    pat_addr: u16,
    pub pat_lo: u8,
    pub pat_hi: u8,

    // sprites da linha atual
    pub spr_count: u8,
    pub spr_x: [u8; 8],
    pub spr_attr: [u8; 8],
    pub spr_lo: [u8; 8],
    pub spr_hi: [u8; 8],
    /// endereço do padrão de cada sprite (buscado em 257-320)
    pub spr_addr: [u16; 8],
    pub spr0_in_line: bool,
    pub spr_line_ok: bool,
    /// bit n = algum sprite opaco nos pixels 8n..8n+7
    pub spr_chunks: u32,

    // vetores grandes no fim: os campos de todo ponto ficam a deslocamento pequeno
    pub chr_rom: &'a [u8],
    /// as linhas que ainda vão ser desenhadas em `fb`
    pub queue: Queue<'a>,
    /// A RAM que a PPU enxerga, do cartucho e do console: até 32 KB de padrões e, a partir de
    /// [`NAMES`], quatro tabelas de nomes. O console tem as duas primeiras; as outras são da
    /// placa de quatro telas, ou a ExRAM e a tabela de preenchimento do MMC5. Quem escreve nela
    /// chama [`Ppu::settle`] antes: as linhas da fila ainda vão lê-la.
    pub vram: [u8; VRAM],
    /// mudar só pelo registrador $2004, ou avisar com [`Ppu::oam_changed`]
    pub oam: [u8; 256],
    /// sprites da linha por pixel: cor 0-1, paleta 2-3, atrás 5, sprite 0 bit 6
    pub spr_line: [u8; 256],
    /// Para cada linha visível, os sprites da OAM que a cobrem (bit i = sprite i), para sprites
    /// de `spr_rows_h` linhas. [`Ppu::spr_rows_ready`] a refaz quando a OAM ou a altura mudam: a
    /// avaliação de sprites e a previsão de A12 olham só os sprites da linha, em vez dos 64.
    spr_rows: [u64; H],
    /// 0 = por fazer
    spr_rows_h: u8,
    /// vale enquanto `spr_rows_h` vale (ver [`Ppu::crowded_from`])
    crowded: Crowded,
    /// A cor final (já com o modo cinza) de 4 pixels de fundo de uma vez, por atributo: o índice
    /// junta 4 bits do plano alto e 4 do baixo. Vale para a paleta e o cinza guardados em
    /// `lut_pal` e `lut_grey`; [`Ppu::bg_lut_ready`] a refaz quando eles mudam.
    pub bg_lut: Lut,
    lut_pal: [u8; 16],
    /// 0 = tabela por fazer
    lut_grey: u8,
    /// quantas vezes a tabela foi refeita no quadro `lut_frame`
    lut_builds: u8,
    lut_frame: u32,
    /// índice de cor 0-63 por pixel; em dia no fim do quadro ou depois de [`Ppu::settle`]
    pub fb: [[u8; W]; H],
}

impl<'a> Ppu<'a> {
    /// O mesmo que `*self = Ppu::new(chr_rom)`, escrito campo a campo: a PPU tem 96 KB, e a
    /// atribuição inteira montaria uma cópia na pilha antes (na placa não cabe). O padrão sem
    /// `..` faz o compilador cobrar aqui todo campo novo.
    pub fn restart(&mut self, chr_rom: &'a [u8]) {
        let Ppu {
            ctrl,
            mask,
            status,
            oam_addr,
            v,
            t,
            fine_x,
            w,
            v_next,
            v_wait,
            port_wait,
            port_data,
            quiet_poll,
            read_buf,
            io_db,
            db_stamp,
            chr,
            chr_page,
            spr_page,
            chr_writable,
            nt,
            fill_table,
            latch_hook,
            latch_narrow,
            latch,
            latch_chr,
            line_hook,
            line_ready,
            line_count,
            line_target,
            line_hit,
            irq_need,
            a12_hook,
            a12_rises,
            a12,
            dots,
            a12_low_since,
            next_event_dot,
            event_valid,
            palette,
            scanline,
            dot,
            odd_frame,
            frame,
            nmi_out,
            prevent_vbl,
            rendering,
            scrolling,
            frame_done,
            bg_lo,
            bg_hi,
            at_lo,
            at_hi,
            nt_byte,
            at_byte,
            pat_addr,
            pat_lo,
            pat_hi,
            spr_count,
            spr_x,
            spr_attr,
            spr_lo,
            spr_hi,
            spr_addr,
            spr0_in_line,
            spr_line_ok,
            spr_chunks,
            chr_rom: rom,
            queue,
            vram,
            oam,
            spr_line,
            spr_rows,
            spr_rows_h,
            crowded,
            bg_lut,
            lut_pal,
            lut_grey,
            lut_builds,
            lut_frame,
            fb,
        } = self;
        for r in [
            ctrl, mask, status, oam_addr, fine_x, v_wait, port_wait, read_buf, io_db, nt_byte,
            at_byte, pat_lo, pat_hi, spr_count,
        ] {
            *r = 0;
        }
        *port_data = None;
        for r in [
            v,
            t,
            v_next,
            dot,
            bg_lo,
            bg_hi,
            at_lo,
            at_hi,
            pat_addr,
            line_count,
            line_target,
        ] {
            *r = 0;
        }
        for r in [
            irq_need,
            a12_rises,
            dots,
            a12_low_since,
            next_event_dot,
            frame,
            spr_chunks,
        ] {
            *r = 0;
        }
        for r in [
            w,
            quiet_poll,
            chr_writable,
            fill_table,
            latch_hook,
            latch_narrow,
            line_hook,
            line_ready,
            line_hit,
            a12_hook,
            a12,
            event_valid,
            odd_frame,
            nmi_out,
            prevent_vbl,
            rendering,
            scrolling,
            frame_done,
            spr0_in_line,
            spr_line_ok,
        ] {
            *r = false;
        }
        *scanline = 0;
        db_stamp.fill(0);
        chr.fill(0);
        chr_page.fill(&NO_CHR);
        spr_page.fill(&NO_CHR);
        nt.fill(NAMES);
        latch.fill(0);
        *latch_chr = [[0; 2]; 2];
        *palette = POWER_ON_PALETTE;
        spr_x.fill(0);
        spr_attr.fill(0);
        spr_lo.fill(0);
        spr_hi.fill(0);
        spr_addr.fill(0);
        *rom = chr_rom;
        queue.eject();
        vram.fill(0);
        oam.fill(0);
        spr_line.fill(0);
        spr_rows.fill(0);
        *spr_rows_h = 0;
        *crowded = CROWDED_UNKNOWN;
        bg_lut.as_flattened_mut().fill(0);
        lut_pal.fill(0);
        *lut_grey = 0;
        *lut_builds = 0;
        *lut_frame = 0;
        fb.as_flattened_mut().fill(0);
    }

    /// Solta a CHR-ROM do cartucho (ver `Nes::eject`).
    pub fn eject(&mut self) {
        self.settle();
        self.queue.eject();
        self.chr_rom = &[];
        self.chr_page.fill(&NO_CHR);
        self.spr_page.fill(&NO_CHR);
    }

    /// Deixa `fb` em dia: desenha as linhas que esperam na fila ou, se é o outro núcleo que
    /// desenha, espera ele acabar. É preciso antes de ler a imagem e antes de mudar o que as
    /// linhas da fila ainda vão ler: `vram`, `palette` e `bg_lut`.
    pub fn settle(&mut self) {
        while self.queue.busy() {
            if self.queue.shared {
                core::hint::spin_loop();
                continue;
            }
            if let Some(line) = self.queue.next() {
                let out = &mut self.fb[line.row()];
                line.draw(&self.vram, &self.bg_lut, &self.palette, out);
            }
            self.queue.finish();
        }
    }

    /// PPU zerada (como o `static` do C) e ligada.
    pub const fn new(chr_rom: &'a [u8]) -> Self {
        Ppu {
            ctrl: 0,
            mask: 0,
            status: 0,
            oam_addr: 0,
            v: 0,
            t: 0,
            fine_x: 0,
            w: false,
            v_next: 0,
            v_wait: 0,
            port_wait: 0,
            port_data: None,
            quiet_poll: false,
            read_buf: 0,
            io_db: 0,
            db_stamp: [0; 8],
            chr_rom,
            chr: [0; 8],
            chr_page: [&NO_CHR; 8],
            spr_page: [&NO_CHR; 8],
            chr_writable: false,
            nt: [NAMES; 4],
            fill_table: false,
            latch_hook: false,
            latch_narrow: false,
            latch: [0; 2],
            latch_chr: [[0; 2]; 2],
            line_hook: false,
            line_ready: false,
            line_count: 0,
            line_target: 0,
            line_hit: false,
            irq_need: 0,
            a12_hook: false,
            a12_rises: 0,
            a12: false,
            dots: 0,
            a12_low_since: 0,
            next_event_dot: 0,
            event_valid: false,
            queue: Queue::new(),
            vram: [0; VRAM],
            palette: POWER_ON_PALETTE,
            oam: [0; 256],
            scanline: 0,
            dot: 0,
            odd_frame: false,
            frame: 0,
            nmi_out: false,
            prevent_vbl: false,
            rendering: false,
            scrolling: false,
            frame_done: false,
            bg_lo: 0,
            bg_hi: 0,
            at_lo: 0,
            at_hi: 0,
            nt_byte: 0,
            at_byte: 0,
            pat_addr: 0,
            pat_lo: 0,
            pat_hi: 0,
            spr_count: 0,
            spr_x: [0; 8],
            spr_attr: [0; 8],
            spr_lo: [0; 8],
            spr_hi: [0; 8],
            spr_addr: [0; 8],
            spr0_in_line: false,
            spr_line: [0; 256],
            spr_line_ok: false,
            spr_chunks: 0,
            spr_rows: [0; H],
            spr_rows_h: 0,
            crowded: CROWDED_UNKNOWN,
            bg_lut: [[0; 256]; 4],
            lut_pal: [0; 16],
            lut_grey: 0,
            lut_builds: 0,
            lut_frame: 0,
            fb: [[0; W]; H],
        }
    }

    pub fn power(&mut self) {
        self.ctrl = 0;
        self.mask = 0;
        self.status = 0;
        self.oam_addr = 0;
        self.v = 0;
        self.t = 0;
        self.fine_x = 0;
        self.w = false;
        self.v_wait = 0;
        self.read_buf = 0;
        self.io_db = 0;
        self.scanline = 0;
        self.dot = 0;
        self.odd_frame = false;
        self.frame = 0;
        self.nmi_out = false;
        self.frame_done = false;
        self.spr_line_ok = false;
        self.event_valid = false;
        self.line_ready = false;
        self.line_count = 0;
        self.line_hit = false;
    }

    /// Mapeia a página de 1 KB `slot` ($0000-$1FFF) no deslocamento `off` da CHR-ROM, ou da
    /// CHR-RAM se `chr_writable`.
    pub fn set_chr(&mut self, slot: usize, off: u32) {
        self.chr[slot] = off;
        if !self.chr_writable {
            self.chr_page[slot] = self.rom_page(off);
            self.spr_page[slot] = self.chr_page[slot];
        }
    }

    /// Como [`Ppu::set_chr`], mas só para as buscas de sprites, e só de CHR-ROM (MMC5).
    pub fn set_spr_chr(&mut self, slot: usize, off: u32) {
        self.spr_page[slot] = self.rom_page(off);
    }

    fn rom_page(&self, off: u32) -> &'a [u8; 0x400] {
        let o = off as usize;
        // INFALLIBLE: o mapper só gera deslocamentos de bancos que existem (banco % total)
        self.chr_rom[o..o + 0x400]
            .try_into()
            .expect("banco de CHR fora da ROM")
    }

    /// MMC2 e MMC4: põe à vista o banco que a trava da metade `side` da CHR escolheu.
    pub fn latch_apply(&mut self, side: usize) {
        let base = self.latch_chr[side][usize::from(self.latch[side])];
        for i in 0..4 {
            self.set_chr(side * 4 + i, base + i as u32 * 0x400);
        }
    }

    /// A busca em `a` ($0000-$1FFF) acabou de sair com o banco antigo: se era o plano alto do
    /// tile $FD ou $FE, a trava do MMC2/MMC4 muda para as próximas.
    #[inline(always)]
    fn latch_check(&mut self, a: u16) {
        if self.latch_hook && a & 0x0FC8 == 0x0FC8 {
            self.latch_set(a);
        }
    }
    #[inline(never)]
    fn latch_set(&mut self, a: u16) {
        let side = usize::from(a >> 12) & 1;
        let bank = match a & 0x0030 {
            0x10 => 0,
            0x20 => 1,
            _ => return, // tiles $FC e $FF
        };
        if self.latch_narrow && side == 0 && a & 7 != 0 {
            return;
        }
        self.latch[side] = bank;
        self.latch_apply(side);
    }

    /// `v` foi para o barramento de endereços sem ser uma busca do desenho.
    #[inline(always)]
    fn v_to_bus(&mut self) {
        self.track_a12(self.v);
        if self.v & 0x3FFF < 0x2000 {
            self.latch_check(self.v);
        }
    }

    /// MMC5: passou o ponto 3 de uma linha que a PPU está desenhando. O chip reconhece a linha
    /// nova por três leituras seguidas do mesmo nome, as do fim da linha anterior e a do ponto 1.
    fn line_start(&mut self) {
        if self.line_ready {
            self.line_ready = false;
            // a primeira linha do quadro zera o contador do chip, que só compara a partir da
            // segunda
            self.line_hit |= self.line_count != 0 && self.line_count == self.line_target;
            self.line_count += 1;
        }
    }

    /// MMC5: a PPU parou de buscar (fim do desenho, ou renderização desligada).
    fn line_break(&mut self) {
        self.line_ready = false;
        self.line_count = 0;
    }

    /// Subidas de A12 desde a última chamada (o MMC3 conta uma linha por subida).
    pub fn take_a12_rises(&mut self) -> u32 {
        core::mem::take(&mut self.a12_rises)
    }

    /// No vblank, depois do ponto em que a flag sobe: até a linha de pré-render nada externo
    /// acontece, e o próximo evento é o fim do vblank.
    pub fn in_vblank(&self) -> bool {
        let sl = i32::from(self.scanline);
        (241..PRE_LINE).contains(&sl) && !(sl == 241 && self.dot <= 1)
    }

    #[inline(always)]
    fn render_on(&self) -> bool {
        self.mask & 0x18 != 0
    }
    #[inline(always)]
    fn update_nmi(&mut self) {
        self.nmi_out = self.status & 0x80 != 0 && self.ctrl & 0x80 != 0;
    }

    // ---- memória da PPU ----
    /// Um byte de padrão, pelas páginas do fundo (e de $2007) ou, com `SPRITE`, pelas dos sprites.
    #[inline(always)]
    fn pattern<const SPRITE: bool>(&self, a: u16) -> u8 {
        let page = usize::from(a >> 10) & 7;
        if self.chr_writable {
            // o deslocamento é sempre menor que a CHR-RAM (32 KB): a máscara só tira a checagem
            self.vram[(self.chr[page] as usize + usize::from(a & 0x3FF)) & 0x7FFF]
        } else if SPRITE {
            self.spr_page[page][usize::from(a & 0x3FF)]
        } else {
            self.chr_page[page][usize::from(a & 0x3FF)]
        }
    }
    #[inline(always)]
    fn chr_at(&self, a: u16) -> u8 {
        self.pattern::<false>(a)
    }
    #[inline(always)]
    fn nt_at(&self, a: u16) -> u8 {
        self.vram[usize::from(self.nt[usize::from(a >> 10) & 3]) + usize::from(a & 0x3FF)]
    }

    /// Acompanha A12 em cada acesso. Uma subida conta para o mapper se A12 ficou baixo por um
    /// tempo (o MMC3 real filtra pulsos curtos, como os das buscas de fundo e sprite na mesma
    /// linha).
    #[inline(always)]
    fn track_a12(&mut self, a: u16) {
        let hi = a & 0x1000 != 0;
        if hi && !self.a12 && self.dots.wrapping_sub(self.a12_low_since) > 10 && self.a12_hook {
            self.a12_rises += 1;
        }
        if !hi && self.a12 {
            self.a12_low_since = self.dots;
        }
        self.a12 = hi;
    }

    #[inline(always)]
    fn mem_read(&mut self, a: u16) -> u8 {
        let a = a & 0x3FFF;
        self.track_a12(a);
        if a < 0x2000 {
            let b = self.chr_at(a);
            self.latch_check(a);
            b
        } else if a < 0x3F00 {
            self.nt_at(a)
        } else {
            self.palette[pal_index(a)]
        }
    }

    fn mem_write(&mut self, a: u16, v: u8) {
        self.settle();
        let a = a & 0x3FFF;
        self.track_a12(a);
        if a >= 0x3F00 {
            self.palette[pal_index(a)] = v & 0x3F;
            return;
        }
        self.vram_put(a, v);
        if a < 0x2000 {
            self.latch_check(a);
        }
    }

    /// Põe `v` em `a` ($0000-$3EFF): CHR-RAM ou tabela de nomes.
    #[inline(always)]
    fn vram_put(&mut self, a: u16, v: u8) {
        if a < 0x2000 {
            if self.chr_writable {
                let off = self.chr[usize::from(a >> 10)] as usize + usize::from(a & 0x3FF);
                self.vram[off & 0x7FFF] = v;
            }
        } else {
            let table = self.nt[usize::from(a >> 10) & 3];
            if !(self.fill_table && table == NAMES + 0xC00) {
                self.vram[usize::from(table) + usize::from(a & 0x3FF)] = v;
            }
        }
    }

    // ---- incrementos de rolagem ("loopy") ----
    #[inline(always)]
    fn inc_x(&mut self) {
        if self.v & 0x001F == 31 {
            self.v &= !0x001F;
            self.v ^= 0x0400;
        } else {
            self.v = self.v.wrapping_add(1);
        }
    }
    fn inc_y(&mut self) {
        self.v = inc_y_of(self.v);
    }
    #[inline(always)]
    fn copy_x(&mut self) {
        self.v = (self.v & !0x041F) | (self.t & 0x041F);
    }
    #[inline(always)]
    fn copy_y(&mut self) {
        self.v = (self.v & !0x7BE0) | (self.t & 0x7BE0);
    }

    #[inline(always)]
    fn load_shifters(&mut self) {
        self.bg_lo = (self.bg_lo & 0xFF00) | u16::from(self.pat_lo);
        self.bg_hi = (self.bg_hi & 0xFF00) | u16::from(self.pat_hi);
        self.at_lo = (self.at_lo & 0xFF00) | att_byte(self.at_byte, 1);
        self.at_hi = (self.at_hi & 0xFF00) | att_byte(self.at_byte, 2);
    }
    #[inline(always)]
    fn shift_bg(&mut self) {
        self.bg_lo <<= 1;
        self.bg_hi <<= 1;
        self.at_lo <<= 1;
        self.at_hi <<= 1;
    }
    #[inline(always)]
    fn shift_bg7(&mut self) {
        self.bg_lo <<= 7;
        self.bg_hi <<= 7;
        self.at_lo <<= 7;
        self.at_hi <<= 7;
    }

    #[inline(always)]
    fn at_addr(&self) -> u16 {
        0x23C0 | (self.v & 0x0C00) | ((self.v >> 4) & 0x38) | ((self.v >> 2) & 0x07)
    }
    #[inline(always)]
    fn at_bits(&self, raw: u8) -> u8 {
        let mut a = raw;
        if self.v & 0x40 != 0 {
            a >>= 4; // bit 1 do coarse Y
        }
        if self.v & 0x02 != 0 {
            a >>= 2; // bit 1 do coarse X
        }
        a & 3
    }
    #[inline(always)]
    fn bg_pat_addr(&self) -> u16 {
        (u16::from(self.ctrl & 0x10) << 8) | (u16::from(self.nt_byte) << 4) | (self.v >> 12)
    }

    /// Um byte do DMA de sprites durante o vblank: só o que a escrita em $2004 faz na OAM. O
    /// resto do que ela faz não depende de quantas vieram antes: o índice de sprites e a
    /// previsão de eventos ficam para o fim do lote (quem chama), e o barramento interno para a
    /// última escrita do DMA, que vai pelo caminho completo.
    pub fn oam_dma_byte(&mut self, v: u8) {
        self.oam[usize::from(self.oam_addr)] = v;
        self.oam_addr = self.oam_addr.wrapping_add(1);
    }

    /// A OAM foi escrita: o índice de sprites por linha tem que ser refeito.
    pub fn oam_changed(&mut self) {
        self.spr_rows_h = 0;
    }

    /// Escreve um byte da OAM e põe no índice só o que ele muda: há jogo que escreve sprite por
    /// sprite com a tela ligada, e refazer tudo a cada byte custaria meio quadro.
    fn oam_put(&mut self, v: u8) {
        let at = usize::from(self.oam_addr);
        let old = core::mem::replace(&mut self.oam[at], v);
        if at & 3 == 0 {
            // tira das linhas do Y antigo e põe nas do novo; nas que são dos dois, troca duas vezes
            for y in [old, v] {
                let y = usize::from(y).min(H);
                let end = (y + usize::from(self.spr_rows_h)).min(H);
                for row in &mut self.spr_rows[y..end] {
                    *row ^= 1 << (at >> 2);
                }
            }
        }
        self.crowded = CROWDED_UNKNOWN;
    }

    /// Deixa `spr_rows` valendo para a OAM de agora e sprites de `h` linhas.
    fn spr_rows_ready(&mut self, h: u8) {
        if self.spr_rows_h == h {
            return;
        }
        self.spr_rows_h = h;
        self.crowded = CROWDED_UNKNOWN;
        self.spr_rows.fill(0);
        for (i, e) in self.oam.as_chunks::<4>().0.iter().enumerate() {
            // o sprite cobre as linhas y a y+h-1 (as que existem na tela)
            let y = usize::from(e[0]);
            let end = (y + usize::from(h)).min(H);
            if y < end {
                for row in &mut self.spr_rows[y..end] {
                    *row |= 1 << i;
                }
            }
        }
    }

    /// A altura dos sprites, em linhas.
    #[inline(always)]
    fn spr_height(&self) -> u8 {
        if self.ctrl & 0x20 != 0 { 16 } else { 8 }
    }

    /// O ponto da linha em que a flag de sprites demais liga, se liga; `eighth` é o 8º sprite dela.
    /// O chip avalia os sprites a partir do ponto 65: 2 pontos para cada um fora da linha, 8 para
    /// cada um dentro. Achados 8, ele deveria só procurar o 9º, mas tem um defeito: a cada sprite
    /// fora da linha avança também o byte que compara, e passa a tomar o tile, o atributo ou o X
    /// pelo Y. A flag pode faltar com 9 sprites e sobrar com 8, e há jogo que decide por ela (o
    /// Flintstones reveza os sprites).
    fn overflow_dot(&self, line: u8, eighth: usize) -> Option<u8> {
        let sprites = self.oam.as_chunks::<4>().0;
        let late = sprites[eighth + 1..]
            .iter()
            .enumerate()
            .position(|(k, s)| {
                let byte = if k & 3 == 2 { s[2] & 0xE3 } else { s[k & 3] };
                byte <= line && line - byte < self.spr_rows_h
            })?;
        Some((66 + 8 * 8 + 2 * (eighth - 7 + late)) as u8)
    }

    /// A primeira linha, de `from` em diante, em que a flag de sprites demais liga, e o ponto dela
    /// (`spr_rows` tem que estar em dia).
    fn find_crowded(&self, from: u8) -> Option<(u8, u8)> {
        let mut few = 0; // uma combinação com menos de 8 sprites: em geral a linha de baixo a repete
        for line in from..H as u8 {
            let mut row = self.spr_rows[usize::from(line)];
            if row == few {
                continue;
            }
            let same = row;
            for _ in 0..7 {
                row &= row.wrapping_sub(1);
            }
            if row == 0 {
                few = same;
            } else if let Some(dot) = self.overflow_dot(line, row.trailing_zeros() as usize) {
                return Some((line, dot));
            }
        }
        None
    }

    /// Onde a flag de sprites demais liga da linha `from` em diante: a linha (240 = não liga mais)
    /// e o ponto.
    fn crowded_from(&mut self, from: i32) -> (i32, i32) {
        self.spr_rows_ready(self.spr_height());
        let from = from as u8;
        if !(self.crowded.from..=self.crowded.line).contains(&from) {
            let (line, dot) = self.find_crowded(from).unwrap_or((H as u8, 0));
            self.crowded = Crowded { from, line, dot };
        }
        (self.crowded.line.into(), self.crowded.dot.into())
    }

    /// A flag de sprites demais, ainda apagada, liga num destes pontos da linha visível `line`?
    #[inline(always)]
    fn overflow_in(&mut self, line: i32, dots: core::ops::Range<i32>) -> bool {
        self.status & 0x20 == 0 && {
            let (l, d) = self.crowded_from(line);
            l == line && dots.contains(&d)
        }
    }

    /// O desenho passou por estes pontos da linha visível `line`.
    #[inline(always)]
    fn overflow_pass(&mut self, line: i32, dots: core::ops::Range<i32>) {
        if self.overflow_in(line, dots) {
            self.status |= 0x20;
        }
    }

    /// Os sprites que cobrem a linha `line`, um bit por sprite (`spr_rows` tem que estar em dia).
    #[inline(always)]
    fn sprites_on(&self, line: i32) -> u64 {
        if (0..H as i32).contains(&line) {
            self.spr_rows[line as usize]
        } else {
            0
        }
    }

    /// Avaliação de sprites no ponto 257 da linha `line`: escolhe os da linha seguinte e busca
    /// os padrões.
    fn eval_sprites(&mut self, line: i32) {
        let h = u32::from(self.spr_height());
        self.spr_count = 0;
        self.spr0_in_line = false;
        self.spr_line_ok = false;
        // os até 8 primeiros sprites que cobrem a linha, na ordem da OAM
        self.spr_rows_ready(h as u8);
        let mut on_line = self.sprites_on(line);
        while on_line != 0 && self.spr_count < 8 {
            let i = on_line.trailing_zeros();
            on_line &= on_line - 1;
            let o = i as usize * 4;
            let mut row = line.wrapping_sub(i32::from(self.oam[o])) as u32;
            let tile = u16::from(self.oam[o + 1]);
            let attr = self.oam[o + 2];
            if attr & 0x80 != 0 {
                row = h - 1 - row; // espelho vertical
            }
            let n = usize::from(self.spr_count);
            self.spr_count += 1;
            let row = row as u16;
            self.spr_addr[n] = if h == 16 {
                ((tile & 1) << 12) | ((tile & 0xFE) << 4) | ((row & 8) << 1) | (row & 7)
            } else {
                (u16::from(self.ctrl & 0x08) << 9) | (tile << 4) | row
            };
            self.spr_x[n] = self.oam[o + 3];
            self.spr_attr[n] = attr;
            if i == 0 {
                self.spr0_in_line = true;
            }
        }
        // o chip sempre faz 8 buscas: as vagas leem o tile $FF (é o que move A12 para o MMC3)
        let empty = if h == 16 {
            0x1000 | (0xFE << 4)
        } else {
            (u16::from(self.ctrl & 0x08) << 9) | (0xFF << 4)
        };
        for n in usize::from(self.spr_count)..8 {
            self.spr_addr[n] = empty;
        }
    }

    /// Busca de sprite nos pontos 257-320: 8 pontos por sprite, padrão baixo no 5º e alto no
    /// 7º. Os pontos 1º e 3º leem a tabela de nomes (lixo), o que mantém A12 baixo entre as
    /// buscas.
    #[inline(always)]
    fn fetch_sprite(&mut self, d: i32) {
        let n = ((d - 257) >> 3) as usize;
        let ph = (d - 257) & 7;
        if ph == 0 || ph == 2 {
            self.mem_read(0x2000 | (self.v & 0x0FFF));
            return;
        }
        if ph != 4 && ph != 6 {
            return;
        }
        let a = self.spr_addr[n] + if ph == 6 { 8 } else { 0 };
        self.track_a12(a);
        let b = self.spr_pattern(n, a);
        self.latch_check(a);
        if ph == 4 {
            self.spr_lo[n] = b;
        } else {
            self.spr_hi[n] = b;
        }
        self.spr_line_ok = false;
    }

    /// Monta os sprites da linha pixel a pixel: o de menor índice com cor não transparente
    /// ganha.
    fn build_spr_line(&mut self) {
        // fora dos blocos marcados em spr_chunks a linha já é zero: só esses precisam ser limpos
        let mut old = self.spr_chunks;
        while old != 0 {
            let c = old.trailing_zeros() as usize * 8;
            self.spr_line[c..c + 8].fill(0);
            old &= old - 1;
        }
        self.spr_chunks = 0;
        for i in (0..usize::from(self.spr_count)).rev() {
            let (lo, hi) = (self.spr_lo[i], self.spr_hi[i]);
            if lo == 0 && hi == 0 {
                continue;
            }
            let attr = self.spr_attr[i];
            let meta = ((attr & 3) << 2)
                | (attr & 0x20)
                | if i == 0 && self.spr0_in_line { 0x40 } else { 0 };
            for b in 0..8 {
                let x = usize::from(self.spr_x[i]) + b;
                if x > 255 {
                    break;
                }
                let c = (((hi >> (7 - b)) & 1) << 1) | ((lo >> (7 - b)) & 1);
                if c != 0 {
                    self.spr_line[x] = meta | c;
                    self.spr_chunks |= 1 << (x >> 3);
                }
            }
        }
        self.spr_line_ok = true;
    }

    fn render_pixel(&mut self) {
        let x = usize::from(self.dot) - 1;
        let (mut bg, mut bg_pal, mut spr, mut spr_pal) = (0u8, 0u8, 0u8, 0u8);
        let (mut spr_behind, mut spr_zero) = (false, false);

        if self.mask & 0x08 != 0 && (x >= 8 || self.mask & 0x02 != 0) {
            let bit = 0x8000u16 >> self.fine_x;
            bg = (if self.bg_hi & bit != 0 { 2 } else { 0 }) | u8::from(self.bg_lo & bit != 0);
            bg_pal = (if self.at_hi & bit != 0 { 2 } else { 0 }) | u8::from(self.at_lo & bit != 0);
        }
        if self.mask & 0x10 != 0 && (x >= 8 || self.mask & 0x04 != 0) {
            if !self.spr_line_ok {
                self.build_spr_line();
            }
            let s = self.spr_line[x];
            spr = s & 3;
            spr_pal = ((s >> 2) & 3) + 4;
            spr_behind = s & 0x20 != 0;
            spr_zero = s & 0x40 != 0;
        }
        if spr_zero && bg != 0 && spr != 0 && x != 255 {
            self.status |= 0x40;
        }

        let idx = if bg == 0 && spr == 0 {
            0
        } else if bg == 0 || (spr != 0 && !spr_behind) {
            (spr_pal << 2) | spr
        } else {
            (bg_pal << 2) | bg
        };
        let mut color = self.palette[pal_index(u16::from(idx))];
        if self.mask & 0x01 != 0 {
            color &= 0x30; // tons de cinza
        }
        self.fb[self.scanline as usize][x] = color;
    }

    /// Cor de fundo com a renderização desligada: a paleta apontada por v, se v estiver nela.
    #[inline(always)]
    fn blank_color(&self) -> u8 {
        let c = if self.v & 0x3F00 == 0x3F00 {
            self.palette[pal_index(self.v)]
        } else {
            self.palette[0]
        };
        if self.mask & 0x01 != 0 { c & 0x30 } else { c }
    }

    /// Avança um ponto (referência).
    pub fn step(&mut self) {
        let mut sl = i32::from(self.scanline);
        let mut d = i32::from(self.dot);
        let rend = self.rendering;
        let scroll = self.scrolling;
        self.dots = self.dots.wrapping_add(1);

        if sl < 240 || sl == PRE_LINE {
            if sl == PRE_LINE && d == 0 {
                // A wiki do NESdev apaga as três flags no ponto 1; o Mesen2 apaga estas duas aqui, e
                // no Rollergames e no Saint Seiya a leitura de $2002 cai bem entre os dois pontos.
                self.status &= !0x60;
            }
            if sl == PRE_LINE && d == 1 {
                self.status &= !0x80;
                self.prevent_vbl = false;
                // Desenho começando com $2003 em 8 ou mais: o 2C02 copia os 8 bytes daquele trecho
                // por cima dos dois primeiros sprites. O Toki roda a lista por $2003, e só com
                // isto pisca como no console. (No chip sai um byte por ponto, nos pontos 1 a 8.)
                if rend && self.oam_addr >= 8 {
                    let from = usize::from(self.oam_addr & 0xF8);
                    self.oam.copy_within(from..from + 8, 0);
                    self.oam_changed();
                }
            }
            if self.line_hook {
                match d {
                    _ if !rend => self.line_break(),
                    3 => self.line_start(),
                    339 => self.line_ready = true,
                    _ => {}
                }
            }

            if rend {
                // desloca antes de desenhar: o pixel x usa o registrador já deslocado x vezes
                if (2..=257).contains(&d) || (322..=337).contains(&d) {
                    self.shift_bg();
                }
                if sl < 240 && (1..=256).contains(&d) {
                    self.render_pixel();
                    self.overflow_pass(sl, d..d + 1);
                }

                if (1..=256).contains(&d) || (321..=336).contains(&d) {
                    match (d - 1) & 7 {
                        0 => {
                            if d != 1 && d != 321 {
                                self.load_shifters();
                            }
                            self.nt_byte = self.mem_read(0x2000 | (self.v & 0x0FFF));
                            self.pat_addr = self.bg_pat_addr();
                        }
                        2 => {
                            let a = self.mem_read(self.at_addr());
                            self.at_byte = self.at_bits(a);
                        }
                        4 => self.pat_lo = self.mem_read(self.pat_addr),
                        6 => self.pat_hi = self.mem_read(self.pat_addr | 8),
                        _ => {}
                    }
                }
                if d == 257 {
                    self.load_shifters();
                    self.eval_sprites(if sl < 240 { sl } else { -1000 }); // pré-render: só as buscas vazias
                }
                if d == 337 {
                    self.load_shifters(); // 2º tile da próxima linha (o 1º carrega no 329, pelo case 0)
                }
                if (257..=320).contains(&d) {
                    self.oam_addr = 0;
                    self.fetch_sprite(d);
                }
                if sl == PRE_LINE && (280..=304).contains(&d) {
                    self.copy_y();
                }
            } else if sl < 240 && (1..=256).contains(&d) {
                self.fb[sl as usize][(d - 1) as usize] = self.blank_color();
            }
            if scroll {
                if d & 7 == 0 && ((8..=256).contains(&d) || (328..=336).contains(&d)) {
                    self.inc_x();
                }
                if d == 256 {
                    self.inc_y();
                }
                if d == 257 {
                    self.copy_x();
                }
            }
        } else if sl == 240 && d == 0 {
            self.draw_end();
        } else if sl == 241 && d == 1 {
            if !self.prevent_vbl {
                self.status |= 0x80;
            }
            self.frame_done = true;
        }
        self.update_nmi();
        self.scrolling = rend;
        self.rendering = self.render_on(); // uma escrita em $2001 só vale a partir do próximo ponto
        if self.v_wait != 0 {
            self.v_wait -= 1;
            if self.v_wait == 0 {
                self.v = self.v_next;
                if !self.drawing() {
                    self.v_to_bus();
                }
            }
        }

        // avança; em quadro ímpar com renderização, a linha pré-render perde o último ponto
        if sl == PRE_LINE && d == 339 && rend && self.odd_frame {
            d = 340;
        }
        d += 1;
        if d > 340 {
            d = 0;
            sl += 1;
            if sl > PRE_LINE {
                sl = 0;
                self.odd_frame = !self.odd_frame;
                self.frame = self.frame.wrapping_add(1);
            }
        }
        self.dot = d as u16;
        self.scanline = sl as i16;
        if self.port_wait != 0 {
            self.port_tick();
        }
    }

    /// $2000-$2007
    pub fn read_reg(&mut self, addr: u16) -> u8 {
        match addr & 7 {
            2 => {
                self.quiet_poll = self.status & 0x80 == 0 && !self.w;
                self.db_apply(0x1F, self.status & 0xE0);
                self.status &= 0x7F;
                self.w = false;
                self.nmi_out = false;
                if self.scanline == 241 && self.dot == 1 {
                    self.prevent_vbl = true; // o próximo ponto é o do vblank
                }
            }
            4 => {
                let mut v = self.oam[usize::from(self.oam_addr)];
                if self.oam_addr & 3 == 2 {
                    v &= 0xE3; // bits não implementados do atributo
                }
                self.db_apply(0x00, v);
            }
            7 => {
                self.port_finish();
                let a = self.v & 0x3FFF;
                if a >= 0x3F00 && !self.drawing() {
                    // paleta: só 6 bits; os 2 de cima são o barramento interno
                    let pal = self.mem_read(a);
                    self.db_apply(0xC0, pal);
                    self.read_buf = self.mem_read(a - 0x1000); // buffer recebe a tabela de nomes por baixo
                } else {
                    self.db_apply(0x00, self.read_buf);
                    if self.port_seen() {
                        self.port_start(None);
                        return self.io_db;
                    }
                    self.read_buf = self.mem_read(a);
                }
                self.step_v();
            }
            _ => {
                // registradores só de escrita: devolve o barramento interno (que decai)
                self.db_apply(0xFF, 0);
            }
        }
        self.io_db
    }

    /// Barramento interno da PPU (como o Mesen): os bits fora de `keep` recebem `value` e são
    /// renovados; os de `keep` continuam, mas voltam a 0 se ficaram mais de 30 quadros sem
    /// renovação.
    fn db_apply(&mut self, keep: u8, value: u8) {
        let mut db = self.io_db;
        for (i, stamp) in self.db_stamp.iter_mut().enumerate() {
            let bit = 1u8 << i;
            if keep & bit == 0 {
                db = (db & !bit) | (value & bit);
                *stamp = self.frame;
            } else if self.frame.wrapping_sub(*stamp) > 30 {
                db &= !bit;
            }
        }
        self.io_db = db;
    }

    /// A PPU está usando o barramento para desenhar: renderização ligada, na tela ou na linha de
    /// pré-render.
    #[inline(always)]
    fn drawing(&self) -> bool {
        let sl = i32::from(self.scanline);
        self.rendering && (sl < 240 || sl == PRE_LINE)
    }

    /// Um acesso a $2007 leva 6 pontos: o dado chega à memória no 5º e `v` anda no 6º. Só se
    /// espera por ele quando dá para ver a diferença: no meio do desenho, ou com a tela desligada
    /// mostrando a cor da paleta para onde `v` aponta.
    fn port_seen(&self) -> bool {
        self.drawing() || self.scanline < 240 && self.v & 0x3F00 == 0x3F00
    }

    fn port_start(&mut self, write: Option<u8>) {
        self.port_wait = 6;
        self.port_data = write;
        self.event_valid = false;
    }

    /// Mais um ponto do acesso a $2007 que está em andamento.
    fn port_tick(&mut self) {
        self.port_wait -= 1;
        match self.port_wait {
            0 => self.step_v(),
            1 => self.port_access(),
            _ => {}
        }
    }

    /// Outro acesso a $2007 antes do fim deste: acaba já.
    fn port_finish(&mut self) {
        while self.port_wait != 0 {
            self.port_tick();
        }
    }

    /// O acesso à memória. No meio do desenho o endereço é o do barramento, e o valor escrito se
    /// perde: fica a parte baixa do endereço. Jogos que montam a tela sem esperar o vblank passam
    /// por aqui (o Commando ao ligar).
    fn port_access(&mut self) {
        let drawing = self.drawing();
        let a = if drawing { self.fetch_addr() } else { self.v };
        match self.port_data {
            Some(v) => self.mem_write(a, if drawing { a as u8 } else { v }),
            None => self.read_buf = self.mem_read(a),
        }
    }

    /// O endereço da busca que a PPU está fazendo, com a tela sendo desenhada.
    fn fetch_addr(&self) -> u16 {
        let last = (self.dot + 340) % 341; // o último ponto executado
        let step = last.wrapping_sub(1) & 7;
        let high = if step >= 6 { 8 } else { 0 };
        match (last, step) {
            (257..=320, 4..) => self.spr_addr[usize::from((last - 257) >> 3)] + high,
            (1..=256 | 321..=336, 4..) => self.pat_addr | high,
            (1..=256 | 321..=336, 2..) => self.at_addr(),
            _ => 0x2000 | (self.v & 0x0FFF),
        }
    }

    /// $2007 avança v; o endereço incrementado fica no barramento. No meio do desenho o chip
    /// anda com o X e o Y ao mesmo tempo, em vez de somar.
    fn step_v(&mut self) {
        if self.drawing() {
            self.inc_x();
            self.inc_y();
        } else {
            self.v = self
                .v
                .wrapping_add(if self.ctrl & 0x04 != 0 { 32 } else { 1 })
                & 0x7FFF;
            self.v_to_bus();
        }
        self.event_valid = false;
    }

    /// Por quantos pontos, a partir de agora, os acessos aos registradores podem ser feitos com a
    /// PPU atrasada ([`Ppu::late_write`], [`Ppu::late_read`]): só fora do desenho, com a
    /// renderização ligada até a linha de pré-render, e desligada até o quadro virar. 0 = nenhum.
    pub fn late_room(&self) -> u32 {
        // a idade do barramento interno é contada em quadros: se ele inteiro já foi renovado neste,
        // os acessos atrasados não precisam cuidar dela
        let fresh = self.db_stamp[0] == self.frame && self.db_stamp[7] == self.frame;
        if !fresh || !self.steady() || self.drawing() || self.queue.busy() {
            return 0;
        }
        if self.scanline == 240 && self.dot == 0 {
            return 0; // `draw_end` ainda vai pôr `v` no barramento
        }
        let last = PRE_LINE - i32::from(self.render_on());
        self.dots_until(last, 340) - 1
    }

    /// `v` pode passar por `a` com a PPU atrasada: a cor que a tela desligada mostra não depende
    /// dele (só a paleta muda isso, e no vblank nem ela).
    #[inline(always)]
    fn unseen(&self, a: u16) -> bool {
        a & 0x3F00 != 0x3F00 || self.in_vblank()
    }

    /// `a` pode ir para o barramento com a PPU atrasada: além de não aparecer, não mexe em A12 (se
    /// o cartucho olha para ele) nem nas travas do MMC2.
    #[inline(always)]
    fn vram_plain(&self, a: u16) -> bool {
        self.unseen(a)
            && (!self.a12_hook || (a & 0x1000 != 0) == self.a12)
            && !(self.latch_hook && a < 0x2000)
    }

    /// Uma escrita em $2000-$2007 com a PPU atrasada, dentro do prazo de [`Ppu::late_room`] e sem
    /// nenhum evento antes dela. Devolve `false`, sem fazer nada, se ela muda algo do que a PPU
    /// ainda tem por fazer.
    #[inline(always)]
    pub fn late_write(&mut self, addr: u16, v: u8) -> bool {
        if addr & 7 == 7 {
            self.vram_write(v)
        } else {
            self.late_write_reg(addr, v)
        }
    }

    fn late_write_reg(&mut self, addr: u16, v: u8) -> bool {
        let plain = match addr & 7 {
            // a linha NMI não muda; no MMC5 o tamanho dos sprites troca os bancos
            0 => !self.line_hook && (self.status & 0x80 == 0 || (self.ctrl ^ v) & 0x80 == 0),
            1 => (self.mask ^ v) & 0x19 == 0, // nem a renderização, nem os tons de cinza
            3..=5 => true,
            6 if self.w => {
                let next = (self.t & 0x3F00) | u16::from(v);
                self.unseen(self.v) && self.vram_plain(next)
            }
            6 => true,
            _ => false,
        };
        if plain {
            self.write_reg(addr, v);
            if self.v_wait != 0 {
                // $2006 leva 3 pontos para chegar a `v`, e ninguém o lê antes disso
                self.v_wait = 0;
                self.v = self.v_next;
            }
        }
        plain
    }

    /// Como [`Ppu::late_write`], para a leitura.
    #[inline(always)]
    pub fn late_read(&mut self, addr: u16) -> Option<u8> {
        match addr & 7 {
            2 if self.status & 0x80 == 0 => {
                self.quiet_poll = !self.w;
                self.w = false;
                self.io_db = (self.io_db & 0x1F) | (self.status & 0xE0);
                Some(self.io_db)
            }
            7 => self.vram_read(),
            _ => None,
        }
    }

    /// Os dois endereços de um acesso a $2007 fora do desenho, o dele e o seguinte, se os dois
    /// são simples ([`Ppu::vram_plain`]).
    #[inline(always)]
    fn vram_step(&self) -> Option<(u16, u16)> {
        let add = if self.ctrl & 0x04 != 0 { 32 } else { 1 };
        let next = self.v.wrapping_add(add) & 0x7FFF;
        let a = self.v & 0x3FFF;
        (self.vram_plain(a) && self.vram_plain(next & 0x3FFF)).then_some((a, next))
    }

    /// A escrita em $2007 de [`Ppu::late_write`].
    #[inline(always)]
    fn vram_write(&mut self, v: u8) -> bool {
        let Some((a, next)) = self.vram_step() else {
            return false;
        };
        self.io_db = v;
        if a < 0x3F00 {
            self.vram_put(a, v);
        } else {
            self.palette[pal_index(a)] = v & 0x3F;
        }
        self.v = next;
        true
    }

    /// A leitura de $2007 de [`Ppu::late_read`].
    #[inline(always)]
    fn vram_read(&mut self) -> Option<u8> {
        let (a, next) = self.vram_step()?;
        if a >= 0x3F00 {
            return None; // a da paleta também busca a tabela de nomes por baixo, e A12 desce
        }
        self.io_db = self.read_buf;
        self.read_buf = if a < 0x2000 {
            self.chr_at(a)
        } else {
            self.nt_at(a)
        };
        self.v = next;
        Some(self.io_db)
    }

    /// Ponto 0 da linha 240: acabou o desenho, e `v` volta para o barramento.
    fn draw_end(&mut self) {
        self.v_to_bus();
        self.line_break();
        self.settle(); // nenhuma linha fica para o quadro seguinte
    }

    pub fn write_reg(&mut self, addr: u16, v: u8) {
        self.io_db = v;
        self.db_stamp = [self.frame; 8];
        match addr & 7 {
            0 => {
                self.ctrl = v;
                self.t = (self.t & !0x0C00) | (u16::from(v & 3) << 10);
                self.update_nmi();
                self.event_valid = false;
            }
            1 => {
                self.mask = v;
                self.event_valid = false;
            }
            3 => self.oam_addr = v,
            4 => {
                self.oam_put(v);
                self.oam_addr = self.oam_addr.wrapping_add(1);
                self.event_valid = false;
            }
            5 => {
                if !self.w {
                    self.t = (self.t & !0x001F) | u16::from(v >> 3);
                    self.fine_x = v & 7;
                } else {
                    self.t =
                        (self.t & !0x73E0) | (u16::from(v & 7) << 12) | (u16::from(v & 0xF8) << 2);
                }
                self.w = !self.w;
            }
            6 => {
                if !self.w {
                    self.t = (self.t & 0x00FF) | (u16::from(v & 0x3F) << 8);
                } else {
                    self.t = (self.t & 0xFF00) | u16::from(v);
                    self.v_next = self.t;
                    self.v_wait = V_DELAY;
                }
                self.w = !self.w;
                self.event_valid = false;
            }
            7 => {
                self.port_finish();
                if self.port_seen() {
                    self.port_start(Some(v));
                } else {
                    self.mem_write(self.v, v);
                    self.step_v();
                }
            }
            _ => {}
        }
    }

    // =====================================================================================
    // Execução rápida. O resultado tem que ser idêntico ao de `step` ponto a ponto.
    // =====================================================================================

    /// Nenhuma escrita em $2001 ou $2006 ainda a caminho: os atalhos valem.
    #[inline(always)]
    fn steady(&self) -> bool {
        let rend = self.render_on();
        let waiting = self.v_wait | self.port_wait;
        self.rendering == rend && self.scrolling == rend && waiting == 0
    }

    /// Quantos pontos executar para que o ponto (sl, d) seja o último (1 = o próximo).
    fn dots_until(&self, sl: i32, d: i32) -> u32 {
        let cur = i32::from(self.scanline) * LINE_DOTS + i32::from(self.dot);
        let mut t = sl * LINE_DOTS + d;
        if t < cur {
            t += FRAME_DOTS;
        }
        let mut k = (t - cur + 1) as u32;
        let skip = PRE_LINE * LINE_DOTS + 340; // ponto pulado em quadro ímpar com renderização
        if cur <= skip && skip < t && self.render_on() && self.odd_frame {
            k -= 1;
        }
        k
    }

    /// Bit A12 dos endereços de padrão dos 8 sprites que a avaliação do ponto 257 vai escolher.
    fn predict_spr_a12(&self, line: i32) -> u8 {
        if self.ctrl & 0x20 == 0 {
            return if self.ctrl & 0x08 != 0 { 0xFF } else { 0x00 };
        }
        // os 8 primeiros sprites da linha, na ordem da OAM (`dots_to_event` deixou o índice em
        // dia para sprites de 16 linhas)
        let mut bits = 0u8;
        let mut n = 0;
        let mut on_line = self.sprites_on(line);
        while on_line != 0 && n < 8 {
            let i = on_line.trailing_zeros() as usize;
            if self.oam[i * 4 + 1] & 1 != 0 {
                bits |= 1 << n;
            }
            n += 1;
            on_line &= on_line - 1;
        }
        while n < 8 {
            bits |= 1 << n; // buscas vazias: tile $FF
            n += 1;
        }
        bits
    }

    fn cur_spr_a12(&self) -> u8 {
        let mut bits = 0u8;
        for (n, a) in self.spr_addr.iter().enumerate() {
            if a & 0x1000 != 0 {
                bits |= 1 << n;
            }
        }
        bits
    }

    /// Em quantos pontos sai a `irq_need`-ésima subida de A12 que o mapper vai contar (1 = o
    /// próximo), ou um ponto antes dela em que é preciso prever de novo. `None` = nenhuma até o
    /// fim do desenho.
    ///
    /// Uma subida conta quando A12 ficou baixo por mais de 10 pontos ([`Ppu::track_a12`]). Com a
    /// renderização estável isso quer dizer uma busca de padrão em $1000 logo depois de outra em
    /// $0000: entre duas em $1000 ele só desce por 4 pontos, e na virada da linha por menos de 10.
    /// Então o resto desta linha e o começo da próxima são seguidos busca a busca, a partir do
    /// estado de agora; daí em diante basta saber a tabela do fundo e a de cada sprite da linha.
    fn a12_event(&self) -> Option<u32> {
        let sl = i32::from(self.scanline);
        if self.irq_need == 0 || !self.render_on() || (240..PRE_LINE).contains(&sl) {
            return None;
        }
        if !self.steady() {
            return Some(1);
        }
        let bg = self.ctrl & 0x10 != 0;
        let dot = i32::from(self.dot);
        // Um tile pela metade ainda usa a tabela de quando começou. Se $2000 a trocou no meio
        // dele, prevê só até a busca do padrão, ou até o fim do tile se ela já passou.
        let ph = (dot - 1) & 7;
        if ph != 0
            && ((1..=256).contains(&dot) || (321..=336).contains(&dot))
            && (self.pat_addr & 0x1000 != 0) != bg
        {
            return Some(if ph <= 4 { 5 - ph } else { 8 - ph } as u32);
        }

        let mut w = A12Walk {
            a12: self.a12,
            low_since: self.a12_low_since,
            dots: self.dots,
            need: self.irq_need,
        };
        if dot <= 256 {
            // o bloco de agora e o seguinte: dali até o fim do fundo nada mais conta
            let d0 = ((dot.max(1) - 1) & !7) + 1;
            for d0 in [d0, d0 + 8] {
                if d0 <= 249
                    && let Some(k) = w.tile(d0 - dot + 1, bg)
                {
                    return Some(k);
                }
            }
        }
        if dot <= 320 {
            let line = if sl < 240 { sl } else { -1000 }; // na linha de pré-render não há sprites
            let high = if dot > 257 {
                self.cur_spr_a12()
            } else {
                self.predict_spr_a12(line)
            };
            for n in 0..8 {
                if let Some(k) = w.tile(257 + 8 * n - dot + 1, high >> n & 1 != 0) {
                    return Some(k);
                }
            }
        }
        for d0 in [321, 329] {
            if let Some(k) = w.tile(d0 - dot + 1, bg) {
                return Some(k);
            }
        }

        let mut line = if sl == PRE_LINE { 0 } else { sl + 1 };
        if line == 240 {
            return None;
        }
        let mut k = self.dots_until(line, 1);
        if let Some(k) = w.tile(k as i32, bg) {
            return Some(k);
        }
        let mut need = w.need;
        if self.ctrl & 0x20 == 0 {
            // sprites 8x8, todos da mesma tabela: uma subida por linha se o fundo usa a outra
            let spr = self.ctrl & 0x08 != 0;
            line += need as i32 - 1;
            return (spr != bg && line < 240)
                .then(|| self.dots_until(line, if bg { 325 } else { 261 }));
        }
        // sprites 8x16: cada um diz a sua tabela
        for _ in 0..A12_LINES {
            // as 8 buscas de sprite e a do fundo no ponto 321, cada uma com a de antes
            let high = u32::from(self.predict_spr_a12(line)) | u32::from(bg) << 8;
            let mut rises = high & !(high << 1 | u32::from(bg));
            while rises != 0 {
                need -= 1;
                if need == 0 {
                    return Some(k + 260 + 8 * rises.trailing_zeros());
                }
                rises &= rises - 1;
            }
            line += 1;
            if line == 240 {
                return None;
            }
            k += LINE_DOTS as u32;
        }
        Some(k)
    }

    /// MMC5: em quantos pontos a contagem de linhas passa por `line_target`.
    fn line_event(&self) -> Option<u32> {
        let sl = i32::from(self.scanline);
        if self.irq_need == 0 || !self.render_on() || (240..PRE_LINE).contains(&sl) {
            return None;
        }
        if !self.steady() {
            return Some(1);
        }
        let next = if sl < 240 && self.dot <= 3 && self.line_ready {
            sl
        } else if sl == PRE_LINE {
            0
        } else {
            sl + 1
        };
        // a linha `next` é a de número `line_count`, a partir de 0
        let ahead = i32::from(self.line_target) - i32::from(self.line_count);
        let line = next + ahead;
        (self.line_target != 0 && ahead >= 0 && line < 240).then(|| self.dots_until(line, 3))
    }

    /// Pontos até o próximo sinal externo mudar (vblank, IRQ do cartucho), no máximo `limit`.
    pub fn dots_to_event(&mut self, limit: u32) -> u32 {
        if self.event_valid {
            let rem = self.next_event_dot.wrapping_sub(self.dots) as i32;
            if rem > 0 {
                return (rem as u32).min(limit);
            }
        }
        let mut k = self
            .dots_until(241, 1)
            .min(self.dots_until(PRE_LINE, 1))
            .min(limit); // vblank, fim do vblank
        let mut irq = None;
        if self.a12_hook {
            // v no barramento também pode subir A12: no fim do desenho e depois de $2006
            k = k.min(self.dots_until(240, 0));
            if self.v_wait != 0 {
                k = k.min(u32::from(self.v_wait));
            }
            match u32::from(self.port_wait) {
                0 => {}
                1 => k = 1,            // `v` anda no próximo ponto
                n => k = k.min(n - 1), // e o acesso é um ponto antes dele
            }
            if self.ctrl & 0x20 != 0 {
                self.spr_rows_ready(16); // para `predict_spr_a12`
            }
            irq = self.a12_event();
        } else if self.line_hook {
            irq = self.line_event();
        }
        let res = irq.map_or(k, |n| k.min(n));
        self.next_event_dot = self.dots.wrapping_add(res);
        self.event_valid = true;
        res
    }

    /// Começo de bloco de busca: a leitura da tabela de nomes baixa A12 no 1º ponto.
    #[inline(always)]
    fn a12_low_at(&mut self, dots0: u32) {
        if self.a12 {
            self.dots = dots0.wrapping_add(1);
            self.a12_low_since = self.dots;
            self.a12 = false;
        }
    }

    /// Busca de um tile de fundo (NT, AT e os dois planos), como nos pontos 1-8 do bloco.
    #[inline(always)]
    fn fast_bg_tile(&mut self, dots0: u32) {
        self.a12_low_at(dots0);
        if self.ctrl & 0x10 != 0 {
            self.dots = dots0.wrapping_add(5);
            self.track_a12(0x1000);
        }
        self.bg_tile();
        self.dots = dots0.wrapping_add(8);
    }

    /// O mesmo, sem os pontos nem A12.
    #[inline(always)]
    fn bg_tile(&mut self) {
        self.nt_byte = self.nt_at(0x2000 | (self.v & 0x0FFF));
        let raw = self.nt_at(self.at_addr());
        self.at_byte = self.at_bits(raw);
        let pat_addr = self.bg_pat_addr();
        self.pat_addr = pat_addr;
        self.pat_lo = self.chr_at(pat_addr);
        self.pat_hi = self.chr_at(pat_addr + 8);
        self.latch_check(pat_addr + 8);
        self.inc_x();
    }

    /// Deixa `bg_lut` valendo para a paleta de agora e o modo cinza `grey`. Devolve `false` se
    /// ela já foi refeita vezes demais neste quadro: aí quem chama desenha pixel a pixel.
    fn bg_lut_ready(&mut self, grey: u8) -> bool {
        // as 16 cores do fundo comparadas como um número só (sem chamada de comparação de memória)
        let now = u128::from_le_bytes(self.palette.as_chunks::<16>().0[0]);
        if self.lut_grey == grey && u128::from_le_bytes(self.lut_pal) == now {
            return true;
        }
        if self.lut_frame != self.frame {
            self.lut_frame = self.frame;
            self.lut_builds = 0;
        }
        if self.lut_builds >= LUT_BUILDS_PER_FRAME {
            return false;
        }
        self.settle(); // a tabela antiga ainda vale para as linhas da fila
        self.lut_builds += 1;
        self.lut_grey = grey;
        self.lut_pal.copy_from_slice(&self.palette[..16]);
        let pal = self.lut_pal;
        for (att, table) in self.bg_lut.iter_mut().enumerate() {
            // a cor 0 de qualquer atributo é a de fundo
            let col = [
                pal[0] & grey,
                pal[att * 4 + 1] & grey,
                pal[att * 4 + 2] & grey,
                pal[att * 4 + 3] & grey,
            ];
            // dois pixels de cada vez: `k` são 2 bits do plano alto e 2 do baixo
            let mut pair = [0u16; 16];
            for (k, p) in pair.iter_mut().enumerate() {
                let left = ((k >> 2) & 2) | ((k >> 1) & 1);
                let right = ((k >> 1) & 2) | (k & 1);
                *p = u16::from(col[left]) | u16::from(col[right]) << 8;
            }
            for (key, entry) in table.iter_mut().enumerate() {
                let left = ((key >> 4) & 0xC) | ((key >> 2) & 3);
                let right = ((key >> 2) & 0xC) | (key & 3);
                *entry = u32::from(pair[left]) | u32::from(pair[right]) << 16;
            }
        }
        true
    }

    /// Executa `count` blocos de 8 pontos de linha visível com renderização estável: com o
    /// fundo ligado vão pelo laço enxuto ([`Ppu::bg_run`]) e o resto pixel a pixel.
    fn fast_chunks(&mut self, count: u32) {
        if self.line_hook && self.dot == 1 {
            self.line_start();
        }
        if self.latch_hook {
            // `bg_run` não vê as travas do MMC2/MMC4 mudarem no meio da linha
            self.slow_chunks(count);
            return;
        }
        let mask = self.mask;
        let grey = if mask & 0x01 != 0 { 0x30 } else { 0x3F };
        let lut_ok = mask & 0x08 != 0 && self.bg_lut_ready(grey);
        // blocos com sprite à vista; o bloco 0 não conta se os sprites são cortados na borda
        let busy = if mask & 0x10 == 0 {
            0
        } else if mask & 0x04 == 0 {
            self.spr_chunks & !1
        } else {
            self.spr_chunks
        };
        let mut left = count;
        while left != 0 {
            let chunk = (u32::from(self.dot) - 1) >> 3;
            // O fundo sai pela tabela, a não ser no bloco 0 quando ele é cortado na borda. Os
            // blocos vão em trechos seguidos sem sprite ou seguidos com sprite, para o laço só
            // de fundo não pagar pelos sprites.
            let ahead = busy >> chunk;
            let with_sprites = ahead & 1 != 0;
            let n = if !(lut_ok && (chunk != 0 || mask & 0x02 != 0)) {
                0
            } else if with_sprites {
                (!ahead).trailing_zeros().min(left)
            } else {
                ahead.trailing_zeros().min(left)
            };
            let done = if n == 0 {
                false
            } else if with_sprites {
                self.bg_run::<true>(n)
            } else {
                self.bg_run::<false>(n)
            };
            if done {
                left -= n;
            } else {
                self.slow_chunks(1);
                left -= 1;
            }
        }
    }

    /// `n` blocos seguidos com o fundo ligado, 4 pixels por consulta a `bg_lut`; com `SPRITES`,
    /// os sprites de cada bloco entram por cima do fundo já desenhado. Devolve `false`, sem
    /// mexer em nada, se os atributos não valem para o tile inteiro (só logo depois de a
    /// renderização ligar no meio da linha).
    ///
    /// Cada registrador de deslocamento do fundo é tratado como uma janela de dois tiles: o byte
    /// alto é o tile que está saindo e o baixo o seguinte. Os 8 pixels do bloco são os bits
    /// 15-fx a 8-fx da janela, e a janela do bloco seguinte é a mesma andada de um tile, com o
    /// tile buscado neste bloco entrando por baixo. É o que dão os deslocamentos de 1 bit por
    /// ponto de [`Ppu::step`].
    fn bg_run<const SPRITES: bool>(&mut self, n: u32) -> bool {
        let d = u32::from(self.dot);
        let grey = if self.mask & 0x01 != 0 { 0x30 } else { 0x3F };
        let whole = |bits: u8, bit: u8| if bits & bit != 0 { 0xFFu16 } else { 0 };
        let (w_lo, w_hi, w_alo, w_ahi) = if d != 1 {
            (
                ((self.bg_lo << 1) & 0xFF00) | u16::from(self.pat_lo),
                ((self.bg_hi << 1) & 0xFF00) | u16::from(self.pat_hi),
                ((self.at_lo << 1) & 0xFF00) | whole(self.at_byte, 1),
                ((self.at_hi << 1) & 0xFF00) | whole(self.at_byte, 2),
            )
        } else {
            (self.bg_lo, self.bg_hi, self.at_lo, self.at_hi)
        };
        // cada byte das janelas de atributo tem que ser 0x00 ou 0xFF
        if ((w_alo ^ (w_alo >> 1)) | (w_ahi ^ (w_ahi >> 1))) & 0x7F7F != 0 {
            return false;
        }
        let fx = u32::from(self.fine_x);
        // as duas janelas de padrão numa palavra (plano alto em cima) e o atributo de cada tile
        let mut w = u32::from(w_hi) << 16 | u32::from(w_lo);
        let mut a = usize::from(((w_ahi >> 14) & 2) | (w_alo >> 15));
        let mut b = usize::from((w_ahi & 2) | (w_alo & 1));
        let mut v = self.v;
        let bg_high = self.ctrl & 0x10 != 0;
        // base dos padrões do fundo com a linha do tile (não muda no meio da linha)
        let pat_base = (usize::from(self.ctrl & 0x10) << 8) | usize::from(v >> 12);
        let (mut nt_byte, mut at_byte, mut pat_lo, mut pat_hi) =
            (self.nt_byte, self.at_byte, self.pat_lo, self.pat_hi);

        let first = ((d - 1) >> 3) as usize;
        let row =
            &mut self.fb[self.scanline as usize].as_chunks_mut::<8>().0[first..first + n as usize];
        let last = row.len().wrapping_sub(1);
        for (i, out) in row.iter_mut().enumerate() {
            let c_lo = (((w & 0xFFFF) << fx) >> 8) as u8;
            let c_hi = (((w >> 16) << fx) >> 8) as u8;
            let k0 = usize::from((c_hi & 0xF0) | (c_lo >> 4));
            let k1 = usize::from(((c_hi & 0x0F) << 4) | (c_lo & 0x0F));
            let (mut p0, mut p1) = (self.bg_lut[a & 3][k0], self.bg_lut[a & 3][k1]);
            if a != b {
                // o bloco pega pixels de dois tiles com atributos diferentes
                let (m0, m1) = BLEND[(fx & 7) as usize];
                p0 = (p0 & m0) | (self.bg_lut[b & 3][k0] & !m0);
                p1 = (p1 & m1) | (self.bg_lut[b & 3][k1] & !m1);
            }
            out[..4].copy_from_slice(&p0.to_le_bytes());
            out[4..].copy_from_slice(&p1.to_le_bytes());
            if SPRITES {
                let sprites = &self.spr_line.as_chunks::<8>().0[first + i];
                let last_column = first + i == 31;
                if overlay_sprites(out, sprites, &self.palette, grey, c_lo | c_hi, last_column) {
                    self.status |= 0x40; // sprite 0
                }
            }

            // busca do tile seguinte: nome, atributo e os dois planos do padrão
            let table = usize::from(self.nt[usize::from(v >> 10) & 3]);
            nt_byte = self.vram[table + usize::from(v & 0x3FF)];
            let at_off = 0x3C0 | usize::from((v >> 4) & 0x38) | usize::from((v >> 2) & 7);
            let raw = self.vram[table + at_off];
            // os 2 bits do quadrante do tile: bit 1 do Y grosso e bit 1 do X grosso
            at_byte = (raw >> (((v >> 4) & 4) | (v & 2))) & 3;
            let pat_addr = pat_base | (usize::from(nt_byte) << 4);
            let (page, off) = ((pat_addr >> 10) & 7, pat_addr & 0x3FF);
            (pat_lo, pat_hi) = if self.chr_writable {
                // o deslocamento é sempre menor que a CHR-RAM (32 KB): a máscara só tira a checagem
                let o = self.chr[page] as usize + off;
                (self.vram[o & 0x7FFF], self.vram[(o + 8) & 0x7FFF])
            } else {
                let p = self.chr_page[page];
                (p[off], p[off | 8])
            };
            // incremento de X do "loopy"
            v = if v & 0x001F == 31 {
                (v & !0x001F) ^ 0x0400
            } else {
                v.wrapping_add(1)
            };
            if i == last {
                break;
            }
            w = ((w << 8) & 0xFF00_FF00) | u32::from(pat_hi) << 16 | u32::from(pat_lo);
            a = b;
            b = usize::from(at_byte);
        }

        // A12, como em `fast_bg_tile`: a leitura da tabela de nomes o baixa no 1º ponto do bloco
        // e, com os padrões do fundo em $1000, ele sobe no 5º. A subida só conta para o mapper
        // se ele estava baixo havia mais de 10 pontos, o que só pode acontecer no 1º bloco: nos
        // seguintes ele ficou baixo 4 pontos
        let dots0 = self.dots;
        if self.a12 {
            self.a12_low_since = dots0.wrapping_add(1);
            self.a12 = false;
        }
        if bg_high {
            if dots0.wrapping_add(5).wrapping_sub(self.a12_low_since) > 10 && self.a12_hook {
                self.a12_rises += 1;
            }
            self.a12 = true;
            if n > 1 {
                self.a12_low_since = dots0.wrapping_add(8 * (n - 1) + 1);
            }
        }
        self.dots = dots0.wrapping_add(8 * n);
        // no fim da linha visível, o incremento de Y vem depois do último de X
        let end = d + 8 * n;
        self.v = if end == 257 { inc_y_of(v) } else { v };
        self.dot = end as u16;
        // os registradores como ficam depois dos 8 pontos do último bloco
        self.bg_lo = ((w & 0xFFFF) as u16) << 7;
        self.bg_hi = ((w >> 16) as u16) << 7;
        let whole = |att: usize, bit: usize| if att & bit != 0 { 0xFFu16 } else { 0 };
        self.at_lo = ((whole(a, 1) << 8) | whole(b, 1)) << 7;
        self.at_hi = ((whole(a, 2) << 8) | whole(b, 2)) << 7;
        (self.nt_byte, self.at_byte, self.pat_lo, self.pat_hi) = (nt_byte, at_byte, pat_lo, pat_hi);
        self.pat_addr = (pat_base | (usize::from(nt_byte) << 4)) as u16;
        true
    }

    /// `count` blocos de 8 pontos, pixel a pixel: os que têm sprite à vista, fundo desligado
    /// ou cortado na borda, e os que [`Ppu::bg_run`] não aceita.
    fn slow_chunks(&mut self, count: u32) {
        let mask = self.mask;
        let grey = if mask & 0x01 != 0 { 0x30 } else { 0x3F };
        let spr_on = mask & 0x10 != 0;
        let bg_on_base = mask & 0x08 != 0;
        let fx = u32::from(self.fine_x);
        let sl = self.scanline as usize;
        let mut d = i32::from(self.dot);
        // os registradores de deslocamento ficam em variáveis durante o laço (nada mais os lê
        // aqui dentro) e voltam para a PPU no fim
        let (mut bg_lo, mut bg_hi, mut at_lo, mut at_hi) =
            (self.bg_lo, self.bg_hi, self.at_lo, self.at_hi);

        for _ in 0..count {
            let x0 = (d - 1) as usize;
            let spr_here =
                spr_on && (x0 >= 8 || mask & 0x04 != 0) && (self.spr_chunks >> (x0 >> 3)) & 1 != 0;
            let bg_on = bg_on_base && (x0 >= 8 || mask & 0x02 != 0);
            let dots0 = self.dots;

            let (full_lo, full_hi, full_alo, full_ahi) = if d != 1 {
                (
                    ((bg_lo << 1) & 0xFF00) | u16::from(self.pat_lo),
                    ((bg_hi << 1) & 0xFF00) | u16::from(self.pat_hi),
                    ((at_lo << 1) & 0xFF00) | if self.at_byte & 1 != 0 { 0xFF } else { 0 },
                    ((at_hi << 1) & 0xFF00) | if self.at_byte & 2 != 0 { 0xFF } else { 0 },
                )
            } else {
                (bg_lo, bg_hi, at_lo, at_hi)
            };
            let cur = |r: u16| ((u32::from(r) << fx) >> 8) as u8;

            let (mut pat, mut att) = (0u16, 0u16);
            let mut bg_zero = !bg_on;
            if bg_on {
                pat = (SPREAD[usize::from(cur(full_hi))] << 1) | SPREAD[usize::from(cur(full_lo))];
                if pat == 0 {
                    bg_zero = true;
                } else {
                    att = (SPREAD[usize::from(cur(full_ahi))] << 1)
                        | SPREAD[usize::from(cur(full_alo))];
                }
            }

            // leituras diretas: NT e AT em $2000-$2FFF (A12 sempre 0); padrões em CHR
            self.fast_bg_tile(dots0);
            if d + 7 == 256 {
                self.inc_y();
            }

            bg_lo = full_lo << 7;
            bg_hi = full_hi << 7;
            at_lo = full_alo << 7;
            at_hi = full_ahi << 7;
            // índice de cor de cada pixel do fundo: 2 bits do padrão e, onde o padrão não é 0,
            // 2 bits do atributo (a máscara faz o "pcol ? ... : 0" para os 8 de uma vez)
            let att = att & (((pat | (pat >> 1)) & 0x5555) * 3);
            let bg_idx =
                |k: usize| (((att >> (14 - 2 * k)) & 3) << 2 | ((pat >> (14 - 2 * k)) & 3)) as u8;
            let pal = &self.palette;
            let mut px = [0u8; 8];
            if !spr_here {
                if bg_zero {
                    px = [pal[0] & grey; 8];
                } else {
                    for (k, o) in px.iter_mut().enumerate() {
                        *o = pal[usize::from(bg_idx(k))] & grey;
                    }
                }
            } else {
                let spl: &[u8; 8] = self.spr_line[x0..x0 + 8].try_into().unwrap_or(&[0; 8]);
                let mut hit = false;
                for (k, (o, &sp)) in px.iter_mut().zip(spl).enumerate() {
                    let b = bg_idx(k);
                    let mut idx = b;
                    if sp & 3 != 0 {
                        if sp & 0x40 != 0 && b != 0 && x0 + k != 255 {
                            hit = true; // sprite 0
                        }
                        idx = if b != 0 && sp & 0x20 != 0 {
                            b
                        } else {
                            0x10 | (sp & 0x0F)
                        };
                    }
                    *o = pal[usize::from(idx)] & grey; // idx com cor nunca cai nos espelhos $3F10/14/18/1C
                }
                if hit {
                    self.status |= 0x40;
                }
            }
            self.fb[sl][x0..x0 + 8].copy_from_slice(&px);
            d += 8;
        }
        (self.bg_lo, self.bg_hi, self.at_lo, self.at_hi) = (bg_lo, bg_hi, at_lo, at_hi);
        self.dot = d as u16;
    }

    /// `k` pontos seguidos de linha visível (pontos 1 a 256) com renderização estável, quando
    /// não dá um bloco inteiro: o CPU leu ou escreveu um registrador no meio dele (um jogo que
    /// espera o sprite 0 lendo $2002 em laço faz isso a linha toda). É o que [`Ppu::step`] faz
    /// nesses pontos, na mesma ordem, sem as conferências de que aqui já se sabe o resultado.
    fn fast_dots(&mut self, k: u32) {
        let sl = self.scanline as usize;
        let mask = self.mask;
        let grey = if mask & 0x01 != 0 { 0x30 } else { 0x3F };
        let bit = 0x8000u16 >> self.fine_x;
        let (bg_on, bg_left) = (mask & 0x08 != 0, mask & 0x02 != 0);
        let (spr_on, spr_left) = (mask & 0x10 != 0, mask & 0x04 != 0);
        let mut d = u32::from(self.dot);
        if self.line_hook && (d..d + k).contains(&3) {
            self.line_start();
        }
        for _ in 0..k {
            self.dots = self.dots.wrapping_add(1);
            // desloca antes de desenhar: o pixel x usa o registrador já deslocado x vezes
            if d >= 2 {
                self.shift_bg();
            }
            let x = (d - 1) as usize;
            let (mut bg, mut idx) = (0u8, 0u8);
            if bg_on && (x >= 8 || bg_left) {
                bg = (if self.bg_hi & bit != 0 { 2 } else { 0 }) | u8::from(self.bg_lo & bit != 0);
                if bg != 0 {
                    let att = (if self.at_hi & bit != 0 { 2 } else { 0 })
                        | u8::from(self.at_lo & bit != 0);
                    idx = (att << 2) | bg;
                }
            }
            if spr_on && (x >= 8 || spr_left) {
                if !self.spr_line_ok {
                    self.build_spr_line();
                }
                let sp = self.spr_line[x];
                if sp & 3 != 0 {
                    if sp & 0x40 != 0 && bg != 0 && x != 255 {
                        self.status |= 0x40; // sprite 0
                    }
                    if bg == 0 || sp & 0x20 == 0 {
                        idx = 0x10 | (sp & 0x0F);
                    }
                }
            }
            // idx com cor nunca cai nos espelhos $3F10/14/18/1C
            self.fb[sl][x] = self.palette[usize::from(idx)] & grey;

            // a busca do tile seguinte, um passo por ponto
            match (d - 1) & 7 {
                0 => {
                    if d != 1 {
                        self.load_shifters();
                    }
                    self.nt_byte = self.mem_read(0x2000 | (self.v & 0x0FFF));
                    self.pat_addr = self.bg_pat_addr();
                }
                2 => {
                    let a = self.mem_read(self.at_addr());
                    self.at_byte = self.at_bits(a);
                }
                4 => self.pat_lo = self.mem_read(self.pat_addr),
                6 => self.pat_hi = self.mem_read(self.pat_addr | 8),
                7 => self.inc_x(),
                _ => {}
            }
            if d == 256 {
                self.inc_y();
            }
            d += 1;
        }
        self.dot = d as u16;
    }

    #[inline(always)]
    fn spr_pattern(&self, n: usize, a: u16) -> u8 {
        let b = self.pattern::<true>(a);
        if n < usize::from(self.spr_count) && self.spr_attr[n] & 0x40 != 0 {
            reverse8(b)
        } else {
            b
        }
    }

    /// Executa a busca de sprite n (8 pontos).
    #[inline(always)]
    fn fast_spr_fetch(&mut self, n: usize) {
        let dots0 = self.dots;
        self.oam_addr = 0;
        self.a12_low_at(dots0);
        let a_lo = self.spr_addr[n];
        if a_lo & 0x1000 != 0 {
            self.dots = dots0.wrapping_add(5);
            self.track_a12(a_lo);
        }
        self.spr_lo[n] = self.spr_pattern(n, a_lo);
        self.spr_hi[n] = self.spr_pattern(n, a_lo + 8);
        self.latch_check(a_lo + 8);
        self.spr_line_ok = false;
        self.dots = dots0.wrapping_add(8);
        self.dot += 8;
    }

    /// Ponto 257: deslocamento final, loopy e avaliação de sprites.
    fn spr_start(&mut self) {
        self.shift_bg();
        self.load_shifters();
        self.copy_x();
        self.eval_sprites(i32::from(self.scanline));
    }

    /// Ponto 257 e a busca do sprite 0.
    fn fast_spr_start(&mut self) {
        self.spr_start();
        self.fast_spr_fetch(0);
    }

    /// Pontos 257-261: deslocamento, loopy, avaliação, buscas lixo e padrão baixo do sprite 0.
    fn fast_spr_start_to_261(&mut self) {
        let dots0 = self.dots;
        self.spr_start();
        self.oam_addr = 0;
        self.a12_low_at(dots0);
        let a_lo = self.spr_addr[0];
        self.dots = dots0.wrapping_add(5);
        self.track_a12(a_lo);
        self.spr_lo[0] = self.spr_pattern(0, a_lo);
        self.spr_line_ok = false;
        self.dot = 262;
    }

    /// Pontos 262-264: ponto 262 e busca do padrão alto do sprite 0 (pontos 263-264).
    fn fast_spr_start_from_262(&mut self) {
        let dots0 = self.dots;
        self.oam_addr = 0;
        let a_hi = self.spr_addr[0] + 8;
        self.dots = dots0.wrapping_add(2);
        self.track_a12(a_hi);
        self.spr_hi[0] = self.spr_pattern(0, a_hi);
        self.latch_check(a_hi);
        self.spr_line_ok = false;
        self.dots = dots0.wrapping_add(3);
        self.dot = 265;
    }

    /// Busca do 1º tile de fundo da próxima linha (pontos 321-328).
    #[inline(always)]
    fn fast_bg_fetch_1(&mut self) {
        self.fast_bg_tile(self.dots);
        self.shift_bg7();
        self.dot = 329;
    }

    /// Busca do 2º tile de fundo da próxima linha (pontos 329-336).
    #[inline(always)]
    fn fast_bg_fetch_2(&mut self) {
        let dots0 = self.dots;
        self.shift_bg();
        self.load_shifters();
        self.fast_bg_tile(dots0);
        self.shift_bg7();
        self.dot = 337;
    }

    /// Fim da linha e ponto 0 da próxima (pontos 337-340 e 0, 5 pontos).
    #[inline(always)]
    fn fast_line_tail(&mut self) {
        self.shift_bg();
        self.load_shifters();
        self.dots = self.dots.wrapping_add(5);
        self.dot = 1;
        self.scanline += 1;
        self.line_ready = self.line_hook;
        if self.scanline == 240 {
            self.draw_end();
        }
        self.update_nmi();
        self.rendering = self.render_on();
    }

    /// A partir de 265 até o fim da linha e o ponto 0 (77 pontos).
    #[inline(always)]
    fn fast_line_from_265(&mut self) {
        for k in 1..8 {
            self.fast_spr_fetch(k);
        }
        self.fast_bg_fetch_1();
        self.fast_bg_fetch_2();
        self.fast_line_tail();
    }

    /// Uma linha visível inteira, do ponto 1 ao 0 da seguinte (341 pontos), em que ninguém mexe
    /// na PPU no meio. O desenho vai para a fila; aqui fica só o que o resto do console enxerga.
    /// Devolve `false`, sem mexer em nada, se a linha tem que ir aos pedaços: atributos que não
    /// valem para o tile inteiro (só logo depois de a renderização ligar no meio da linha),
    /// paleta trocada vezes demais no quadro ([`Ppu::bg_lut_ready`]) ou as travas do MMC2/MMC4
    /// com CHR-RAM, que nenhum cartucho junta.
    fn whole_line(&mut self) -> bool {
        let (at_lo, at_hi) = (self.at_lo, self.at_hi);
        if ((at_lo ^ (at_lo >> 1)) | (at_hi ^ (at_hi >> 1))) & 0x7F7F != 0
            || self.latch_hook && self.chr_writable
        {
            return false;
        }
        let mask = self.mask;
        let grey = if mask & 0x01 != 0 { 0x30 } else { 0x3F };
        if mask & 0x08 != 0 && !self.bg_lut_ready(grey) {
            return false;
        }
        if self.line_hook {
            self.line_start();
        }
        let dots0 = self.dots;
        let v = self.v;
        let side = usize::from(self.ctrl >> 4) & 1;
        // a tabela de nomes em que a linha começa e a vizinha, onde o X dá a volta
        let tables = [v, v ^ 0x0400].map(|v| self.nt[usize::from(v >> 10) & 3]);
        let page = |i: usize| side * 4 + i;
        let mut line = Line {
            pages: [0, 1, 2, 3].map(|i| self.chr_page[page(i)]),
            ram: self
                .chr_writable
                .then(|| [0, 1, 2, 3].map(|i| self.chr[page(i)] as u16)),
            latch: None,
            names: tables.map(|t| t + (v & 0x03E0)),
            attrs: tables.map(|t| t + (0x03C0 | ((v >> 4) & 0x38))),
            row: self.scanline as u8,
            mask,
            fine_x: self.fine_x,
            fine_y: (v >> 12) as u8,
            first: [
                Tile {
                    lo: (self.bg_lo >> 8) as u8,
                    hi: (self.bg_hi >> 8) as u8,
                    att: ((at_hi >> 14) & 2 | at_lo >> 15) as u8,
                },
                Tile {
                    lo: self.bg_lo as u8,
                    hi: self.bg_hi as u8,
                    att: (at_hi & 2 | at_lo & 1) as u8,
                },
            ],
            col: (v & 0x1F) as u8,
            quad: ((v >> 4) & 4) as u8,
            sprites: Sprites {
                count: self.spr_count,
                x: self.spr_x,
                attr: self.spr_attr,
                lo: self.spr_lo,
                hi: self.spr_hi,
            },
        };
        if self.latch_hook {
            self.line_latch(side, &mut line);
        }
        if mask & 0x18 == 0x18
            && self.status & 0x40 == 0
            && self.spr0_in_line
            && line.sprite0_hits(&self.vram)
        {
            self.status |= 0x40;
        }
        self.overflow_pass(i32::from(self.scanline), 1..257);
        if self.queue.full() {
            // quem desenha está atrasado: esta sai daqui mesmo (as linhas não dependem umas das
            // outras)
            let out = &mut self.fb[line.row()];
            line.draw(&self.vram, &self.bg_lut, &self.palette, out);
        } else {
            self.queue.push(line);
        }
        self.v = inc_y_of(v);
        self.copy_x();
        self.line_end(dots0, i32::from(self.scanline));
        self.dots = dots0.wrapping_add(341);
        self.scanline += 1;
        if self.scanline == 240 {
            self.draw_end();
        }
        true
    }

    /// MMC2 e MMC4: se a linha busca um tile $FD ou $FE, o desenho precisa dos dois bancos, e a
    /// trava fica como o último deles a deixa.
    fn line_latch(&mut self, side: usize, line: &mut Line<'a>) {
        if self.latch_narrow && side == 0 && line.fine_y != 0 {
            return;
        }
        let mut last = None;
        for i in 0..32 {
            let col = u16::from(line.col) + i;
            let name = self.vram[usize::from(line.names[usize::from(col >> 5) & 1] + (col & 31))];
            if name == 0xFD || name == 0xFE {
                last = Some(u8::from(name == 0xFE));
            }
        }
        if let Some(bank) = last {
            let table = |o: u32| -> &'a [u8; 0x1000] {
                let o = o as usize;
                // INFALLIBLE: como em `rom_page`
                self.chr_rom[o..o + 0x1000]
                    .try_into()
                    .expect("banco de CHR fora da ROM")
            };
            line.latch = Some(self.latch_chr[side].map(table));
            self.latch[side] = bank;
            self.latch_apply(side);
        }
    }

    /// A linha de pré-render do ponto 2 ao 0 da linha 0, em `k` pontos (um a menos em quadro
    /// ímpar): buscas que ninguém vê, e `v` recebe `t` inteiro.
    fn pre_line(&mut self, k: u32) {
        let dots0 = self.dots.wrapping_sub(1);
        if self.line_hook {
            self.line_start();
        }
        if self.a12 {
            // só se o CPU acabou de usar $2007; a leitura do atributo, no ponto 3, o baixa
            self.a12 = false;
            self.a12_low_since = dots0.wrapping_add(3);
        }
        self.v = self.t;
        self.line_end(dots0, -1000); // só as buscas vazias
        self.dots = self.dots.wrapping_add(k);
        self.scanline = 0;
        self.odd_frame = !self.odd_frame;
        self.frame = self.frame.wrapping_add(1);
    }

    /// O fim de uma linha desenhada de uma vez (do ponto 257 em diante), com `v` já na linha
    /// seguinte: os sprites dela, os dois primeiros tiles e A12 na linha inteira. `dots0` é o
    /// contador de pontos antes do ponto 1.
    #[inline(always)]
    fn line_end(&mut self, dots0: u32, line: i32) {
        self.eval_sprites(line);
        self.oam_addr = 0;
        if self.latch_hook {
            for n in 0..8 {
                let a = self.spr_addr[n];
                self.spr_lo[n] = self.spr_pattern(n, a);
                self.spr_hi[n] = self.spr_pattern(n, a + 8);
                self.latch_check(a + 8);
            }
        } else {
            let count = usize::from(self.spr_count).min(8);
            for n in 0..count {
                let a = self.spr_addr[n];
                self.spr_lo[n] = self.spr_pattern(n, a);
                self.spr_hi[n] = self.spr_pattern(n, a + 8);
            }
            if count < 8 {
                // as vagas leem todas o mesmo tile
                let a = self.spr_addr[7];
                let (lo, hi) = (self.pattern::<true>(a), self.pattern::<true>(a + 8));
                self.spr_lo[count..].fill(lo);
                self.spr_hi[count..].fill(hi);
            }
        }
        self.bg_tile();
        let (lo, hi, at) = (self.pat_lo, self.pat_hi, self.at_byte);
        self.bg_tile();
        self.bg_lo = u16::from(lo) << 8 | u16::from(self.pat_lo);
        self.bg_hi = u16::from(hi) << 8 | u16::from(self.pat_hi);
        self.at_lo = att_byte(at, 1) << 8 | att_byte(self.at_byte, 1);
        self.at_hi = att_byte(at, 2) << 8 | att_byte(self.at_byte, 2);
        self.a12_line(dots0);
        self.dot = 1;
        self.line_ready = self.line_hook;
        self.update_nmi();
    }

    /// A12 nas buscas de uma linha inteira: 32 tiles do fundo, os 8 sprites e 2 tiles. Entre
    /// duas buscas em $1000 ele só desce por 4 pontos, e depois de uma em $0000 ficou baixo por
    /// 12: conta uma subida em cada busca em $1000 que vem depois de uma em $0000. A da primeira
    /// depende de como a linha anterior acabou.
    fn a12_line(&mut self, dots0: u32) {
        let bg = self.ctrl & 0x10 != 0;
        let spr = if self.ctrl & 0x20 != 0 {
            self.cur_spr_a12()
        } else if self.ctrl & 0x08 != 0 {
            0xFF
        } else {
            0
        };
        if self.a12 {
            self.a12_low_since = dots0.wrapping_add(1);
        }
        // bit 0 = o fundo, 1 a 8 = os sprites, 9 = os dois tiles do fim
        let high = (if bg { 0x201 } else { 0 }) | u32::from(spr) << 1;
        let mut rises = high & !(high << 1);
        if dots0.wrapping_add(5).wrapping_sub(self.a12_low_since) <= 10 {
            rises &= !1;
        }
        if self.a12_hook {
            self.a12_rises += rises.count_ones();
        }
        self.a12 = bg;
        if bg {
            self.a12_low_since = dots0.wrapping_add(329);
        } else if spr != 0 {
            // a busca seguinte à do último sprite em $1000 o baixou
            let after = 8 - spr.leading_zeros();
            self.a12_low_since = dots0.wrapping_add(257 + 8 * after);
        }
    }

    /// O sprite 0 pode acertar o fundo nos `left` pontos a partir do ponto `d` da linha visível?
    /// Responde `true` na dúvida.
    fn spr0_may_hit(&self, d: i32, left: u32) -> bool {
        // já acertou neste quadro, os sprites estão desligados ou ele não está na linha
        if self.status & 0x40 != 0 || self.mask & 0x10 == 0 || !self.spr0_in_line {
            return false;
        }
        // do primeiro ao último pixel com cor dele
        let bits = self.spr_lo[0] | self.spr_hi[0];
        let (x, at) = ((d - 1) as u32, u32::from(self.spr_x[0]));
        bits != 0 && at + bits.leading_zeros() < x + left && x + bits.trailing_zeros() <= at + 7
    }

    /// Como [`Ppu::run`], para a leitura de $2002: pode deixar por fazer os últimos pontos
    /// quando eles não mudam o que a leitura devolve nem o que ela faz. Devolve quantos pontos
    /// andou; os que faltam saem na próxima chamada.
    ///
    /// Um jogo que espera o sprite 0 (ou o vblank) lendo $2002 em laço faria a PPU andar de
    /// poucos em poucos pontos, sempre fora dos atalhos. Na linha visível com a renderização
    /// estável o status só muda onde a flag de sprites demais liga e onde o sprite 0 encontra o
    /// fundo, e a leitura só mexe na flag de vblank e na trava de escrita, que não entram no
    /// desenho. Então o que não chega ao fim da linha espera, se nenhum dos dois pode acontecer
    /// ali.
    pub fn run_for_status(&mut self, n: u32) -> u32 {
        let mut left = n;
        while left != 0 {
            let d = i32::from(self.dot);
            if !(d != 0 && self.render_on() && self.steady() && self.scanline < 240) {
                break;
            }
            let rest = (342 - d) as u32; // até o ponto 0 da linha seguinte
            if left >= rest {
                self.run(rest);
                left -= rest;
                continue;
            }
            let visible = (257 - d).clamp(0, left as i32) as u32;
            if visible != 0 && self.spr0_may_hit(d, visible)
                || self.overflow_in(i32::from(self.scanline), d..d + left as i32)
            {
                break;
            }
            return n - left;
        }
        self.run(left);
        n
    }

    /// Por quantos pontos, a partir de agora, $2002 com certeza continua dando o que a última
    /// leitura deu. Uma conta por baixo, e só das flags de sprite: a de vblank muda em eventos
    /// ([`Ppu::dots_to_event`]).
    pub fn status_room(&mut self) -> u32 {
        if (self.status ^ self.io_db) & 0xE0 != 0 || self.status & 0x80 != 0 || !self.steady() {
            return 0;
        }
        let far = self.dots_until(PRE_LINE, 0) - 1; // onde as duas flags de sprite apagam
        let (sl, d) = (i32::from(self.scanline), i32::from(self.dot));
        if !self.render_on() || (240..PRE_LINE).contains(&sl) {
            return far;
        }
        let sl = if sl == PRE_LINE { -1 } else { sl };
        let mut room = far;
        if self.status & 0x40 == 0 && self.mask & 0x18 == 0x18 {
            // o sprite 0 nesta linha, e nas que a OAM de agora dá a ele
            if sl >= 0 && d <= 256 && self.spr0_may_hit(d.max(1), (257 - d.max(1)) as u32) {
                return 0;
            }
            let y = i32::from(self.oam[0]);
            let line = (y + 1).max(sl + 1);
            if line <= (y + i32::from(self.spr_height())).min(239) {
                room = self.dots_until(line, 1) - 1;
            }
        }
        if self.status & 0x20 == 0 {
            let (line, dot) = self.crowded_from(sl.max(0));
            if line == sl && dot < d {
                return 0; // passou sem ligar (a tela estava apagada): não vale procurar a próxima
            }
            if line < 240 {
                room = room.min(self.dots_until(line, dot) - 1);
            }
        }
        room
    }

    /// Avança `n` pontos, com atalhos onde nada externo acontece.
    pub fn run(&mut self, mut n: u32) {
        while n != 0 {
            let mut sl = i32::from(self.scanline);
            let mut d = i32::from(self.dot);
            let rend = self.render_on();
            if !self.steady() {
                self.step();
                n -= 1;
                continue;
            }
            if rend && sl < 240 {
                if d == 1 && n >= 341 && self.whole_line() {
                    n -= 341;
                    continue;
                }
                if (1..=249).contains(&d) && (d - 1) & 7 == 0 && n >= 8 {
                    if self.mask & 0x10 != 0 && !self.spr_line_ok {
                        self.build_spr_line();
                    }
                    let avail = ((257 - d) as u32 >> 3).min(n >> 3);
                    self.fast_chunks(avail);
                    self.overflow_pass(sl, d..d + avail as i32 * 8);
                    n -= avail * 8;
                    continue;
                }
                if (1..=256).contains(&d) {
                    // no meio de um bloco, ou sem pontos para um inteiro: até o fim dele
                    let k = (8 - ((d - 1) & 7) as u32).min(n);
                    self.fast_dots(k);
                    self.overflow_pass(sl, d..d + k as i32);
                    n -= k;
                    continue;
                }
                let took = match d {
                    257 if n >= 85 => {
                        self.fast_spr_start();
                        self.fast_line_from_265();
                        85
                    }
                    265 if n >= 77 => {
                        self.fast_line_from_265();
                        77
                    }
                    257 if n >= 8 => {
                        self.fast_spr_start();
                        8
                    }
                    257 if n >= 5 => {
                        self.fast_spr_start_to_261();
                        5
                    }
                    262 if n >= 3 => {
                        self.fast_spr_start_from_262();
                        3
                    }
                    265..=313 if (d - 257) & 7 == 0 && n >= 8 => {
                        self.fast_spr_fetch(((d - 257) >> 3) as usize);
                        8
                    }
                    321 if n >= 8 => {
                        self.fast_bg_fetch_1();
                        8
                    }
                    329 if n >= 8 => {
                        self.fast_bg_fetch_2();
                        8
                    }
                    337 if n >= 5 => {
                        self.fast_line_tail();
                        5
                    }
                    _ => 0,
                };
                if took != 0 {
                    n -= took;
                    continue;
                }
            }
            if rend && sl == PRE_LINE && d == 2 && !self.latch_hook {
                let k = 340 - u32::from(self.odd_frame);
                // o primeiro tile foi buscado com a tabela de agora
                if n >= k && (self.pat_addr >> 8) as u8 & 0x10 == self.ctrl & 0x10 {
                    self.pre_line(k);
                    n -= k;
                    continue;
                }
            }
            // nada acontece (fora v no barramento em 240 e a flag em 241)
            let vblank =
                (240..PRE_LINE).contains(&sl) && !(sl == 240 && d == 0 || sl == 241 && d <= 1);
            let blank_line = !rend && sl < 240; // linha visível sem renderização
            if blank_line {
                self.line_break();
            }
            if vblank || blank_line {
                let mut k = ((341 - d) as u32).min(n);
                if blank_line && (1..=256).contains(&d) {
                    let end = (d as u32 + k - 1).min(256);
                    k = end - d as u32 + 1;
                    let c = self.blank_color();
                    self.fb[sl as usize][(d - 1) as usize..end as usize].fill(c);
                } else if blank_line && d == 0 {
                    k = 1;
                }
                self.dots = self.dots.wrapping_add(k);
                d += k as i32;
                if d > 340 {
                    d = 0;
                    sl += 1;
                }
                self.dot = d as u16;
                self.scanline = sl as i16;
                self.update_nmi();
                n -= k;
                continue;
            }
            self.step();
            n -= 1;
        }
    }
}
