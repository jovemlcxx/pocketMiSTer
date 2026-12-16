//! O lado do vídeo que a CPU enxerga: os registradores $2100 a $213F, a memória de vídeo, as cores
//! e os 128 sprites. O desenho é de [`crate::line`], uma linha por vez, a partir de uma cópia dos
//! registradores ([`Regs`]).

use crate::bus::Ram;
use crate::line::{Screen, Source};
use crate::queue::{Painter, Queue};

/// Os registradores que valem para uma linha.
#[derive(Clone, Copy)]
pub struct Regs {
    /// $2100: apagada no bit 7, brilho nos 4 de baixo
    pub display: u8,
    /// $2101: tamanho e lugar dos sprites
    pub obj: u8,
    /// $2105: modo nos 3 bits de baixo, BG3 na frente no 3, blocos de 16x16 nos 4 de cima
    pub mode: u8,
    pub mosaic: u8,
    /// $2107 a $210A: onde está o mapa de cada fundo, e o tamanho dele
    pub map: [u8; 4],
    /// onde estão os desenhos de cada fundo, em palavras
    pub tiles: [u16; 4],
    pub h_scroll: [u16; 4],
    pub v_scroll: [u16; 4],
    /// $211A
    pub m7_flags: u8,
    /// a, b, c, d, o centro (x, y) e a rolagem (h, v) do modo 7
    pub m7: [i16; 8],
    /// $2123 a $2125: que janelas valem para cada camada, 4 bits para cada uma
    pub windows: [u8; 3],
    /// esquerda e direita das duas janelas
    pub edges: [u8; 4],
    /// $212A e $212B: como as duas janelas se juntam
    pub logic: [u8; 2],
    /// $212C a $212F: camadas na tela principal e na secundária, e quais delas a janela corta
    pub main: u8,
    pub sub: u8,
    pub main_cut: u8,
    pub sub_cut: u8,
    /// $2130 e $2131: a conta de cores
    pub math: u8,
    pub math_on: u8,
    pub fixed: u16,
    /// $2133
    pub setini: u8,
}

impl Regs {
    pub const OFF: Regs = Regs {
        display: 0x80,
        obj: 0,
        mode: 0,
        mosaic: 0,
        map: [0; 4],
        tiles: [0; 4],
        h_scroll: [0; 4],
        v_scroll: [0; 4],
        m7_flags: 0,
        m7: [0; 8],
        windows: [0; 3],
        edges: [0; 4],
        logic: [0; 2],
        main: 0,
        sub: 0,
        main_cut: 0,
        sub_cut: 0,
        math: 0,
        math_on: 0,
        fixed: 0,
        setini: 0,
    };

    /// O modo 7 com o bit 7 da cor valendo prioridade.
    pub fn ext_bg(&self) -> bool {
        self.setini & 0x40 != 0
    }
}

/// Os sprites prontos para o desenho: que sprites cada linha toca, pela ordem da memória.
pub struct Objects {
    pub rows: [[u32; 4]; 240],
    pub list: [Object; 128],
}

#[derive(Clone, Copy)]
pub struct Object {
    /// de -256 a 255
    pub x: i16,
    pub y: u8,
    /// lado em blocos de 8 pontos
    pub width: u8,
    pub height: u8,
    pub tile: u8,
    /// paleta, prioridade, espelhos e a metade dos desenhos, como na memória
    pub flags: u8,
}

impl Objects {
    pub const EMPTY: Objects = Objects {
        rows: [[0; 4]; 240],
        list: [Object {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            tile: 0,
            flags: 0,
        }; 128],
    };

