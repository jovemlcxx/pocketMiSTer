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

/// NROM de 16 KB. O NMI soma 1 em $10 e em $11; o programa espera o $11 mudar de onze jeitos, um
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
    // e aqui anda 1 por leitura, sem mudar nada que o CPU veja
    let l = a.wait();
    a.abs(0xAD, 0x2007); // LDA $2007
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

    ines(a.0, [nmi, ORG, irq], 0)
}

/// Programa que passa a vida lendo $2002 em laço: espera o vblank, a flag do sprite 0 descer,
/// subir, e a de sprites demais, com os sprites em lugares diferentes a cada quadro. Conta em
/// $10-$13 quantas vezes cada espera acabou e em $14 quanto tempo sobrou até o vblank seguinte.
fn polling_rom() -> Vec<u8> {
    let mut a = Asm(Vec::new());
    a.put(&[0x78, 0xD8, 0xA2, 0xFF, 0x9A]); // SEI; CLD; LDX #$FF; TXS
    let frame = a.here();
    let l = a.here();
    a.abs(0x2C, 0x2002); // BIT $2002
    a.back(0x10, l); // BPL: o vblank
    a.put(&[0xE6, 0x10, 0xA9, 0x00]); // INC $10; LDA #0
    a.abs(0x8D, 0x2003); // STA $2003
    // sprite 0 em (quadro x 5, quadro x 3); os outros 63 na linha 130, um a cada 4 pontos
    a.put(&[0xA5, 0x10, 0x0A, 0x65, 0x10]); // LDA $10; ASL A; ADC $10
    a.put(&[0x29, 0x7F, 0x85, 0x20]); // AND #$7F; STA $20
    a.abs(0x8D, 0x2004); // Y
    a.put(&[0xA9, 0x00]);
    a.abs(0x8D, 0x2004); // tile 0
    a.abs(0x8D, 0x2004); // atributo
    a.put(&[0xA5, 0x10, 0x0A, 0x0A, 0x65, 0x10]); // LDA $10; ASL A; ASL A; ADC $10
    a.put(&[0x29, 0xF7]); // AND #$F7: na coluna 255 a colisão nunca viria
    a.abs(0x8D, 0x2004); // X
    a.put(&[0xA2, 0x3F]); // LDX #63
    let l = a.here();
    a.put(&[0xA9, 0x82]); // LDA #130
    a.abs(0x8D, 0x2004);
    a.put(&[0xA9, 0x00]);
    a.abs(0x8D, 0x2004);
    a.abs(0x8D, 0x2004);
    a.put(&[0x8A, 0x0A, 0x0A]); // TXA; ASL A; ASL A
    a.abs(0x8D, 0x2004);
    a.put(&[0xCA]); // DEX
    a.back(0xD0, l); // BNE
    a.put(&[0xA9, 0x00]);
    a.abs(0x8D, 0x2005); // STA $2005
    a.abs(0x8D, 0x2005);
    a.put(&[0xA9, 0x1E]); // LDA #$1E
    a.abs(0x8D, 0x2001); // STA $2001: fundo e sprites
    let l = a.here();
    a.abs(0x2C, 0x2002);
    a.back(0x70, l); // BVS: a flag do sprite 0 do quadro anterior
    a.put(&[0xE6, 0x11]);
    let l = a.here();
    a.abs(0x2C, 0x2002);
    a.back(0x50, l); // BVC: o sprite 0
    a.put(&[0xE6, 0x12]);
    let l = a.here();
    a.abs(0xAD, 0x2002); // LDA $2002
    a.put(&[0x29, 0x20]); // AND #$20
    a.back(0xF0, l); // BEQ: sprites demais
    a.put(&[0xE6, 0x13, 0xA0, 0x00]); // INC $13; LDY #0
    let l = a.here();
    a.put(&[0xC8]); // INY
    a.abs(0x2C, 0x2002);
    a.back(0x10, l); // BPL: conta as voltas até o vblank, sem limpar a flag antes da hora
    a.put(&[0x84, 0x14, 0xE6, 0x10]); // STY $14; INC $10
    a.abs(0x4C, frame);
    ines(a.0, [ORG; 3], 0xFF)
}

