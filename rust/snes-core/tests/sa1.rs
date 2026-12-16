//! Os dois processadores de um cartucho com SA-1 conversando.

use snes_core::bus::PAGES;
use snes_core::line::Screen;
use snes_core::{Memory, Parts, Snes};

#[repr(align(8192))]
struct Pages<const N: usize>([u8; N]);

/// O que o SNES roda, em $8000: liga o chip e espera um quadro.
#[rustfmt::skip]
const START: &[u8] = &[
    0x9C, 0x03, 0x22,             // o chip começa em $9000
    0xA9, 0x90, 0x8D, 0x04, 0x22,
    0x9C, 0x00, 0x22,
    0xAD, 0x10, 0x42, 0x10, 0xFB, // espera um quadro: o chip já dorme
];

/// Depois de falar com o chip: DMA de $400000 para $7E1000.
#[rustfmt::skip]
const COPY: &[u8] = &[
    0x9C, 0x00, 0x43,
    0xA9, 0x80, 0x8D, 0x01, 0x43,
    0x9C, 0x02, 0x43,
    0x9C, 0x03, 0x43,
    0xA9, 0x40, 0x8D, 0x04, 0x43,
    0xA9, 0x01, 0x8D, 0x05, 0x43,
    0x9C, 0x06, 0x43,
    0x9C, 0x81, 0x21,
    0xA9, 0x10, 0x8D, 0x82, 0x21,
    0x9C, 0x83, 0x21,
    0xA9, 0x01, 0x8D, 0x0B, 0x42,
    0x80, 0xFE,
];

/// Roda a conversa `talk` do SNES com o programa `chip`, em $9000; devolve o byte copiado.
fn run(talk: &[u8], chip: &[u8]) -> u8 {
    let mut rom = Box::new(Pages([0; 0x1_0000]));
    let snes = [START, talk, COPY].concat();
    rom.0[..snes.len()].copy_from_slice(&snes);
    rom.0[0x1000..][..chip.len()].copy_from_slice(chip);
    let h = &mut rom.0[0x7FC0..0x8000];
    h[..21].fill(b' ');
    (h[0x15], h[0x16], h[0x17], h[0x18]) = (0x23, 0x35, 6, 5);
    h[0x1C..0x20].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
    h[0x3C..0x3E].copy_from_slice(&[0x00, 0x80]);
    let mut wram = Box::new(Pages([0; 0x2_0000]));
    let mut sram = Box::new(Pages([0; 0x8000]));
    let mut vram: Box<[u16; 0x8000]> = vec![0; 0x8000].try_into().unwrap();
    let mut aram: Box<[u8; 0x1_0000]> = vec![0; 0x1_0000].try_into().unwrap();
    let (mut map, mut chip_map, mut iram) = ([0; PAGES], [0; PAGES], [0; 0x800]);
    let (mut parts, mut screen) = (Box::new(Parts::new()), Box::new(Screen::BLACK));
    let mut snes = Snes::new(Memory {
        rom: &rom.0,
        wram: &mut wram.0,
        vram: &mut vram,
        aram: &mut aram,
        sram: &mut sram.0,
        map: &mut map,
        parts: &mut parts,
        screen: &mut screen,
        iram: &mut iram,
        chip_map: &mut chip_map,
    })
    .unwrap();
    snes.run_frame();
    assert!(!snes.bus.sa1.awake, "o laço de espera não foi reconhecido");
    snes.run_frame();
    snes.run_frame();
    snes.bus.wram.get(0x1000)
}

#[test]
fn chip_wakes_and_its_ram_reaches_wram() {
    #[rustfmt::skip]
    let talk = [
        0xA9, 0x2A, 0x8D, 0x00, 0x30, // a mensagem
        0xAD, 0x01, 0x30, 0xF0, 0xFB, // e a resposta
    ];
    #[rustfmt::skip]
    let chip = [
        0x18, 0xFB,                   // modo nativo
        0xE2, 0x20,
        0xAD, 0x00, 0x30, 0xF0, 0xF9, // espera a mensagem
        0x1A,
        0x8F, 0x00, 0x00, 0x40,       // soma um e guarda na RAM do cartucho
        0x8D, 0x01, 0x30,
        0x80, 0xFE,
    ];
    assert_eq!(run(&talk, &chip), 0x2B);
}

/// O Super Mario RPG pede um mapa e olha logo em seguida se o chip está ocupado.
#[test]
fn chip_is_already_busy_right_after_a_request() {
    #[rustfmt::skip]
    let talk = [
        0xA9, 0x2A, 0x8D, 0x00, 0x30, // o pedido
        0xEA, 0xEA, 0xEA, 0xEA,
        0xAD, 0x01, 0x30, 0xD0, 0xFB, // espera o chip ficar livre
    ];
    #[rustfmt::skip]
    let chip = [
        0x18, 0xFB,
        0xE2, 0x20,
        0xAD, 0x00, 0x30, 0xF0, 0xF9, // espera o pedido
        0x8D, 0x01, 0x30,             // ocupado
        0x9C, 0x00, 0x30,
        0xA2, 0x00, 0xCA, 0xD0, 0xFD, // trabalha
        0x8F, 0x00, 0x00, 0x40,
        0x9C, 0x01, 0x30,             // livre
        0x80, 0xFE,
    ];
    assert_eq!(run(&talk, &chip), 0x2A, "copiou antes de o chip terminar");
}