    /// Refaz tudo a partir da memória dos sprites. `size` são os 3 bits de cima de $2101.
    #[inline(never)]
    fn build(&mut self, oam: &[u8; 544], size: u8) {
        const SIZES: [[(u8, u8); 2]; 8] = [
            [(1, 1), (2, 2)],
            [(1, 1), (4, 4)],
            [(1, 1), (8, 8)],
            [(2, 2), (4, 4)],
            [(2, 2), (8, 8)],
            [(4, 4), (8, 8)],
            [(2, 4), (4, 8)],
            [(2, 4), (4, 4)],
        ];
        self.rows.fill([0; 4]);
        let sizes = SIZES[usize::from(size & 7)];
        for (k, o) in self.list.iter_mut().enumerate() {
            let [x, y, tile, flags] = [oam[4 * k], oam[4 * k + 1], oam[4 * k + 2], oam[4 * k + 3]];
            let high = oam[512 + k / 4] >> (2 * (k & 3));
            let (width, height) = sizes[usize::from(high >> 1 & 1)];
            *o = Object {
                x: i16::from(x) - if high & 1 != 0 { 256 } else { 0 },
                y,
                width,
                height,
                tile,
                flags,
            };
            // fora da tela dos dois lados não gasta nada; -256 conta, como no console
            if i32::from(o.x) + 8 * i32::from(width) <= 0 && o.x != -256 {
                continue;
            }
            for row in 0..8 * height {
                let line = usize::from(y.wrapping_add(row));
                if let Some(r) = self.rows.get_mut(line) {
                    r[k / 32] |= 1 << (k % 32);
                }
            }
        }
    }
}

pub struct Ppu<'a> {
    pub vram: Ram<'a, u16, 0x8000>,
    pub cgram: [u16; 256],
    pub oam: [u8; 544],
    pub regs: Regs,
    objects: &'a mut Objects,
    /// a memória dos sprites ou o tamanho deles mudou desde a última linha
    objects_old: bool,
    pub screen: &'a mut Screen,
    /// as linhas à espera de um dos dois núcleos, e o pintor deste
    pub queue: &'a mut Queue,
    painter: &'a mut Painter,
    /// desenhar ou só emular (para pular quadros)
    pub drawing: bool,
    vblank: bool,

    // ---- portas
    vram_at: u16,
    vram_mode: u8,
    vram_latch: u16,
    cgram_at: u16,
    cgram_low: u8,
    oam_base: u16,
    oam_at: u16,
    oam_low: u8,
    /// $2103 bit 7: o primeiro sprite é o do endereço
    oam_first: bool,
    scroll_latch: u8,
    scroll_low: u8,
    m7_latch: u8,
    /// os contadores de ponto e linha travados, e qual metade sai na próxima leitura
    counters: [u16; 2],
    counter_high: [bool; 2],
    latched: bool,
    /// sprites ou pedaços demais numa linha, neste quadro
    pub overflow: u8,
    odd_frame: bool,
    /// o último byte lido de um registrador deste lado
    last: [u8; 2],
}

impl<'a> Ppu<'a> {
    pub fn new(
        vram: &'a mut [u16; 0x8000],
        objects: &'a mut Objects,
        queue: &'a mut Queue,
        painter: &'a mut Painter,
        screen: &'a mut Screen,
    ) -> Self {
        Ppu {
            vram: Ram::new(vram),
            cgram: [0; 256],
            oam: [0; 544],
            regs: Regs::OFF,
            objects,
            objects_old: true,
            screen,
            queue,
            painter,
            drawing: true,
            vblank: false,
            vram_at: 0,
            vram_mode: 0,
            vram_latch: 0,
            cgram_at: 0,
            cgram_low: 0,
            oam_base: 0,
            oam_at: 0,
            oam_low: 0,
            oam_first: false,
            scroll_latch: 0,
            scroll_low: 0,
            m7_latch: 0,
            counters: [0; 2],
            counter_high: [false; 2],
            latched: false,
            overflow: 0,
            odd_frame: false,
            last: [0; 2],
        }
    }

    pub fn reset(&mut self) {
        self.regs = Regs::OFF;
        self.vram_mode = 0;
        self.objects_old = true;
        self.vblank = false;
    }

    /// Linhas de imagem por quadro.
    pub fn height(&self) -> u32 {
        if self.regs.setini & 4 != 0 { 239 } else { 224 }
    }

    fn blank(&self) -> bool {
        self.vblank || self.regs.display & 0x80 != 0
    }

    pub fn start_frame(&mut self) {
        self.vblank = false;
        self.overflow = 0;
        self.queue.take_overflow();
        self.odd_frame = !self.odd_frame;
    }

