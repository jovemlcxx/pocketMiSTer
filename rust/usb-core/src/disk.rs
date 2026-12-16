//! O cartão como um disco USB: o protocolo "Bulk-Only Transport" com os comandos SCSI que os
//! sistemas usam. Aqui só se decide o que fazer com cada pacote: os pacotes são do tratador da USB,
//! e as leituras e gravações do cartão ([`Disk::work`]) são do laço principal.
//!
//! Os dados passam por um anel de [`SLOTS`] blocos. Numa leitura o cartão enche um bloco enquanto a
//! USB manda outro, e numa gravação é o contrário.
//!
//! O PC sempre recebe e manda tudo o que anunciou: quando a resposta é menor, ou o comando falha,
//! o resto vai com zeros ou é jogado fora, e o estado no fim diz o que valeu. É uma das saídas que
//! a norma dá, e dispensa travar os endpoints.

pub const SECTOR: usize = 512;
/// setores por bloco do anel
pub const CHUNK_SECTORS: usize = 32;
pub const CHUNK: usize = CHUNK_SECTORS * SECTOR;
pub const SLOTS: usize = 4;
pub type Ring = [[u8; CHUNK]; SLOTS];

/// o tamanho de um pacote
pub const PACKET: usize = 64;

/// Um pedido ao cartão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Work {
    /// o comando de que ele faz parte
    job: u32,
    pub write: bool,
    /// o bloco do anel
    pub slot: usize,
    /// o primeiro setor e quantos
    pub at: u32,
    pub sectors: usize,
}

/// Um erro, como o SCSI diz: o tipo (sense key) e o motivo (ASC).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Sense(u8, u8);

impl Sense {
    const NONE: Sense = Sense(0, 0);
    const NO_CARD: Sense = Sense(2, 0x3A);
    const CARD_FAILED: Sense = Sense(3, 0x11);
    const BAD_COMMAND: Sense = Sense(5, 0x20);
    const OUT_OF_RANGE: Sense = Sense(5, 0x21);
    const BAD_FIELD: Sense = Sense(5, 0x24);
    const CHANGED: Sense = Sense(6, 0x28);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// esperando um comando
    Command,
    /// mandando dados ao PC
    In,
    /// recebendo dados do PC
    Out,
    /// o cartão ainda está gravando o que chegou
    Finish,
    /// falta mandar o estado
    Status,
}

pub struct Disk {
    /// setores do cartão; `None`: sem cartão para o PC
    sectors: Option<u32>,
    /// o PC ainda não soube que o cartão mudou
    changed: bool,
    sense: Sense,

    phase: Phase,
    job: u32,
    tag: [u8; 4],
    /// o que o PC anunciou, e quanto já passou
    host: usize,
    moved: usize,
    /// quanto disso são dados de verdade
    real: usize,
    failed: bool,
    /// a resposta curta de um comando; fora de uso quando os dados vêm do cartão
    reply: [u8; 36],
    /// o comando lê ou grava o cartão
    card: bool,
    write: bool,
    at: u32,
    /// blocos do anel prontos, e já gastos por quem os usa
    made: usize,
    used: usize,
    /// gravações terminadas desde o começo
    writes: u32,
}

impl Default for Disk {
    fn default() -> Self {
        Self::new()
    }
}

fn be32(b: &[u8]) -> u32 {
    b.iter().fold(0, |n, &b| n << 8 | u32::from(b))
}

impl Disk {
    pub const fn new() -> Self {
        Disk {
            sectors: None,
            changed: false,
            sense: Sense::NONE,
            phase: Phase::Command,
            job: 0,
            tag: [0; 4],
            host: 0,
            moved: 0,
            real: 0,
            failed: false,
            reply: [0; 36],
            card: false,
            write: false,
            at: 0,
            made: 0,
            used: 0,
            writes: 0,
        }
    }

    /// O PC reiniciou a conversa.
    pub fn reset(&mut self) {
        self.phase = Phase::Command;
        self.job = self.job.wrapping_add(1);
        self.card = false;
    }

    /// Mostra ao PC um cartão de `sectors` setores, como se ele tivesse acabado de ser posto.
    pub fn insert(&mut self, sectors: u32) {
        self.sectors = Some(sectors);
        self.changed = true;
    }

