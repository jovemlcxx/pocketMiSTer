//! A placa toca num vídeo de 60 quadros por segundo: pede à APU 735 amostras por quadro do NES, e
//! não as 798,7 que os 48 kHz dariam.

use nes_core::Nes;

#[test]
fn a_frame_yields_the_asked_number_of_samples() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/nestest.nes");
    let rom = std::fs::read(path).expect("tests/roms/nestest.nes");
    let mut nes = Box::new(Nes::<false>::new(&rom).expect("nestest carrega"));
    nes.set_sample_period(59_561, 1_470);
    let mut out = [0i16; 2048];
    let mut total = 0;
    // os primeiros quadros depois de ligar são mais curtos
    for _ in 0..10 {
        nes.run_frame();
        nes.take_samples(&mut out);
    }
    for _ in 0..600 {
        nes.run_frame();
        // pedir de novo o mesmo não recomeça a contagem
        nes.set_sample_period(59_561, 1_470);
        total += nes.take_samples(&mut out);
    }
    assert!(total.abs_diff(600 * 735) <= 2, "{total}");
}
