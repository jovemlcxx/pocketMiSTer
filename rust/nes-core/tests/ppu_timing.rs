//! Em que ponto cada escrita na PPU passa a valer. São os atrasos medidos no Visual 2C02 e usados
//! pelo Mesen2; jogos que trocam de tabela ou de rolagem no meio da linha dependem deles. Cada
//! caso roda ponto a ponto (`step`) e pelos atalhos (`run`).

use nes_core::Ppu;
use nes_core::ppu::NAMES;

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

/// Com $2003 em 8 ou mais quando o desenho começa, os 8 bytes daquele trecho da OAM vão para cima
/// dos dois primeiros sprites. Com a tela desligada, ou $2003 abaixo de 8, nada muda.
#[test]
fn oam_address_left_high_overwrites_the_first_two_sprites() {
    for fast in [false, true] {
        for (addr, mask, from) in [(0x45u8, 0x18, 0x40), (0x45, 0x00, 0), (0x07, 0x18, 0)] {
            let mut p = Box::new(Ppu::new(&[]));
            (0..=255u8).for_each(|k| p.write_reg(0x2004, k));
            go_to(&mut p, 250, 0, fast);
            p.write_reg(0x2001, mask);
            p.write_reg(0x2003, addr);
            go_to(&mut p, 261, 10, fast);
            let first: Vec<u8> = (from..from + 8).collect();
            assert_eq!(p.oam[..8], first, "$2003 = {addr:02X}, atalhos: {fast}");
            assert!((8..=255).all(|k| p.oam[k] == k as u8));
        }
    }
}

/// Uma escrita em $2007 leva 6 pontos: o dado chega à memória no 5º, e o endereço anda no 6º. Com
/// a tela desligada e o endereço na paleta, a cor escrita aparece por um ponto só.
#[test]
fn palette_write_with_the_screen_off_shows_for_one_dot() {
    for fast in [false, true] {
        let mut p = Box::new(Ppu::new(&[]));
        p.palette[5] = 0x11;
        p.palette[6] = 0x22;
        go_to(&mut p, 10, 100, fast);
        p.v = 0x3F05;
        p.write_reg(0x2007, 0x30);
        go_to(&mut p, 11, 0, fast);
        // o ponto 100 pinta a coluna 99
        assert_eq!(p.fb[10][103..107], [0x11, 0x30, 0x22, 0x22], "{fast}");
    }
}

/// Quem espera o sprite 0 apagar lendo $2002 o vê apagado um ponto antes do vblank, e a conta de
/// [`Ppu::status_room`], que o núcleo usa para pular voltas dessa espera, para bem ali.
#[test]
fn sprite_flags_clear_one_dot_before_vblank() {
    for fast in [false, true] {
        let mut p = Box::new(Ppu::new(&[]));
        go_to(&mut p, 250, 0, fast);
        p.status = 0x60;
        p.read_reg(0x2002);
        let room = p.status_room();
        go_to(&mut p, 261, 0, fast);
        p.status |= 0x80;
        assert_eq!(room, 11 * 341, "atalhos: {fast}");
        for left in [0x80, 0x00] {
            advance(&mut p, 1, fast);
            assert_eq!(p.status, left, "ponto {}, atalhos: {fast}", p.dot - 1);
        }
    }
}

/// Com a tela sendo desenhada, a escrita em $2007 vai para o endereço que a PPU está buscando, e
/// grava a parte baixa dele, não o valor. Os casos foram lidos no Mesen2 rodando o Ninja Gaiden II,
/// que monta a tela de título assim: ponto em que o dado chega, `v` e endereço gravado.
#[test]
fn write_while_drawing_lands_on_the_address_being_fetched() {
    let cases = [
        (35, 0x3169, 0x23D2),  // atributo do tile
        (227, 0x7565, 0x23D1), // idem, com `v` andando no meio do caminho
        (275, 0x1182, 0x2182), // busca de sprite: as duas leituras sem uso são de nomes
        (276, 0x6143, 0x2143),
        (324, 0x7144, 0x23D1), // atributo do primeiro tile da linha seguinte
        (31, 0x0169, 0x000C),  // padrão alto do tile 0, na linha 4 dele (a 20 da tela)
    ];
    for fast in [false, true] {
        for (dot, v, addr) in cases {
            let mut p = Box::new(Ppu::new(&[]));
            p.chr_writable = true;
            p.write_reg(0x2001, 0x08);
            go_to(&mut p, 20, dot - 4, fast);
            p.v = v;
            p.write_reg(0x2007, 0x55);
            advance(&mut p, 5, fast);
            let table = if addr < 0x2000 { 0 } else { usize::from(NAMES) };
            let at = table + (addr & 0x3FF);
            let written: Vec<_> = (0..p.vram.len()).filter(|&k| p.vram[k] != 0).collect();
            assert_eq!(written, [at], "ponto {dot}, atalhos: {fast}");
            assert_eq!(p.vram[at], addr as u8, "ponto {dot}, atalhos: {fast}");
        }
    }
}

/// A flag de sprites demais liga no ponto em que o chip acha o 9º sprite, 2 pontos por sprite fora
/// da linha e 8 por sprite dentro. Depois do 8º ele lê a OAM na diagonal (Y, tile, atributo, X), e
/// erra para os dois lados (NESdev Wiki, "PPU sprite evaluation").
#[test]
fn sprite_overflow_flag_follows_the_diagonal_scan() {
    const OFF: [u8; 4] = [0xFF; 4];
    const ON: [u8; 4] = [10, 0xFF, 0xFF, 0xFF]; // cobre as linhas 10 a 17
    const TILE_12: [u8; 4] = [0xFF, 12, 0xFF, 0xFF];
    type Case<'a> = (&'a [[u8; 4]], Option<(i16, u16)>); // depois dos 8, e onde a flag liga
    let cases: [Case; 5] = [
        (&[ON], Some((10, 130))),                     // 9 seguidos
        (&[OFF, TILE_12], Some((12, 132))),           // só 8 na linha, e o tile 12 passa por um Y
        (&[OFF, ON], None),                           // 9 na linha, mas o 9º é lido pelo tile
        (&[OFF, OFF, OFF, OFF, ON], Some((10, 138))), // a diagonal volta ao Y a cada 4
        (&[], None),
    ];
    for fast in [false, true] {
        for (rest, expected) in cases {
            let mut p = Box::new(Ppu::new(&[]));
            let sprites = [ON; 8].iter().chain(rest).copied();
            let bytes: Vec<u8> = sprites.flatten().collect();
            (0..256).for_each(|k| p.write_reg(0x2004, *bytes.get(k).unwrap_or(&0xFF)));
            p.write_reg(0x2001, 0x18);
            go_to(&mut p, 0, 0, fast);
            let mut found = None;
            while p.scanline < 240 {
                let at = (p.scanline, p.dot);
                advance(&mut p, 1, fast);
                if p.status & 0x20 != 0 {
                    found = Some(at);
                    break;
                }
            }
            assert_eq!(found, expected, "{rest:02X?}, atalhos: {fast}");
        }
    }
}
