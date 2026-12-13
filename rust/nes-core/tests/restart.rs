//! `Nes::restart` (o console ligado no lugar, como o firmware usa) tem que dar no mesmo estado de
//! `Nes::new`: um console que já rodou e foi reiniciado segue igual, quadro a quadro, a um console
//! novo, na imagem, na RAM, no CPU e no som.

use nes_core::Nes;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms");

#[test]
fn restart_equals_new() {
    let rom = std::fs::read(format!("{DIR}/nestest.nes")).expect("tests/roms/nestest.nes");
    let mut used = Box::new(Nes::<false>::new(&rom).expect("nestest carrega"));
    // suja o estado: roda os testes do nestest (Start) e mexe no cursor
    for frame in 0..60u32 {
        used.bus.pad = [if frame % 8 < 2 { 0x08 } else { 0x20 }, 0x01];
        used.run_frame();
    }
    used.restart(&rom).expect("nestest carrega");
    let mut fresh = Box::new(Nes::<false>::new(&rom).expect("nestest carrega"));
    let (mut a, mut b) = ([0i16; 2048], [0i16; 2048]);
    for frame in 0..120u32 {
        let pad = if frame % 30 < 3 { 0x08 } else { 0 };
        used.bus.pad = [pad, 0];
        fresh.bus.pad = [pad, 0];
        used.run_frame();
        fresh.run_frame();
        assert!(
            used.bus.ppu.fb == fresh.bus.ppu.fb,
            "imagem diferente no quadro {frame}"
        );
        assert!(
            used.bus.ram == fresh.bus.ram,
            "RAM diferente no quadro {frame}"
        );
        assert_eq!(used.cpu, fresh.cpu, "CPU diferente no quadro {frame}");
        assert_eq!(
            used.bus.master, fresh.bus.master,
            "relógio diferente no quadro {frame}"
        );
        let (na, nb) = (used.take_samples(&mut a), fresh.take_samples(&mut b));
        assert!(a[..na] == b[..nb], "som diferente no quadro {frame}");
    }
}

/// Uma imagem que não serve não pode mexer no console que já está rodando.
#[test]
fn restart_with_bad_rom_keeps_console() {
    let rom = std::fs::read(format!("{DIR}/nestest.nes")).expect("tests/roms/nestest.nes");
    let mut nes = Box::new(Nes::<false>::new(&rom).expect("nestest carrega"));
    for _ in 0..10 {
        nes.run_frame();
    }
    let (cpu, master) = (nes.cpu.clone(), nes.bus.master);
    assert!(nes.restart(b"isto nao e uma ROM").is_err());
    assert_eq!(nes.cpu, cpu);
    assert_eq!(nes.bus.master, master);
}

/// Depois de `eject` o console não guarda mais nenhuma referência para a imagem, e um `restart`
/// com outra cópia dela o liga de novo como um console novo.
#[test]
fn eject_drops_the_rom() {
    let rom = std::fs::read(format!("{DIR}/nestest.nes")).expect("tests/roms/nestest.nes");
    let mut fresh = Box::new(Nes::<false>::new(&rom).expect("nestest carrega"));
    let mut nes = Box::new(Nes::<false>::blank());
    {
        let copy = rom.clone();
        nes.restart(&copy).expect("nestest carrega");
        nes.run_frame();
        nes.eject();
        // `copy` morre aqui: só compila porque `eject` não deixa o console usá-la depois
        assert!(nes.bus.prg.is_empty() && nes.bus.ppu.chr_rom.is_empty());
    }
    let mut nes = Box::new(Nes::<false>::blank());
    nes.restart(&rom).expect("nestest carrega");
    for _ in 0..30 {
        nes.run_frame();
        fresh.run_frame();
    }
    assert!(nes.bus.ppu.fb == fresh.bus.ppu.fb);
    assert_eq!(nes.cpu, fresh.cpu);
}

/// Cabeçalho antigo com o nome do programa por cima dos bytes 7 a 15 ("DiskDude!"): só o byte 6
/// diz o mapper. O "trainer" de 512 bytes vai para $7000, e um mapper acima de 255 (NES 2.0) não
/// passa pelo de mesmo byte baixo.
#[test]
fn header_garbage_trainer_and_big_mapper() {
    let mut rom = vec![0u8; 16 + 512 + 0x4000];
    rom[..7].copy_from_slice(b"NES\x1A\x01\x00\x14"); // 16 KB de PRG, mapper 1, com trainer
    rom[7..16].copy_from_slice(b"DiskDude!");
    rom[16] = 0xAB;
    let nes = Box::new(Nes::<false>::new(&rom).expect("o mapper e o 1"));
    assert_eq!((nes.bus.map.id, nes.bus.prg_ram[0x1000]), (1, 0xAB));
    drop(nes);
    rom[7..16].fill(0);
    rom[7] = 0x08; // NES 2.0
    rom[8] = 0x01; // mapper 256 + 1
    let err = Nes::<false>::new(&rom).err();
    assert_eq!(err, Some(nes_core::nes::LoadError::Mapper(0x101)));
}