    /// Tira o cartão da vista do PC. `false`: há um comando no meio.
    pub fn remove(&mut self) -> bool {
        if !self.busy() {
            self.sectors = None;
        }
        self.sectors.is_none()
    }

    /// O PC está no meio de um comando.
    pub fn busy(&self) -> bool {
        self.phase != Phase::Command
    }

    /// Quantas gravações o PC já fez.
    pub fn writes(&self) -> u32 {
        self.writes
    }

    // ---- o lado do cartão

    /// A próxima leitura ou gravação do cartão, se já dá para fazer alguma.
    pub fn work(&self) -> Option<Work> {
        if !self.card {
            return None;
        }
        let next = if self.write { self.used } else { self.made };
        let left = (self.real / SECTOR).checked_sub(next * CHUNK_SECTORS)?;
        let ready = if self.write {
            self.used < self.made
        } else {
            self.made < self.used + SLOTS
        };
        (left > 0 && ready).then_some(Work {
            job: self.job,
            write: self.write,
            slot: next % SLOTS,
            at: self.at + (next * CHUNK_SECTORS) as u32,
            sectors: left.min(CHUNK_SECTORS),
        })
    }

    /// O cartão terminou `work`.
    pub fn done(&mut self, work: Work, ok: bool) {
        if work.job != self.job {
            return;
        }
        if !ok {
            self.failed = true;
            self.sense = Sense::CARD_FAILED;
        }
        if self.write {
            self.used += 1;
            self.finish();
        } else {
            self.made += 1;
        }
    }

    // ---- o lado da USB

    /// Um pacote do PC pode ser lido agora.
    pub fn wants_out(&self) -> bool {
        match self.phase {
            Phase::Command => true,
            Phase::Out => self.moved >= self.real || self.made < self.used + SLOTS,
            _ => false,
        }
    }

    /// Um pacote do PC, com [`Disk::wants_out`].
    pub fn out(&mut self, packet: &[u8], ring: &mut [[u8; CHUNK]]) {
        if self.phase == Phase::Command {
            return self.command(packet);
        }
        let keep = packet.len().min(self.real.saturating_sub(self.moved));
        let (slot, from) = (self.moved / CHUNK % SLOTS, self.moved % CHUNK);
        let slot = ring.get_mut(slot);
        if let Some(to) = slot.and_then(|s| s.get_mut(from..from + keep)) {
            to.copy_from_slice(&packet[..keep]);
        }
        self.moved += packet.len();
        if keep > 0 && (self.moved.is_multiple_of(CHUNK) || self.moved >= self.real) {
            self.made += 1;
        }
        self.finish();
    }

    /// Com tudo recebido e gravado, é a vez do estado.
    fn finish(&mut self) {
        if matches!(self.phase, Phase::Out | Phase::Finish) && self.moved >= self.host {
            self.phase = if self.used == self.made {
                Phase::Status
            } else {
                Phase::Finish
            };
        }
    }

    /// O próximo pacote para o PC, em `packet`; devolve o tamanho (0: nada por enquanto).
    pub fn next_in(&mut self, packet: &mut [u8; PACKET], ring: &[[u8; CHUNK]]) -> usize {
        match self.phase {
            Phase::In => {
                let n = PACKET.min(self.host - self.moved);
                let keep = n.min(self.real.saturating_sub(self.moved));
                packet.fill(0);
                let (chunk, from) = (self.moved / CHUNK, self.moved % CHUNK);
                if !self.card {
                    let from = self.moved.min(self.real);
                    packet[..keep].copy_from_slice(&self.reply[from..from + keep]);
                } else if keep > 0 {
                    if chunk >= self.made {
                        return 0;
                    }
                    packet[..keep].copy_from_slice(&ring[chunk % SLOTS][from..from + keep]);
                    if from + keep == CHUNK || self.moved + keep == self.real {
                        self.used += 1;
                    }
                }
                self.moved += n;
                if self.moved == self.host {
                    self.phase = Phase::Status;
                }
                n
            }
            Phase::Status => {
                if self.write && self.card && !self.failed {
                    self.writes = self.writes.wrapping_add(1);
                }
                let real = if self.failed { 0 } else { self.real };
                packet[..4].copy_from_slice(b"USBS");
                packet[4..8].copy_from_slice(&self.tag);
                packet[8..12].copy_from_slice(&((self.host - real) as u32).to_le_bytes());
                packet[12] = u8::from(self.failed);
                self.reset();
                13
            }
            _ => 0,
        }
    }

