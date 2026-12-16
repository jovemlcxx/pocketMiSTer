//! O cartão da placa como um disco no PC, pela mesma porta USB do log. O protocolo é o de
//! `usb_core::disk`; aqui estão os endpoints, que são do tratador da USB, e as leituras e gravações
//! do cartão, que o laço principal faz ([`serve`]) enquanto a tela do frontend está no ar.
//!
//! Dois donos de um mesmo cartão o estragariam: o PC guarda partes dele na memória, e não sabe do
//! que a placa grava. Por isso ele é de um de cada vez. Com um jogo aberto, ou quando a placa vai
//! gravar, ela o pega ([`take`]) e o PC vê o leitor vazio; na volta ele é um cartão recém-posto, e
//! o PC lê tudo de novo.

use crate::serial::log;
use crate::{Delay, sd, serial};
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use embedded_sdmmc::Block;
use rp235x_hal::pac;
use rp235x_hal::usb::UsbBus;
use usb_core::disk::{CHUNK, CHUNK_SECTORS, Disk, PACKET, Ring, SECTOR};
use usb_device::class_prelude::*;

/// Depois de uma gravação do PC, quanto tempo sem outra até a placa poder mexer no cartão: uma
/// cópia são muitas gravações, e o índice do disco vai no fim.
const QUIET_US: u32 = 2_000_000;
/// quanto tempo seguido um quadro do menu dá ao PC
const TURN_US: u32 = 30_000;
/// entre um comando do PC e o seguinte
const GAP_US: u32 = 1_500;

/// O cartão que o laço principal usa a pedido do PC, e o anel dos dados, na PSRAM.
static CARD: AtomicPtr<sd::Card<Delay>> = AtomicPtr::new(core::ptr::null_mut());
static RING: AtomicPtr<Ring> = AtomicPtr::new(core::ptr::null_mut());
/// o PC vê o cartão (se ele não pediu para ejetar)
static LENT: AtomicBool = AtomicBool::new(false);
/// quantas gravações do PC já foram vistas, e quando foi a última
static SEEN: AtomicU32 = AtomicU32::new(0);
static WROTE_AT: AtomicU32 = AtomicU32::new(0);
/// o PC gravou, e a lista de jogos ainda é a de antes
static CHANGED: AtomicBool = AtomicBool::new(false);

fn now() -> u32 {
    // SAFETY: só lê o contador.
    unsafe { (*pac::TIMER0::ptr()).timerawl().read().bits() }
}

/// A parte do tratador da USB.
pub struct Class {
    interface: InterfaceNumber,
    from_pc: EndpointOut<'static, UsbBus>,
    to_pc: EndpointIn<'static, UsbBus>,
    disk: Disk,
    /// o pacote que espera lugar no endpoint, e o tamanho dele
    packet: [u8; PACKET],
    len: usize,
    /// um pacote do PC espera ser lido
    waiting: bool,
}

impl Class {
    pub fn new(bus: &'static UsbBusAllocator<UsbBus>) -> Self {
        Class {
            interface: bus.interface(),
            from_pc: bus.bulk(PACKET as u16),
            to_pc: bus.bulk(PACKET as u16),
            disk: Disk::new(),
            packet: [0; PACKET],
            len: 0,
            waiting: false,
        }
    }

    /// Passa os pacotes que já dá para passar. Chamar no tratador da USB, depois do `poll`.
    pub fn pump(&mut self) {
        // SAFETY: o anel é só deste disco enquanto o PC vê o cartão, e o laço principal só mexe no
        // bloco que `Disk::work` deu a ele. Sem anel ainda não houve cartão, e o disco não o usa.
        let Some(ring) = (unsafe { RING.load(Ordering::Relaxed).as_mut() }) else {
            // sem PSRAM ou sem cartão: um disco vazio também conversa
            let mut none = [[0; CHUNK]; 0];
            return self.pump_with(&mut none);
        };
        self.pump_with(ring);
    }

    fn pump_with(&mut self, ring: &mut [[u8; CHUNK]]) {
        loop {
            if self.len == 0 {
                self.len = self.disk.next_in(&mut self.packet, ring);
            }
            let sent = self.len > 0 && self.to_pc.write(&self.packet[..self.len]).is_ok();
            if sent {
                self.len = 0;
            }
            let mut got = false;
            if self.disk.wants_out() {
                let mut packet = [0; PACKET];
                if let Ok(n) = self.from_pc.read(&mut packet) {
                    self.waiting = false;
                    self.disk.out(&packet[..n], ring);
                    got = true;
                }
            }
            if !sent && !got {
                break;
            }
        }
        // O tratador seria chamado sem parar enquanto houvesse um pacote sem ler, e o laço
        // principal nunca abriria espaço para ele: é `serve` quem o liga de novo.
        if self.waiting && !self.disk.wants_out() {
            cortex_m::peripheral::NVIC::mask(pac::Interrupt::USBCTRL_IRQ);
        }
    }
}

impl UsbClass<UsbBus> for Class {
    fn get_configuration_descriptors(&self, w: &mut DescriptorWriter) -> usb_device::Result<()> {
        // armazenamento, comandos SCSI, Bulk-Only Transport
        w.interface(self.interface, 0x08, 0x06, 0x50)?;
        w.endpoint(&self.from_pc)?;
        w.endpoint(&self.to_pc)
    }

