//! Laços de espera (`Cpu::idle`): o núcleo conta de uma vez as voltas idênticas de um laço que só
//! lê memória. O cartucho montado aqui passa por um tipo de espera por quadro, e o console tem
//! que seguir igual ao de referência, que faz todo ciclo completo e por isso nunca pula nada.

use nes_core::{Cpu, Nes};

const ORG: u16 = 0xC000;

struct Asm(Vec<u8>);

impl Asm {
    fn here(&self) -> u16 {
        ORG + self.0.len() as u16
    }
    fn put(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
    /// Desvio relativo de volta até `to`.
    fn back(&mut self, op: u8, to: u16) {
        let off = to.wrapping_sub(self.here() + 2);
        assert!(off >= 0xFF80, "desvio longe demais");
        self.put(&[op, off as u8]);
    }
    fn abs(&mut self, op: u8, to: u16) {
        self.put(&[op, to as u8, (to >> 8) as u8]);
    }
    /// Zera a flag que o NMI liga ($11) e devolve o endereço do laço que vem a seguir.
    fn wait(&mut self) -> u16 {
        self.put(&[0xA9, 0x00, 0x85, 0x11]); // LDA #0; STA $11
        self.here()
    }
}

/// NROM de 16 KB. O NMI soma 1 em $10 e em $11; o programa espera o $11 mudar de dez jeitos, um
/// depois do outro, e depois de 96 quadros fica num `JMP` para si mesmo.
fn rom() -> Vec<u8> {
    let mut a = Asm(Vec::new());
    a.put(&[0x78, 0xD8, 0xA2, 0xFF, 0x9A]); // SEI; CLD; LDX #$FF; TXS
    for _ in 0..2 {
        let l = a.here();
        a.abs(0x2C, 0x2002); // BIT $2002
        a.back(0x10, l); // BPL
    }
    a.put(&[0xA9, 0x80]); // LDA #$80
    a.abs(0x8D, 0x2000); // STA $2000: liga o NMI
    let seq = a.here();
    a.put(&[0xA2, 0xFF, 0x9A]); // LDX #$FF; TXS: a pilha no lugar a cada rodada
    // só lê a flag: é a espera que o núcleo conta de uma vez
    let l = a.wait();
    a.put(&[0xA5, 0x11]); // LDA $11
    a.back(0xF0, l); // BEQ
    // escreve na memória a cada volta: nenhuma pode sumir
    let l = a.wait();
    a.put(&[0xE6, 0x12, 0xA5, 0x11]); // INC $12; LDA $11
    a.back(0xF0, l);
    // uma contagem dentro da espera: os registradores andam
    let l = a.wait();
    a.put(&[0xA2, 0x00]); // LDX #0
    let count = a.here();
    a.put(&[0xCA]); // DEX
    a.back(0xD0, count); // BNE
    a.put(&[0xA5, 0x11]);
    a.back(0xF0, l);
    // fechada com JMP
    let l = a.wait();
    a.put(&[0xA5, 0x11, 0xD0, 0x03]); // LDA $11; BNE +3
    a.abs(0x4C, l); // JMP
    // mexe na pilha a cada volta
    let l = a.wait();
    a.put(&[0x48, 0x68, 0xA5, 0x11]); // PHA; PLA; LDA $11
    a.back(0xF0, l);
    // só o S anda, sem escrita nenhuma e com as flags iguais
    let l = a.wait();
    a.put(&[0x68, 0xA5, 0x11]); // PLA; LDA $11
    a.back(0xF0, l);
    // lê um registrador da PPU a cada volta
    let l = a.wait();
    a.abs(0x2C, 0x2002);
    a.put(&[0xA5, 0x11]);
    a.back(0xF0, l);
    // escreve num registrador a cada volta: o endereço da PPU anda 1 por escrita
    let l = a.wait();
    a.abs(0x8D, 0x2007); // STA $2007
    a.put(&[0xA6, 0x11]); // LDX $11
    a.back(0xF0, l);
    // só o carry muda de uma volta para a outra, e as duas metades custam ciclos diferentes
    let l = a.wait();
    a.put(&[0xA6, 0x11, 0xD0, 0x08, 0xB0, 0x03, 0x38]); // LDX $11; BNE fim; BCS +3; SEC
    a.back(0xB0, l); // BCS (sempre)
    a.put(&[0x18]); // CLC
    a.back(0x90, l); // BCC (sempre)
    // com o I desligado: a IRQ do contador de quadros da APU entra no meio da espera
    a.put(&[0x58]); // CLI
    let l = a.wait();
    a.put(&[0xA5, 0x11]);
    a.back(0xF0, l);
    a.put(&[0x78]); // SEI
    a.put(&[0xA5, 0x10, 0xC9, 0x60, 0xB0, 0x03]); // LDA $10; CMP #$60; BCS +3
    a.abs(0x4C, seq);
    let forever = a.here();
    a.abs(0x4C, forever);
    let nmi = a.here();
    a.put(&[0xE6, 0x10, 0xE6, 0x11, 0x40]); // INC $10; INC $11; RTI
    let irq = a.here();
    // conta em $0200+ de que endereço cada IRQ tirou o programa: a primeira de cada rodada tem
    // que entrar logo depois do CLI, e o CPU só sabe disso se avisar o barramento da flag I
    a.put(&[0x48, 0xBA, 0xBD, 0x03, 0x01, 0xAA]); // PHA; TSX; LDA $0103,X; TAX
    a.put(&[0xFE, 0x00, 0x02, 0x68]); // INC $0200,X; PLA
    a.abs(0x2C, 0x4015); // BIT $4015: desce a IRQ
    a.put(&[0xE6, 0x13, 0x40]); // INC $13; RTI

    let mut rom = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut prg = a.0;
    prg.resize(0x4000, 0xEA);
    for (at, to) in [(0x3FFA, nmi), (0x3FFC, ORG), (0x3FFE, irq)] {
        prg[at] = to as u8;
        prg[at + 1] = (to >> 8) as u8;
    }
    rom.extend_from_slice(&prg);
    rom.resize(16 + 0x4000 + 0x2000, 0);
    rom
}

fn regs(c: &Cpu) -> (u16, u8, u8, u8, u8, u8, u32) {
    (c.pc, c.a, c.x, c.y, c.s, c.get_p(false), c.cycles)
}

#[test]
fn waits_match_reference() {
    let rom = rom();
    let mut fast = Box::new(Nes::<false>::new(&rom).expect("o cartucho carrega"));
    let mut slow = Box::new(Nes::<true>::new(&rom).expect("o cartucho carrega"));
    for frame in 0..160u32 {
        fast.run_frame();
        slow.run_frame();
        assert!(
            fast.bus.ram == slow.bus.ram,
            "RAM diferente no quadro {frame}"
        );
        assert_eq!(
            regs(&fast.cpu),
            regs(&slow.cpu),
            "CPU diferente no quadro {frame}"
        );
        assert_eq!(
            fast.bus.ppu.v, slow.bus.ppu.v,
            "endereço da PPU diferente no quadro {frame}"
        );
    }
    let ram = &fast.bus.ram;
    assert!(
        ram[0x10] >= 0x60,
        "o programa não passou por todas as esperas"
    );
    assert!(
        ram[0x12] != 0 && ram[0x13] != 0,
        "faltou a escrita ou a IRQ"
    );
    // e as voltas foram mesmo contadas de uma vez: uma instrução não passa de 7 ciclos
    let (start, steps) = (fast.cpu.cycles, 2000u32);
    for _ in 0..steps {
        fast.step();
    }
    assert!(
        fast.cpu.cycles.wrapping_sub(start) > steps * 7,
        "nenhuma volta foi contada de uma vez"
    );
}
