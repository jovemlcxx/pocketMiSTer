//! A PPU rápida (`run`) contra a referência ponto a ponto (`step`): as duas recebem a mesma
//! sequência aleatória de operações (registradores, bancos de CHR, espelhamento, avanço de
//! pontos, previsão de eventos) e o estado tem que ser igual depois de cada uma, com a imagem
//! e a VRAM a cada 32. Substitui o diferencial contra a PPU em C (que saiu no lift).
//!
//! As sementes ligam também o que cada cartucho pede à PPU: a contagem de A12 (bit 1), as travas
//! do MMC2/MMC4 (bit 2) e a contagem de linhas do MMC5 (bit 3); o bit 0 troca a CHR-ROM por RAM.

use nes_core::Ppu;
use nes_core::ppu::NAMES;

const OPERATIONS: u32 = 30_000;

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
        self.0 >> 16
    }
}

fn fnv(b: &[u8]) -> u32 {
    b.iter().fold(2_166_136_261u32, |h, &x| {
        (h ^ u32::from(x)).wrapping_mul(16_777_619)
    })
}

fn state(p: &Ppu) -> [u32; 20] {
    [
        p.scanline as u32,
        u32::from(p.dot),
        u32::from(p.v),
        u32::from(p.t),
        u32::from(p.fine_x),
        u32::from(p.w),
        u32::from(p.status),
        u32::from(p.nmi_out),
        u32::from(p.a12),
        p.a12_rises,
        p.dots,
        u32::from(p.frame_done),
        u32::from(p.read_buf),
        u32::from(p.io_db),
        u32::from(p.oam_addr),
        p.frame,
        p.a12_low_since,
        u32::from_le_bytes([p.latch[0], p.latch[1], u8::from(p.line_hit), 0]),
        u32::from(p.line_count),
        p.chr[0] ^ p.chr[4] << 8,
    ]
}

fn new_ppu<'a>(rng: &mut Rng, seed: u32, chr: &'a [u8]) -> Box<Ppu<'a>> {
    let ram = seed & 1 != 0;
    let mut p = Box::new(Ppu::new(if ram { &[] } else { chr }));
    if ram {
        p.vram[..0x8000].copy_from_slice(&chr[..0x8000]);
    }
    for x in p.vram[usize::from(NAMES)..].iter_mut() {
        // os tiles $FC a $FF, que mexem nas travas do MMC2, aparecem bastante
        *x = rng.next() as u8;
        if rng.next().is_multiple_of(4) {
            *x |= 0xFC;
        }
    }
    for x in p.palette.iter_mut() {
        *x = (rng.next() & 0x3F) as u8;
    }
    for x in p.oam.iter_mut() {
        *x = rng.next() as u8;
    }
    p.power();
    p.chr_writable = ram;
    p.a12_hook = seed & 2 != 0;
    p.latch_hook = seed & 4 != 0;
    p.latch_narrow = seed & 16 != 0;
    for (i, bank) in p.latch_chr.as_flattened_mut().iter_mut().enumerate() {
        *bank = 0x1000 * (i as u32 + 2);
    }
    p.line_hook = seed & 10 == 8; // nenhum cartucho conta as duas coisas
    p.fill_table = p.line_hook;
    p
}

/// O cartucho não conta nada, ou a previsão `n` não pode passar da subida de A12 número `need`:
/// a referência anda os `n` pontos e o último tem que ser, no mais tardar, o dela.
fn step_to_event(a: &mut Ppu, n: u32, need: u32, what: &str) {
    let rises = a.a12_rises;
    for _ in 1..n {
        a.step();
    }
    if a.a12_hook && need != 0 {
        assert!(a.a12_rises - rises < need, "{what}: A12 previsto tarde");
    }
    if a.line_hook && need != 0 {
        assert!(!a.line_hit, "{what}: linha prevista tarde");
    }
    a.step();
}