    /// O envelope de um comando: assinatura, etiqueta, tamanho e sentido dos dados, e o comando.
    fn command(&mut self, p: &[u8]) {
        if p.len() != 31 || &p[..4] != b"USBC" {
            return;
        }
        self.tag.copy_from_slice(&p[4..8]);
        self.host = u32::from_le_bytes([p[8], p[9], p[10], p[11]]) as usize;
        let to_host = p[12] & 0x80 != 0;
        (self.moved, self.real, self.made, self.used) = (0, 0, 0, 0);
        (self.failed, self.card, self.write) = (false, false, false);
        if let Err(sense) = self.scsi(&p[15..31]) {
            self.sense = sense;
            self.failed = true;
            (self.real, self.card) = (0, false);
        }
        // o sentido dos dados é o que o PC anunciou: se não é o do comando, nada vale
        if self.host > 0 && self.real > 0 && self.write == to_host {
            (self.real, self.card, self.failed) = (0, false, true);
            self.sense = Sense::BAD_FIELD;
        }
        self.phase = match (self.host, to_host) {
            (0, _) => Phase::Status,
            (_, true) => Phase::In,
            (_, false) => Phase::Out,
        };
    }

    fn scsi(&mut self, c: &[u8]) -> Result<(), Sense> {
        // estes dois respondem com ou sem cartão
        match c[0] {
            // REQUEST SENSE
            0x03 => {
                let Sense(key, code) = if self.changed && self.sectors.is_some() {
                    self.changed = false;
                    Sense::CHANGED
                } else {
                    core::mem::replace(&mut self.sense, Sense::NONE)
                };
                let mut r = [0; 18];
                (r[0], r[2], r[7], r[12]) = (0x70, key, 10, code);
                self.answer(&r);
                return Ok(());
            }
            // INQUIRY: um disco de mídia removível
            0x12 if c[1] & 1 == 0 => {
                self.answer(b"\x00\x80\x04\x02\x1f\x00\x00\x00pocketMSSD card         1.0 ");
                return Ok(());
            }
            0x12 => return Err(Sense::BAD_FIELD),
            _ => {}
        }
        let sectors = self.sectors.ok_or(Sense::NO_CARD)?;
        if core::mem::take(&mut self.changed) {
            return Err(Sense::CHANGED);
        }
        match c[0] {
            // TEST UNIT READY, PREVENT REMOVAL, VERIFY, SYNCHRONIZE CACHE
            0x00 | 0x1E | 0x2F | 0x35 => {}
            // START STOP UNIT: "ejetar" tira o cartão da vista
            0x1B => {
                if c[4] & 3 == 2 {
                    self.sectors = None;
                }
            }
            // MODE SENSE (6) e (10): nada de especial, e pode gravar
            0x1A => self.answer(&[3, 0, 0, 0]),
            0x5A => self.answer(&[0, 6, 0, 0, 0, 0, 0, 0]),
            // READ FORMAT CAPACITIES
            0x23 => {
                let mut r = [0, 0, 0, 8, 0, 0, 0, 0, 2, 0, 2, 0];
                r[4..8].copy_from_slice(&sectors.to_be_bytes());
                self.answer(&r);
            }
            // READ CAPACITY (10): o último setor e o tamanho deles
            0x25 => {
                let mut r = [0, 0, 0, 0, 0, 0, 2, 0];
                r[..4].copy_from_slice(&(sectors - 1).to_be_bytes());
                self.answer(&r);
            }
            // READ (10) e WRITE (10)
            0x28 | 0x2A => {
                let (at, n) = (be32(&c[2..6]), be32(&c[7..9]));
                if at.checked_add(n).is_none_or(|end| end > sectors) {
                    return Err(Sense::OUT_OF_RANGE);
                }
                self.at = at;
                self.write = c[0] == 0x2A;
                self.real = (n as usize * SECTOR).min(self.host / SECTOR * SECTOR);
                self.card = self.real > 0;
            }
            _ => return Err(Sense::BAD_COMMAND),
        }
        Ok(())
    }

