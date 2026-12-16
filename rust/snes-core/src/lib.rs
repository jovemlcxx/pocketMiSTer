//! Núcleo de SNES do pocketMiSTer. Roda igual no PC (testes) e na placa.
//!
//! Foi escrito para caber na RP2350, e por isso emula por instrução e por linha, e não por ciclo
//! e por ponto como o `nes-core`:
//!
//! - [`cpu`]: o 65816, uma instrução de cada vez, com os ciclos de cada acesso à memória;
//! - [`bus`]: o mapa de memória, os registradores, o DMA, o HDMA e o relógio da linha;
//! - [`ppu`] e [`line`]: os registradores do vídeo e o desenho de uma linha inteira;
//! - [`queue`]: as linhas à espera, para dois núcleos desenharem;
//! - [`spc`] e [`dsp`]: o processador de som e o sintetizador de 8 vozes;
//! - [`sa1`]: o chip de alguns cartuchos, um segundo 65816;
//! - [`cart`]: o cabeçalho da ROM e que pedaço dela aparece em cada endereço.
//!
//! O comportamento segue o Mesen2 (ADR-010), com o `cargo xtask snes` comparando as imagens.
//!
//! O `unsafe` fica em três lugares: a leitura e a escrita de memória por página ([`bus`]), as
//! contas de dois pontos por vez do desenho ([`line`]) e a fila dos dois núcleos ([`queue`]).
#![no_std]
#![expect(
    clippy::precedence,
    reason = "contas de endereço: `+` antes de `&` antes de `|`, como nos manuais do console"
)]

pub mod bus;
pub mod cart;
pub mod cpu;
pub mod dsp;
pub mod line;
pub mod ppu;
pub mod queue;
pub mod sa1;
pub mod snes;
pub mod spc;

pub use snes::{Memory, Parts, Snes};
