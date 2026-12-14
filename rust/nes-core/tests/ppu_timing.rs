//! Em que ponto cada escrita na PPU passa a valer. São os atrasos medidos no Visual 2C02 e usados
//! pelo Mesen2; jogos que trocam de tabela ou de rolagem no meio da linha dependem deles. Cada
//! caso roda ponto a ponto (`step`) e pelos atalhos (`run`).

use nes_core::Ppu;

fn advance(p: &mut Ppu, dots: u32, fast: bool) {
    if fast {
        p.run(dots);
    } else {
        (0..dots).for_each(|_| p.step());
    }
}

/// Anda até o ponto `dot` da linha `line` ser o próximo.
fn go_to(p: &mut Ppu, line: i16, dot: u16, fast: bool) {
    while (p.scanline, p.dot) != (line, dot) {
        advance(p, 1, fast);
    }
}

#[test]
fn second_2006_write_reaches_v_three_dots_later() {
    for fast in [false, true] {
        let mut p = Box::new(Ppu::new(&[]));
        p.write_reg(0x2006, 0x21);
        p.write_reg(0x2006, 0x08);
        advance(&mut p, 2, fast);
        assert_eq!(p.v, 0, "cedo demais (atalhos: {fast})");
        advance(&mut p, 1, fast);
        assert_eq!(p.v, 0x2108, "atalhos: {fast}");
    }
}

/// O endereço do padrão é montado na busca do nome: trocar a tabela de fundo em $2000 entre ela e
/// as buscas do padrão só vale para o tile seguinte.
#[test]
fn background_table_is_taken_at_the_name_fetch() {
    const BACK: u8 = 0x0F;
    const FULL: u8 = 0x30;
    // a tabela $0000 é toda transparente, e a $1000 toda da cor 3
    let chr: Vec<u8> = (0..0x2000)
        .map(|a| if a < 0x1000 { 0 } else { 0xFF })
        .collect();
    for fast in [false, true] {
        // o tile 12 da linha é buscado nos pontos 81 a 88, e o nome dele no 81
        for (dot, first_full) in [(81, 12), (82, 13)] {
            let mut p = Box::new(Ppu::new(&chr));
            (0..8).for_each(|k| p.set_chr(k, k as u32 * 0x400));
            p.palette[0] = BACK;
            p.palette[3] = FULL;
            p.write_reg(0x2001, 0x08);
            go_to(&mut p, 10, dot, fast);
            p.write_reg(0x2000, 0x10);
            go_to(&mut p, 11, 0, fast);
            p.settle();
            let line = &p.fb[10];
            let edge = first_full * 8;
            assert!(line[8..edge].iter().all(|&c| c == BACK), "ponto {dot}");
            assert!(line[edge..].iter().all(|&c| c == FULL), "ponto {dot}");
        }
    }
}

/// $2001 vale em duas etapas: a busca liga um ponto depois da escrita, e a rolagem mais um. Quem
/// liga a tela no ponto 255 ainda perde a descida de linha do 256.
#[test]
fn rendering_starts_scrolling_one_dot_after_fetching() {
    for fast in [false, true] {
        for (dot, fine_y) in [(254, 1), (255, 0)] {
            let mut p = Box::new(Ppu::new(&[0; 0x2000]));
            go_to(&mut p, 10, dot, fast);
            p.write_reg(0x2001, 0x08);
            go_to(&mut p, 10, 300, fast);
            assert_eq!(p.v >> 12, fine_y, "ponto {dot}, atalhos: {fast}");
        }
    }
}