    fn answer(&mut self, data: &[u8]) {
        self.reply[..data.len()].copy_from_slice(data);
        self.real = data.len().min(self.host);
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::boxed::Box;
    use std::vec;
    use std::vec::Vec;

    /// A placa e o PC: `card` é o cartão, e `slow` faz o cartão só andar quando a USB para.
    struct Bench {
        disk: Disk,
        ring: Box<Ring>,
        card: Vec<u8>,
        slow: bool,
        broken: bool,
    }

    impl Bench {
        fn new(sectors: usize, slow: bool) -> Self {
            let card = (0..sectors * SECTOR)
                .map(|i| (i / SECTOR * 7 + i) as u8)
                .collect();
            let mut disk = Disk::new();
            disk.insert(sectors as u32);
            Bench {
                disk,
                ring: Box::new([[0; CHUNK]; SLOTS]),
                card,
                slow,
                broken: false,
            }
        }

        /// Uma volta do laço principal; `false` se não havia o que fazer.
        fn card_turn(&mut self) -> bool {
            let Some(w) = self.disk.work() else {
                return false;
            };
            let at = w.at as usize * SECTOR..(w.at as usize + w.sectors) * SECTOR;
            let part = &mut self.ring[w.slot][..w.sectors * SECTOR];
            if w.write {
                self.card[at].copy_from_slice(part);
            } else {
                part.copy_from_slice(&self.card[at]);
            }
            self.disk.done(w, !self.broken);
            true
        }

        fn receive(&mut self) -> Vec<u8> {
            let mut p = [0; PACKET];
            loop {
                if !self.slow {
                    self.card_turn();
                }
                let n = self.disk.next_in(&mut p, &self.ring[..]);
                if n > 0 {
                    return p[..n].to_vec();
                }
                assert!(self.card_turn(), "a placa travou");
            }
        }

        fn send(&mut self, p: &[u8]) {
            while !self.disk.wants_out() {
                assert!(self.card_turn(), "a placa travou");
            }
            self.disk.out(p, &mut self.ring[..]);
        }

        /// Um comando inteiro: os dados que vieram, quanto não valeu e se falhou.
        fn run(&mut self, scsi: &[u8], host: usize, out: Option<&[u8]>) -> (Vec<u8>, u32, bool) {
            let mut p = [0; 31];
            p[..4].copy_from_slice(b"USBC");
            p[4..8].copy_from_slice(b"abcd");
            p[8..12].copy_from_slice(&(host as u32).to_le_bytes());
            p[12] = if out.is_none() { 0x80 } else { 0 };
            p[14] = scsi.len() as u8;
            p[15..15 + scsi.len()].copy_from_slice(scsi);
            self.send(&p);
            let mut data = vec![];
            if let Some(out) = out {
                assert_eq!(out.len(), host);
                out.chunks(PACKET).for_each(|p| self.send(p));
            } else {
                while data.len() < host {
                    data.extend(self.receive());
                }
            }
            let status = self.receive();
            assert_eq!((status.len(), &status[..8]), (13, &b"USBSabcd"[..]));
            assert!(!self.disk.busy());
            let left = u32::from_le_bytes(core::array::from_fn(|k| status[8 + k]));
            (data, left, status[12] != 0)
        }

        fn sense(&mut self) -> (u8, u8) {
            let (r, ..) = self.run(&[3, 0, 0, 0, 18, 0], 18, None);
            (r[2], r[12])
        }
    }

    fn transfer(code: u8, at: u32, sectors: u16) -> [u8; 10] {
        let (a, n) = (at.to_be_bytes(), sectors.to_be_bytes());
        [code, 0, a[0], a[1], a[2], a[3], 0, n[0], n[1], 0]
    }

    #[test]
    fn reads_and_writes_the_card() {
        for slow in [false, true] {
            let mut b = Bench::new(600, slow);
            assert_eq!(b.sense(), (6, 0x28));
            // mais que o anel inteiro, e sem terminar num bloco
            for (at, n) in [(0, 1), (3, 32), (40, 33), (10, 301)] {
                let len = usize::from(n) * SECTOR;
                let (data, left, failed) = b.run(&transfer(0x28, at, n), len, None);
                let at = at as usize * SECTOR;
                assert!(data == b.card[at..at + len] && left == 0 && !failed);
                let new: Vec<u8> = (0..len).map(|i| (i * 13 / 5) as u8).collect();
                let before = b.card.clone();
                let (_, left, failed) = b.run(&transfer(0x2A, at as u32 / 512, n), len, Some(&new));
                assert!(left == 0 && !failed && b.card[at..at + len] == new);
                assert!(b.card[..at] == before[..at] && b.card[at + len..] == before[at + len..]);
            }
            assert_eq!(b.disk.writes(), 4);
        }
    }

    #[test]
    fn answers_shorter_than_asked_are_padded() {
        let mut b = Bench::new(100, false);
        let (data, left, failed) = b.run(&[0x12, 0, 0, 0, 255, 0], 255, None);
        assert_eq!((data.len(), left, failed), (255, 255 - 36, false));
        assert_eq!(&data[8..16], b"pocketMS");
        b.sense();
        let (data, left, failed) = b.run(&[0x25; 1], 8, None);
        assert_eq!(
            (data, left, failed),
            (vec![0, 0, 0, 99, 0, 0, 2, 0], 0, false)
        );
    }

    #[test]
    fn says_when_the_card_is_away_or_changed() {
        let mut b = Bench::new(100, false);
        // a primeira coisa que o PC ouve é que o cartão é novo
        assert!(b.run(&[0], 0, None).2);
        assert_eq!(b.sense(), (6, 0x28));
        assert!(!b.run(&[0], 0, None).2);
        assert!(b.disk.remove());
        let card = b.card.clone();
        // sem cartão os dados do PC passam e não vão a lugar nenhum
        let (_, left, failed) = b.run(&transfer(0x2A, 5, 2), 1024, Some(&[9; 1024]));
        assert!(left == 1024 && failed && b.card == card && b.disk.writes() == 0);
        assert_eq!(b.sense(), (2, 0x3A));
        assert_eq!(b.sense(), (0, 0));
        // de volta, uma gravação pensada para o cartão de antes não vale
        b.disk.insert(100);
        assert!(b.run(&transfer(0x2A, 5, 2), 1024, Some(&[9; 1024])).2);
        assert!(b.card == card);
        assert!(!b.run(&transfer(0x2A, 5, 2), 1024, Some(&[9; 1024])).2);
    }

    #[test]
    fn refuses_what_it_cannot_do() {
        let mut b = Bench::new(100, false);
        b.sense();
        let (data, left, failed) = b.run(&transfer(0x28, 99, 2), 1024, None);
        assert!(data == [0; 1024] && left == 1024 && failed);
        assert_eq!(b.sense(), (5, 0x21));
        assert!(b.run(&[0xA1], 0, None).2);
        assert_eq!(b.sense(), (5, 0x20));
        // o sentido trocado: um pedido de leitura com dados vindo do PC
        assert!(b.run(&transfer(0x28, 0, 1), 512, Some(&[1; 512])).2);
        // o cartão falha no meio
        b.broken = true;
        assert!(b.run(&transfer(0x28, 0, 80), 40960, None).2);
        assert_eq!(b.sense(), (3, 0x11));
    }

    #[test]
    fn a_reset_drops_the_command() {
        let mut b = Bench::new(100, false);
        b.sense();
        let mut p = [0; 31];
        p[..4].copy_from_slice(b"USBC");
        (p[9], p[12]) = (2, 0x80);
        p[15..25].copy_from_slice(&transfer(0x28, 0, 1));
        b.send(&p);
        let old = b.disk.work();
        assert!(b.disk.busy() && !b.disk.remove() && old.is_some());
        b.disk.reset();
        if let Some(old) = old {
            b.disk.done(old, true);
        }
        assert!(!b.disk.busy() && b.disk.work().is_none());
        assert!(!b.run(&transfer(0x28, 0, 1), 512, None).2);
    }
}
