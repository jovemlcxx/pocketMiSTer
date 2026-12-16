//! A parte sem hardware do host USB do pocketMiSTer: os CRCs e a montagem dos pacotes
//! ([`packet`]), a leitura dos descritores ([`descriptor`]) e a tradução do relatório de um
//! controle para os botões do console ([`pad`]). Tem também o outro lado: a placa como disco no PC
//! ([`disk`]). Sem `std` e sem `unsafe`: o firmware
//! (`board/src/usbh.rs`) só acrescenta os sinais na linha, e tudo daqui é testado no PC.
#![no_std]
#![forbid(unsafe_code)]

pub mod descriptor;
pub mod disk;
pub mod packet;
pub mod pad;