    pub fn start_vblank(&mut self) {
        self.vblank = true;
        if self.regs.display & 0x80 == 0 {
            self.oam_at = self.oam_base << 1;
        }
    }

    /// Desenha a linha `v` do console; a primeira da imagem é a 1.
    pub fn draw_line(&mut self, v: u32) {
        if v == 0 || v > self.height() {
            return;
        }
        if self.objects_old {
            self.settle();
            self.objects_old = false;
            self.objects.build(&self.oam, self.regs.obj >> 5);
        }
        if !self.drawing {
            return;
        }
        let first = if self.oam_first {
            usize::from(self.oam_at >> 2 & 127)
        } else {
            0
        };
        if self.queue.shared {
            while self.queue.full() {
                self.help();
            }
            self.queue.post(&self.regs, v as usize, first, &self.cgram);
            return;
        }
        let source = Source {
            vram: self.vram.all(),
            cgram: &self.cgram,
            objects: self.objects,
            first,
        };
        self.overflow |= self
            .painter
            .draw(&self.regs, &source, v as usize, self.screen);
    }

    /// Desenha uma linha da fila, se há uma que já possa sair.
    #[inline(never)]
    pub fn help(&mut self) {
        // SAFETY: a memória de vídeo, os sprites e a imagem são deste console. Só ele muda os
        // dois primeiros, e antes disso espera a fila esvaziar (`settle`).
        let drew = unsafe {
            self.queue.paint(
                self.painter,
                self.vram.all(),
                &raw const *self.objects,
                &raw mut *self.screen,
            )
        };
        if !drew {
            core::hint::spin_loop();
        }
    }

    /// O mesmo que [`Ppu::help`], para o outro núcleo, com o pintor dele.
    ///
    /// # Safety
    /// `ppu` vale, e só o console mexe nele. Daqui só se leem os campos que não mudam enquanto há
    /// linha na fila, um a um, e nunca o `Ppu` inteiro, que o outro núcleo está usando.
    pub unsafe fn help_other(ppu: *const Ppu, painter: &mut Painter) -> bool {
        // SAFETY: garantido por quem chama.
        unsafe {
            let queue = &*(&raw const (*ppu).queue).cast::<*const Queue>().read();
            let vram = (*ppu).vram.all();
            let objects = (&raw const (*ppu).objects).cast::<*const Objects>().read();
            let screen = (&raw const (*ppu).screen).cast::<*mut Screen>().read();
            queue.paint(painter, vram, objects, screen)
        }
    }

    /// Espera as linhas da fila ficarem prontas, desenhando também. É preciso antes de mudar a
    /// memória de vídeo e os sprites, que elas ainda vão ler.
    #[inline(always)]
    pub fn settle(&mut self) {
        while self.queue.busy() {
            self.help();
        }
    }

    // ---- memória de vídeo

    /// O endereço de agora, com a troca de bits de $2115.
    fn vram_address(&self) -> usize {
        let a = self.vram_at;
        usize::from(match self.vram_mode >> 2 & 3 {
            0 => a,
            1 => a & 0xFF00 | a << 3 & 0x00F8 | a >> 5 & 7,
            2 => a & 0xFE00 | a << 3 & 0x01F8 | a >> 6 & 7,
            _ => a & 0xFC00 | a << 3 & 0x03F8 | a >> 7 & 7,
        }) & 0x7FFF
    }

    fn vram_step(&mut self) {
        let step = match self.vram_mode & 3 {
            0 => 1,
            1 => 32,
            _ => 128,
        };
        self.vram_at = self.vram_at.wrapping_add(step);
    }

    fn write_vram(&mut self, high: bool, v: u8) {
        // com a imagem saindo a escrita não chega na memória, mas o endereço anda
        if self.blank() {
            self.settle();
            let at = self.vram_address();
            let old = self.vram.get(at);
            self.vram.set(
                at,
                if high {
                    old & 0xFF | u16::from(v) << 8
                } else {
                    old & 0xFF00 | u16::from(v)
                },
            );
        }
        if high == (self.vram_mode & 0x80 != 0) {
            self.vram_step();
        }
    }