#[test]
fn fast_ppu_matches_reference() {
    for seed in [0u32, 1, 2, 3, 4, 5, 6, 7, 8, 9, 20, 22, 1234, 99_996] {
        let ram = seed & 1 != 0;
        let mut rng = Rng(seed);
        let chr: Vec<u8> = (0..0x20000).map(|_| rng.next() as u8).collect();
        let pages = if ram { 32 } else { 128 };
        // as duas PPUs começam iguais (mesmo gerador a partir do mesmo ponto)
        let mut ra = Rng(seed ^ 0x5555);
        let mut rb = Rng(seed ^ 0x5555);
        let mut a = new_ppu(&mut ra, seed, &chr);
        let mut b = new_ppu(&mut rb, seed, &chr);
        for slot in 0..8 {
            let o = (rng.next() % pages) * 0x400;
            a.set_chr(slot, o);
            b.set_chr(slot, o);
        }
        // pontos que a PPU rápida deixou para depois numa leitura de $2002
        let mut pending = 0u32;
        for k in 0..OPERATIONS {
            let r = rng.next() % 100;
            if (50..57).contains(&r) {
                // leitura de $2002 como o sistema faz: a rápida pode deixar pontos para depois
                // (inclusive de uma leitura para a outra), mas o que a leitura devolve tem que
                // ser igual; o estado é comparado quando ela fica em dia, na próxima operação
                let n = 1 + rng.next() % if r < 54 { 40 } else { 300 };
                for _ in 0..n {
                    a.step();
                }
                let total = pending + n;
                let ran = b.run_for_status(total);
                pending = total - ran;
                assert_eq!(
                    a.read_reg(2),
                    b.read_reg(2),
                    "semente {seed}, op {k}: $2002 com {pending} pontos adiados"
                );
                continue;
            }
            b.run(pending);
            pending = 0;
            if r < 50 {
                // avanços grandes e avanços de poucos pontos, como entre dois acessos do CPU
                let n = 1 + rng.next() % if r < 30 { 700 } else { 24 };
                for _ in 0..n {
                    a.step();
                }
                b.run(n);
            } else if r < 65 {
                let addr = (rng.next() & 7) as u16;
                let mut v = rng.next() as u8;
                if addr == 1 && !rng.next().is_multiple_of(4) {
                    v = 0x1E | (v & 0xE1); // quase sempre renderizando
                }
                a.write_reg(addr, v);
                b.write_reg(addr, v);
            } else if r < 75 {
                let addr = (rng.next() & 7) as u16;
                assert_eq!(
                    a.read_reg(addr),
                    b.read_reg(addr),
                    "semente {seed}, op {k}: leitura de ${:04X}",
                    0x2000 + addr
                );
            } else if r < 80 {
                let slot = (rng.next() & 7) as usize;
                let o = (rng.next() % pages) * 0x400;
                a.set_chr(slot, o);
                b.set_chr(slot, o);
            } else if r < 83 {
                let i = (rng.next() & 3) as usize;
                // as quatro do console e do MMC5, ou (GTROM) uma na RAM dos padrões
                let o = match rng.next() % 5 {
                    4 => 0x4000 + (rng.next() & 15) as u16 * 0x400,
                    t => NAMES + t as u16 * 0x400,
                };
                a.nt[i] = o;
                b.nt[i] = o;
            } else if r < 85 {
                for p in [&mut a, &mut b] {
                    p.frame_done = false;
                    p.line_hit = false;
                    p.line_target = (k % 200) as u16;
                    p.event_valid = false;
                }
            } else {
                // como o sistema: anda até o próximo evento previsto
                let need = rng.next() % 12;
                b.irq_need = need;
                b.event_valid = false;
                a.line_hit = false;
                b.line_hit = false;
                let n = b.dots_to_event(262 * 341);
                step_to_event(&mut a, n, need, &format!("semente {seed}, op {k}"));
                b.run(n);
            }
            assert_eq!(state(&a), state(&b), "semente {seed}, op {k}");
            if k & 31 == 31 {
                b.settle();
                for (y, (ra, rb)) in a.fb.iter().zip(&b.fb).enumerate() {
                    if let Some(x) = (0..256).find(|&x| ra[x] != rb[x]) {
                        panic!(
                            "semente {seed}, op {k}: linha {y} a partir da coluna {x}:\n{:02x?}\n{:02x?}",
                            &ra[x..],
                            &rb[x..]
                        );
                    }
                }
                assert_eq!(fnv(&a.vram), fnv(&b.vram), "semente {seed}, op {k}: VRAM");
            }
        }
    }
}