    fn reset(&mut self) {
        self.disk.reset();
        self.len = 0;
        self.waiting = false;
    }

    fn endpoint_out(&mut self, addr: EndpointAddress) {
        self.waiting |= addr == self.from_pc.address();
    }

    fn control_in(&mut self, xfer: ControlIn<UsbBus>) {
        let r = xfer.request();
        // quantos discos há além do primeiro
        if r.request_type == control::RequestType::Class
            && r.recipient == control::Recipient::Interface
            && r.index == u16::from(u8::from(self.interface))
            && r.request == 0xFE
        {
            let _ = xfer.accept_with(&[0]);
        }
    }

    fn control_out(&mut self, xfer: ControlOut<UsbBus>) {
        let r = xfer.request();
        // o PC quer recomeçar a conversa
        if r.request_type == control::RequestType::Class
            && r.recipient == control::Recipient::Interface
            && r.index == u16::from(u8::from(self.interface))
            && r.request == 0xFF
        {
            self.disk.reset();
            self.len = 0;
            let _ = xfer.accept();
        }
    }
}

/// Mostra o cartão ao PC a partir daqui.
///
/// # Safety
/// `card` vale para sempre, e `ring` é só do disco fora do tempo em que o cartão é da placa
/// ([`take`]).
pub unsafe fn offer(card: &sd::Card<Delay>, ring: *mut Ring) {
    CARD.store((&raw const *card).cast_mut(), Ordering::Relaxed);
    RING.store(ring, Ordering::Relaxed);
    give();
}

fn give() {
    // SAFETY: `offer` garante o cartão.
    let Some(card) = (unsafe { CARD.load(Ordering::Relaxed).as_ref() }) else {
        return;
    };
    let sectors = card.sectors();
    serial::with_disk(|c| c.disk.insert(sectors));
    LENT.store(true, Ordering::Relaxed);
}

/// O cartão na mão da placa. Volta para o PC quando isto sai de uso.
pub struct Taken {
    /// era do PC
    back: bool,
}

impl Drop for Taken {
    fn drop(&mut self) {
        if self.back {
            give();
        }
    }
}

/// Pega o cartão para a placa. `None`: o PC está gravando nele, e é preciso tentar de novo.
pub fn take() -> Option<Taken> {
    if !LENT.load(Ordering::Relaxed) {
        return Some(Taken { back: false });
    }
    if writing() || !serial::with_disk(|c| c.disk.remove()).unwrap_or(true) {
        return None;
    }
    LENT.store(false, Ordering::Relaxed);
    Some(Taken { back: true })
}

/// O PC gravou no cartão há pouco, e pode ter mais a gravar.
fn writing() -> bool {
    let writes = serial::with_disk(|c| c.disk.writes()).unwrap_or(0);
    if SEEN.swap(writes, Ordering::Relaxed) != writes {
        WROTE_AT.store(now(), Ordering::Relaxed);
        CHANGED.store(true, Ordering::Relaxed);
    }
    CHANGED.load(Ordering::Relaxed)
        && now().wrapping_sub(WROTE_AT.load(Ordering::Relaxed)) < QUIET_US
}

/// O PC mudou alguma coisa no cartão, e já terminou. Cada mudança é dita uma vez.
pub fn changed() -> bool {
    !writing() && CHANGED.swap(false, Ordering::Relaxed)
}

/// Lê e grava o que o PC está pedindo ao cartão. Chamar a cada quadro com o frontend na tela, fora
/// de qualquer uso do cartão pela placa.
pub fn serve() {
    // SAFETY: `offer` garante os dois, e só o laço principal chega aqui.
    let (Some(card), ring) = (
        unsafe { CARD.load(Ordering::Relaxed).as_ref() },
        RING.load(Ordering::Relaxed),
    ) else {
        return;
    };
    if !LENT.load(Ordering::Relaxed) {
        return;
    }
    let start = now();
    let mut busy_at = None;
    while now().wrapping_sub(start) < TURN_US {
        let Some((busy, work)) = serial::with_disk(|c| (c.disk.busy(), c.disk.work())) else {
            return;
        };
        if busy {
            busy_at = Some(now());
        }
        let Some(work) = work else {
            // o próximo comando costuma vir logo
            if busy_at.is_some_and(|at| now().wrapping_sub(at) < GAP_US) {
                continue;
            }
            break;
        };
        const { assert!(size_of::<Block>() == SECTOR && align_of::<Block>() == 1) };
        // SAFETY: até o `done` este bloco do anel é só daqui, e um `Block` são os bytes de um setor.
        let blocks = unsafe {
            let slot = (&raw mut (*ring)[work.slot]).cast::<Block>();
            core::slice::from_raw_parts_mut(slot, work.sectors.min(CHUNK_SECTORS))
        };
        let ok = if work.write {
            card.write_sectors(work.at, blocks)
        } else {
            card.read_sectors(work.at, blocks)
        };
        if !ok {
            log!(
                "disco: {} {} setores em {} falhou",
                if work.write { "gravar" } else { "ler" },
                work.sectors,
                work.at
            );
        }
        serial::with_disk(|c| c.disk.done(work, ok));
        crate::alive();
    }
    writing();
}