    /// O bloco de um DMA para $2118 e $2119, de palavra em palavra. `false`: não é o caso simples,
    /// e quem chama manda byte a byte.
    pub fn write_vram_words(&mut self, i: usize, bytes: &[u8]) -> bool {
        if i & 1 != 0 || bytes.len() & 1 != 0 || self.vram_mode & 0x8C != 0x80 || !self.blank() {
            return false;
        }
        self.settle();
        for w in bytes.as_chunks::<2>().0 {
            self.vram
                .set(usize::from(self.vram_at), u16::from_le_bytes([w[0], w[1]]));
            self.vram_step();
        }
        true
    }

    fn prefetch(&mut self) {
        self.vram_latch = self.vram.get(self.vram_address());
    }

    // ---- registradores

    #[inline(never)]
    pub fn write(&mut self, port: u8, v: u8) {
        let r = &mut self.regs;
        let low = |w: u16| w & 0xFF00 | u16::from(v);
        let high = |w: u16| w & 0xFF | u16::from(v) << 8;
        match port {
            0x00 => {
                if r.display & 0x80 != 0 && v & 0x80 == 0 && self.vblank {
                    self.oam_at = self.oam_base << 1;
                }
                r.display = v;
            }
            0x01 => {
                self.objects_old |= (r.obj ^ v) & 0xE0 != 0;
                r.obj = v;
            }
            0x02 => {
                self.oam_base = self.oam_base & 0x100 | u16::from(v);
                self.oam_at = self.oam_base << 1;
            }
            0x03 => {
                self.oam_base = self.oam_base & 0xFF | u16::from(v & 1) << 8;
                self.oam_at = self.oam_base << 1;
                self.oam_first = v & 0x80 != 0;
            }
            0x04 => self.write_oam(v),
            0x05 => r.mode = v,
            0x06 => r.mosaic = v,
            0x07..=0x0A => r.map[usize::from(port - 7)] = v,
            0x0B | 0x0C => {
                let k = usize::from(port - 0x0B) * 2;
                r.tiles[k] = u16::from(v & 7) << 12;
                r.tiles[k + 1] = u16::from(v >> 4 & 7) << 12;
            }
            0x0D..=0x14 => {
                let k = usize::from(port - 0x0D) / 2;
                if port == 0x0D {
                    r.m7[6] = signed13(u16::from(v) << 8 | u16::from(self.m7_latch));
                } else if port == 0x0E {
                    r.m7[7] = signed13(u16::from(v) << 8 | u16::from(self.m7_latch));
                }
                if port <= 0x0E {
                    self.m7_latch = v;
                }
                if port & 1 != 0 {
                    r.h_scroll[k] = (u16::from(v) << 8
                        | u16::from(self.scroll_latch & !7)
                        | u16::from(self.scroll_low & 7))
                        & 0x3FF;
                    self.scroll_low = v;
                } else {
                    r.v_scroll[k] = (u16::from(v) << 8 | u16::from(self.scroll_latch)) & 0x3FF;
                }
                self.scroll_latch = v;
            }
            0x15 => self.vram_mode = v,
            0x16 => {
                self.vram_at = low(self.vram_at);
                self.prefetch();
            }
            0x17 => {
                self.vram_at = high(self.vram_at);
                self.prefetch();
            }
            0x18 => self.write_vram(false, v),
            0x19 => self.write_vram(true, v),
            0x1A => r.m7_flags = v,
            0x1B..=0x20 => {
                let w = (u16::from(v) << 8 | u16::from(self.m7_latch)) as i16;
                let k = usize::from(port - 0x1B);
                r.m7[k] = if k >= 4 { signed13(w as u16) } else { w };
                self.m7_latch = v;
            }
            0x21 => self.cgram_at = u16::from(v) << 1,
            0x22 => {
                if self.cgram_at & 1 == 0 {
                    self.cgram_low = v;
                } else {
                    let at = usize::from(self.cgram_at >> 1 & 0xFF);
                    let c = u16::from_le_bytes([self.cgram_low, v & 0x7F]);
                    self.cgram[at] = c;
                    if !self.queue.set_color(at, c) {
                        self.settle();
                        self.queue.set_color(at, c);
                    }
                }
                self.cgram_at = self.cgram_at.wrapping_add(1);
            }
            0x23..=0x25 => r.windows[usize::from(port - 0x23)] = v,
            0x26..=0x29 => r.edges[usize::from(port - 0x26)] = v,
            0x2A | 0x2B => r.logic[usize::from(port - 0x2A)] = v,
            0x2C => r.main = v,
            0x2D => r.sub = v,
            0x2E => r.main_cut = v,
            0x2F => r.sub_cut = v,
            0x30 => r.math = v,
            0x31 => r.math_on = v,
            0x32 => {
                let level = u16::from(v & 31);
                for (bit, at) in [(0x20, 0), (0x40, 5), (0x80, 10)] {
                    if v & bit != 0 {
                        r.fixed = r.fixed & !(31 << at) | level << at;
                    }
                }
            }
            0x33 => r.setini = v,
            _ => {}
        }
    }

