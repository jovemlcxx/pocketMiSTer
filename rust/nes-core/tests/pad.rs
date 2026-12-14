//! O controle do NES recarrega os botões enquanto o sinal de $4016 está alto, e o jogo lê os do
//! instante em que ele desce: um botão apertado entre as duas escritas já vale nessa leitura.

use nes_core::Nes;

#[test]
fn buttons_are_held_when_the_strobe_falls() {
    const CODE: [u8; 18] = [
        0xA9, 0x01, 0x8D, 0x16, 0x40, // LDA #1; STA $4016: o sinal sobe
        0xA9, 0x00, 0x8D, 0x16, 0x40, // LDA #0; STA $4016: o sinal desce
        0xAD, 0x16, 0x40, 0x85, 0x10, // LDA $4016; STA $10: o primeiro botão, que é o A
        0x4C, 0x0F, 0xC0, // JMP para si mesmo
    ];
    let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
    rom[..6].copy_from_slice(b"NES\x1A\x01\x01");
    rom[16..16 + CODE.len()].copy_from_slice(&CODE);
    rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&[0x00, 0xC0]);
    let a_read = |before: u8, between: u8, after: u8| {
        let mut nes = Box::new(Nes::<true>::new(&rom).expect("cartucho NROM"));
        for (pad, steps) in [(before, 2), (between, 2), (after, 2)] {
            nes.bus.pad = [pad, 0];
            for _ in 0..steps {
                nes.step();
            }
        }
        nes.bus.ram[0x10] & 1
    };
    assert_eq!(a_read(0, 1, 1), 1, "apertado com o sinal alto");
    assert_eq!(a_read(1, 0, 0), 0, "solto com o sinal alto");
    assert_eq!(a_read(0, 0, 1), 0, "apertado depois que o sinal desceu");
}