/// Escrever sprites por $2004 com a tela ligada muda só parte do índice de sprites por linha, e o
/// resultado tem que ser o de refazê-lo inteiro. As duas PPUs dos outros testes usam o mesmo
/// índice, e não veriam o erro.
#[test]
fn sprite_index_follows_single_writes() {
    let mut rng = Rng(7);
    let chr: Vec<u8> = (0..0x2000).map(|_| rng.next() as u8).collect();
    let [mut a, mut b] = [9, 9].map(|seed| new_ppu(&mut Rng(seed), 0, &chr));
    for p in [&mut a, &mut b] {
        (0..8).for_each(|k| p.set_chr(k, k as u32 * 0x400));
        p.write_reg(0x2001, 0x1E);
    }
    for round in 0..600 {
        let size = rng.next() as u8 & 0x20;
        for _ in 0..rng.next() % 24 {
            let (at, v) = (rng.next() as u8, rng.next() as u8);
            for p in [&mut a, &mut b] {
                p.write_reg(0x2003, at);
                p.write_reg(0x2004, v);
            }
        }
        b.oam_changed(); // este refaz tudo
        for p in [&mut a, &mut b] {
            if round % 8 == 0 {
                p.write_reg(0x2000, size);
            }
            p.run(3000);
        }
        assert_eq!(state(&a), state(&b), "rodada {round}");
        for p in [&mut a, &mut b] {
            p.settle();
        }
        assert!(a.fb == b.fb, "rodada {round}: imagem");
    }
}

/// Com a tela parada, a previsão cai bem na subida pedida: é o que deixa a PPU andar muitas
/// linhas de uma vez entre duas IRQs do MMC3.
#[test]
fn a12_prediction_is_exact() {
    let chr = [0u8; 0x2000];
    let mut rng = Rng(77);
    for ctrl in [0x08u8, 0x10, 0x20, 0x30, 0x18, 0x00] {
        for need in [1u32, 2, 3, 7, 30, 100, 200] {
            let mut p = Box::new(Ppu::new(&chr));
            p.a12_hook = true;
            for x in p.oam.iter_mut() {
                *x = rng.next() as u8;
            }
            p.write_reg(0x2001, 0x18);
            p.write_reg(0x2000, ctrl);
            // um quadro inteiro de aquecimento e mais um pedaço
            p.run(262 * 341 + 341 * 5 + rng.next() % 341);
            p.take_a12_rises();
            p.irq_need = need;
            let mut left = need;
            let mut syncs = 0;
            while left != 0 && p.scanline < 240 {
                p.irq_need = left;
                p.event_valid = false;
                let n = p.dots_to_event(262 * 341);
                let (mut early, mut q) = (0, n);
                while q > 1 {
                    p.step();
                    early += p.take_a12_rises();
                    q -= 1;
                }
                assert!(
                    early < left,
                    "ctrl {ctrl:02X}, {need} subidas: prevista tarde"
                );
                p.step();
                left -= early + p.take_a12_rises();
                syncs += 1;
            }
            // de 32 em 32 linhas no pior caso (sprites 8x16), e mais a do fim do desenho
            assert!(
                syncs <= 10,
                "ctrl {ctrl:02X}, {need} subidas: {syncs} paradas"
            );
        }
    }
}