/// Programa que passa a vida lendo $4015 em laço: espera uma nota do canal de pulso acabar, a flag
/// da IRQ de quadro (que a própria leitura apaga) e uma amostra do DMC. Conta em $10-$12 quantas
/// vezes cada espera acabou. A duração da nota e a velocidade da amostra mudam a cada rodada.
fn sound_rom() -> Vec<u8> {
    let mut a = Asm(Vec::new());
    a.put(&[0x78, 0xD8, 0xA2, 0xFF, 0x9A]); // SEI; CLD; LDX #$FF; TXS
    let round = a.here();
    let store = |a: &mut Asm, to: u16, v: u8| {
        a.put(&[0xA9, v]); // LDA #v
        a.abs(0x8D, to); // STA to
    };
    store(&mut a, 0x4015, 0x01);
    store(&mut a, 0x4000, 0x1F);
    a.put(&[0xA5, 0x10, 0x29, 0x03]); // LDA $10; AND #3
    a.put(&[0x0A, 0x0A, 0x0A, 0x0A, 0x09, 0x18]); // ASL A x4; ORA #$18: de 2 a 8 meios quadros
    a.abs(0x8D, 0x4003);
    let l = a.here();
    a.abs(0xAD, 0x4015); // LDA $4015
    a.put(&[0x29, 0x01]); // AND #1
    a.back(0xD0, l); // BNE
    a.put(&[0xE6, 0x10]); // INC $10
    store(&mut a, 0x4017, 0x00); // a flag da IRQ de quadro liga, e o I desligado a deixa na flag
    a.abs(0x2C, 0x4015); // BIT $4015
    let l = a.here();
    a.abs(0x2C, 0x4015);
    a.back(0x50, l); // BVC
    a.put(&[0xE6, 0x11]);
    a.put(&[0xA5, 0x10, 0x29, 0x0F]); // LDA $10; AND #$0F
    a.abs(0x8D, 0x4010);
    store(&mut a, 0x4012, 0x00);
    store(&mut a, 0x4013, 0x02); // 33 bytes
    store(&mut a, 0x4015, 0x10);
    let l = a.here();
    a.abs(0xAD, 0x4015);
    a.put(&[0x29, 0x10]); // AND #$10
    a.back(0xD0, l);
    a.put(&[0xE6, 0x12]);
    a.abs(0x4C, round);
    ines(a.0, [ORG; 3], 0)
}

/// Cartucho NROM com o programa em $C000, os vetores e a CHR cheia de `chr`.
fn ines(mut prg: Vec<u8>, vectors: [u16; 3], chr: u8) -> Vec<u8> {
    let mut rom = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    prg.resize(0x4000, 0xEA);
    for (at, to) in [0x3FFA, 0x3FFC, 0x3FFE].into_iter().zip(vectors) {
        prg[at] = to as u8;
        prg[at + 1] = (to >> 8) as u8;
    }
    rom.extend_from_slice(&prg);
    rom.resize(16 + 0x4000 + 0x2000, chr);
    rom
}

fn regs(c: &Cpu) -> (u16, u8, u8, u8, u8, u8, u32) {
    (c.pc, c.a, c.x, c.y, c.s, c.get_p(false), c.cycles)
}

/// Roda `frames` quadros nos dois consoles, iguais a cada quadro, e devolve o rápido.
fn same_as_reference(rom: &[u8], frames: u32) -> Box<Nes<'_, false>> {
    let mut fast = Box::new(Nes::<false>::new(rom).expect("o cartucho carrega"));
    let mut slow = Box::new(Nes::<true>::new(rom).expect("o cartucho carrega"));
    for frame in 0..frames {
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
        assert!(
            fast.bus.ppu.fb == slow.bus.ppu.fb,
            "imagem diferente no quadro {frame}"
        );
        let mut sound = [[0i16; 1024]; 2];
        let n = [&mut fast.bus.apu, &mut slow.bus.apu]
            .into_iter()
            .zip(&mut sound)
            .map(|(apu, out)| apu.take_samples(out))
            .collect::<Vec<_>>();
        assert!(
            n[0] == n[1] && sound[0] == sound[1],
            "som diferente no quadro {frame}"
        );
    }
    fast
}

/// Quantos ciclos em média cada uma das próximas `steps` instruções levou: mais de 7, o máximo
/// de uma instrução, só com voltas contadas de uma vez.
fn cycles_per_step(nes: &mut Nes, steps: u32) -> u32 {
    let start = nes.cpu.cycles;
    for _ in 0..steps {
        nes.step();
    }
    nes.cpu.cycles.wrapping_sub(start) / steps
}

#[test]
fn status_polls_match_reference() {
    let rom = polling_rom();
    let mut fast = same_as_reference(&rom, 300);
    let ram = &fast.bus.ram;
    assert!(
        ram[0x11..0x14].iter().all(|&n| n > 100),
        "alguma das esperas não acabou: {:?}",
        &ram[0x10..0x15]
    );
    // o laço do fim, que conta em Y, é feito volta a volta; com todos seriam 3 ciclos em média
    let each = cycles_per_step(&mut fast, 20_000);
    assert!(each > 9, "poucas voltas contadas de uma vez: {each} ciclos");
}

#[test]
fn sound_polls_match_reference() {
    let rom = sound_rom();
    let mut fast = same_as_reference(&rom, 400);
    let ram = &fast.bus.ram;
    assert!(
        ram[0x10..0x13].iter().all(|&n| n > 20),
        "alguma das esperas não acabou: {:?}",
        &ram[0x10..0x13]
    );
    let each = cycles_per_step(&mut fast, 5000);
    assert!(each > 9, "poucas voltas contadas de uma vez: {each} ciclos");
}

#[test]
fn waits_match_reference() {
    let rom = rom();
    let mut fast = same_as_reference(&rom, 160);
    let ram = &fast.bus.ram;
    assert!(
        ram[0x10] >= 0x60,
        "o programa não passou por todas as esperas"
    );
    assert!(
        ram[0x12] != 0 && ram[0x13] != 0,
        "faltou a escrita ou a IRQ"
    );
    assert!(
        cycles_per_step(&mut fast, 2000) > 7,
        "nenhuma volta foi contada de uma vez"
    );
}
