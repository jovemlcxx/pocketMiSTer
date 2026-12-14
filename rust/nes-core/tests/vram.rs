//! Programas sorteados que montam a tela pelos registradores da PPU, com a renderização ligada e
//! desligada. Os acessos fora do desenho vão por um atalho que deixa a PPU atrasada
//! (`Board::late_plan`), e o console tem que seguir igual ao de referência, que não tem atalhos.

use nes_core::{Nes, Ppu};

const ORG: u16 = 0xC000;

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
        self.0 >> 16
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
    fn pick(&mut self, from: &[u8]) -> u8 {
        from[self.next() as usize % from.len()]
    }
}

struct Asm(Vec<u8>);
impl Asm {
    fn here(&self) -> u16 {
        ORG + self.0.len() as u16
    }
    fn put(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
    /// LDA #v; STA addr
    fn store(&mut self, addr: u16, v: u8) {
        self.put(&[0xA9, v, 0x8D, addr as u8, (addr >> 8) as u8]);
    }
    /// LDX #n; corpo; DEX; BNE corpo
    fn times(&mut self, n: u8, body: &[u8]) {
        self.put(&[0xA2, n]);
        self.put(body);
        self.put(&[0xCA, 0xD0, (-3 - body.len() as i8) as u8]);
    }
}

/// Uma operação sorteada do programa.
fn operation(a: &mut Asm, rng: &mut Rng, mapper: u8) {
    match rng.next() % 28 {
        0 => a.store(0x2000, rng.byte() & 0xBF), // NMI, tabelas, tamanho dos sprites e o passo de 32
        1 => {
            let mask = rng.pick(&[0, 0, 0, 1, 0x06, 0xE0, 0x1E, 0x08, 0x10]);
            a.store(0x2001, mask);
        }
        2..6 => {
            // perto das divisas: tabela de padrões, espelho de $3000 e paleta
            let hi = rng.pick(&[0x0F, 0x1F, 0x2F, 0x3E, 0x3F, 0x20, 0x24, 0x10, 0x00]);
            let lo = rng.byte();
            a.store(0x2006, hi);
            a.store(0x2006, lo);
        }
        6..10 => a.times(rng.byte(), &[0x8A, 0x8D, 0x07, 0x20]), // TXA; STA $2007
        10 | 11 => a.times(rng.byte(), &[0xAD, 0x07, 0x20, 0x9D, 0x00, 0x03]), // LDA $2007; STA $0300,X
        12 => a.put(&[0xEE, 0x07, 0x20]), // INC $2007: uma leitura e duas escritas em ciclos seguidos
        13 => a.put(&[0x2C, 0x02, 0x20]), // BIT $2002
        // LDX #$10; LDA $20F7,X: a leitura fantasma e a de verdade em $2007, em ciclos seguidos
        20 => a.put(&[0xA2, 0x10, 0xBD, 0xF7, 0x20, 0x8D, rng.byte(), 0x05]),
        14 | 15 => a.times(rng.byte(), &[0xEA]), // espera
        21 | 22 => {
            // sprites, um byte de cada vez
            a.store(0x2003, rng.byte());
            a.store(0x2004, rng.byte());
            a.store(0x2004, rng.byte());
        }
        23 => {
            // espera o vblank sem NMI, ou o fim do sprite 0, em laço: BIT $2002; BPL ou BVS
            a.store(0x2000, rng.byte() & 0x3F);
            a.put(&[0x2C, 0x02, 0x20, rng.pick(&[0x10, 0x70]), 0xFB]);
            a.store(0x2000, rng.byte() & 0xBF | 0x80);
        }
        24 => {
            // espera o console esquentar: STA $2000; STA $2001; LDA $2002, muitas vezes
            let body = [0x8D, 0x00, 0x20, 0x8D, 0x01, 0x20, 0xAD, 0x02, 0x20];
            a.put(&[0xA9, 0x00]);
            a.times(rng.byte(), &body);
            a.store(0x2000, rng.byte() & 0xBF | 0x80);
        }
        27 => {
            // uma escrita só em $2005, e ler $2002 volta a ordem das duas
            a.store(0x2005, rng.byte());
            a.put(&[0x2C, 0x02, 0x20]);
        }
        25 | 26 => {
            // o NMI costuma mandar as cores: 32 escritas na paleta
            a.store(0x2006, 0x3F);
            a.store(0x2006, rng.byte() & 0x1F);
            a.times(32, &[0x8A, 0x8D, 0x07, 0x20]);
        }
        16 => a.store(0x4014, 3),
        17 => {
            a.store(0x2005, rng.byte());
            a.store(0x2005, rng.byte());
        }
        18 => {
            // o barramento interno da PPU, pela leitura de um registrador só de escrita
            a.put(&[0xAD, 0x00, 0x20, 0x8D, rng.byte(), 0x04]);
        }
        _ if mapper == 4 => {
            a.store(0x8000, rng.byte() & 0xBF); // PRG parada no lugar; a CHR pode trocar de metade
            a.store(0x8001, rng.byte());
            a.store(0xC000, rng.byte() & 0x1F);
            a.store(0xE001, 0);
            a.put(&[rng.pick(&[0x58, 0x78])]); // CLI ou SEI
        }
        _ if mapper == 5 => {
            // bancos dos sprites e do fundo (o tamanho dos sprites diz quem usa quais) e a IRQ
            a.store(0x5120 + (rng.next() % 12) as u16, rng.byte());
            a.store(0x5120 + (rng.next() % 12) as u16, rng.byte());
            a.store(0x5203, rng.byte());
            a.store(0x5204, 0x80);
            a.put(&[rng.pick(&[0x58, 0x78])]); // CLI ou SEI
        }
        _ => a.store(0x8000, rng.byte()),
    }
}

fn rom(seed: u32, mapper: u8, chr_rom: bool) -> Vec<u8> {
    let mut rng = Rng(seed);
    let mut a = Asm(Vec::new());
    a.put(&[0x78, 0xD8, 0xA2, 0xFF, 0x9A]); // SEI; CLD; LDX #$FF; TXS
    a.store(0x4017, 0x40);
    let start = a.here();
    while a.0.len() < 0x3E00 {
        operation(&mut a, &mut rng, mapper);
    }
    a.put(&[0x4C, start as u8, (start >> 8) as u8]);
    let nmi = a.here();
    a.put(&[0x48, 0x8A, 0x48, 0xE6, 0x10]); // PHA; TXA; PHA; INC $10
    a.put(&[0x2C, 0x02, 0x20]);
    a.store(0x2006, 0x20);
    a.store(0x2006, 0x40);
    a.times(20, &[0x8D, 0x07, 0x20]);
    a.put(&[0x68, 0xAA, 0x68, 0x40]); // PLA; TAX; PLA; RTI
    let irq = a.here();
    // PHA; INC $11; LDA $5204; STA $E000; PLA; RTI
    a.put(&[
        0x48, 0xE6, 0x11, 0xAD, 0x04, 0x52, 0x8D, 0x00, 0xE0, 0x68, 0x40,
    ]);
    // o MMC5 liga só com os últimos 8 KB à vista, e o programa tem 16
    let reset = a.here();
    a.store(0x5101, 3);
    a.store(0x5116, 0x82);
    a.put(&[0x4C, ORG as u8, (ORG >> 8) as u8]);

    let mut prg = a.0;
    prg.resize(0x4000, 0xEA);
    for (at, to) in [0x3FFA, 0x3FFC, 0x3FFE].into_iter().zip([nmi, reset, irq]) {
        prg[at] = to as u8;
        prg[at + 1] = (to >> 8) as u8;
    }
    let mut rom = vec![0u8; 16];
    rom[..8].copy_from_slice(&[b'N', b'E', b'S', 0x1A, 2, u8::from(chr_rom), mapper << 4, 0]);
    rom.resize(16 + 0x4000, 0xEA);
    rom.extend_from_slice(&prg);
    if chr_rom {
        rom.extend((0..0x2000).map(|_| rng.byte()));
    }
    rom
}

/// O que os registradores guardam, e que só aparece na tela mais tarde.
fn registers(p: &Ppu) -> [u32; 9] {
    let [ctrl, mask, status, fine_x, w, oam_addr, bus] = [
        p.ctrl,
        p.mask,
        p.status,
        p.fine_x,
        u8::from(p.w),
        p.oam_addr,
        p.io_db,
    ];
    [
        ctrl.into(),
        mask.into(),
        status.into(),
        fine_x.into(),
        w.into(),
        oam_addr.into(),
        bus.into(),
        p.v.into(),
        p.t.into(),
    ]
}

#[test]
fn vram_runs_match_reference() {
    let boards = [
        (0, false),
        (0, true),
        (4, false),
        (4, true),
        (5, true),
        (9, true),
    ];
    for (mapper, chr_rom) in boards {
        for seed in 1..=8 {
            let rom = rom(seed, mapper, chr_rom);
            let mut fast = Box::new(Nes::<false>::new(&rom).expect("o cartucho carrega"));
            let mut slow = Box::new(Nes::<true>::new(&rom).expect("o cartucho carrega"));
            for frame in 0..150 {
                fast.run_frame();
                slow.run_frame();
                let at = format!("mapper {mapper}, semente {seed}, quadro {frame}");
                let (a, b) = (&fast.bus, &slow.bus);
                assert_eq!(fast.cpu.cycles, slow.cpu.cycles, "{at}: ciclos");
                assert_eq!(fast.cpu.pc, slow.cpu.pc, "{at}: PC");
                assert_eq!(registers(&a.ppu), registers(&b.ppu), "{at}: registradores");
                assert_eq!(a.ppu.latch, b.ppu.latch, "{at}: travas do MMC2");
                assert_eq!(a.ppu.oam, b.ppu.oam, "{at}: sprites");
                assert!(a.ram == b.ram, "{at}: RAM");
                assert!(a.ppu.vram == b.ppu.vram, "{at}: memória de vídeo");
                assert_eq!(a.ppu.palette, b.ppu.palette, "{at}: paleta");
                assert!(a.ppu.fb == b.ppu.fb, "{at}: imagem");
            }
            assert!(
                fast.bus.ram[0x10] > 5,
                "mapper {mapper}, semente {seed}: o programa travou"
            );
        }
    }
}

/// As condições do atalho que programa sorteado quase nunca alcança: o ponto em que a PPU larga o
/// endereço do desenho e põe `v` no barramento, e o barramento interno ainda por renovar no quadro.
#[test]
fn late_accesses_wait_for_the_end_of_drawing_and_a_fresh_bus() {
    let mut p = Box::new(Ppu::new(&[]));
    let go_to = |p: &mut Ppu, at: (i16, u16)| {
        while (p.scanline, p.dot) != at {
            p.run(1);
        }
    };
    p.write_reg(0x2003, 0);
    go_to(&mut p, (240, 0));
    assert_eq!(p.late_room(), 0, "o endereço do desenho ainda está lá");
    go_to(&mut p, (240, 1));
    assert!(p.late_room() > 0);
    go_to(&mut p, (0, 1));
    assert_eq!(p.late_room(), 0, "barramento do quadro passado");
    p.read_reg(0x2002);
    assert_eq!(p.late_room(), 0, "$2002 só renova os três bits de cima");
    p.write_reg(0x2003, 0);
    assert!(p.late_room() > 0);
}