    fn write_oam(&mut self, v: u8) {
        let at = usize::from(self.oam_at & 0x3FF);
        if at & 1 == 0 {
            self.oam_low = v;
        }
        if at >= 512 {
            self.oam[512 + (at & 31)] = v;
            self.objects_old = true;
        } else if at & 1 != 0 {
            self.oam[at - 1] = self.oam_low;
            self.oam[at] = v;
            self.objects_old = true;
        }
        self.oam_at = self.oam_at + 1 & 0x3FF;
    }

    /// Trava os contadores de ponto e linha ($2137, ou a porta $4201).
    pub fn latch_counters(&mut self, line: u32, clk: u32) {
        self.counters = [(clk / 4) as u16, line as u16];
        self.latched = true;
    }

    #[inline(never)]
    pub fn read(&mut self, port: u8, line: u32, clk: u32) -> u8 {
        let v = match port {
            0x34..=0x36 => {
                let product = i32::from(self.regs.m7[0]) * i32::from(self.regs.m7[1] >> 8);
                (product >> (8 * (port - 0x34))) as u8
            }
            0x37 => {
                self.latch_counters(line, clk);
                return 0x21;
            }
            0x38 => {
                let at = usize::from(self.oam_at & 0x3FF);
                self.oam_at = self.oam_at + 1 & 0x3FF;
                self.oam[if at >= 512 { 512 + (at & 31) } else { at }]
            }
            0x39 | 0x3A => {
                let high = port == 0x3A;
                let v = (self.vram_latch >> if high { 8 } else { 0 }) as u8;
                if high == (self.vram_mode & 0x80 != 0) {
                    self.prefetch();
                    self.vram_step();
                }
                v
            }
            0x3B => {
                let c = self.cgram[usize::from(self.cgram_at >> 1 & 0xFF)].to_le_bytes();
                let odd = self.cgram_at & 1;
                self.cgram_at = self.cgram_at.wrapping_add(1);
                if odd != 0 {
                    c[1] | self.last[1] & 0x80
                } else {
                    c[0]
                }
            }
            0x3C | 0x3D => {
                let k = usize::from(port - 0x3C);
                let high = self.counter_high[k];
                self.counter_high[k] = !high;
                if high {
                    (self.counters[k] >> 8) as u8 & 1 | self.last[1] & 0xFE
                } else {
                    self.counters[k] as u8
                }
            }
            // versões dos dois chips de vídeo: 1 e 3, 60 Hz
            0x3E => {
                self.overflow |= self.queue.take_overflow();
                self.overflow | self.last[0] & 0x10 | 1
            }
            0x3F => {
                self.counter_high = [false; 2];
                let latched = core::mem::take(&mut self.latched);
                u8::from(self.odd_frame) << 7 | u8::from(latched) << 6 | self.last[1] & 0x20 | 3
            }
            _ => return self.last[0],
        };
        let side = usize::from(matches!(port, 0x3B | 0x3C | 0x3D | 0x3F));
        self.last[side] = v;
        v
    }
}

/// Um número de 13 bits com sinal.
fn signed13(v: u16) -> i16 {
    (v << 3) as i16 >> 3
}
