//! Cartão micro SD da placa por SPI1: SCK no GPIO 30, MOSI no 31, MISO no 40 e CS no 43 (esquema
//! da Waveshare). A rp235x-hal 0.3 não tem os GPIO 30-47 da RP2350B, então o SPI1 e os pinos são
//! programados direto nos registradores, como o vídeo. FAT16/FAT32 pela `embedded-sdmmc`.
//!
//! Os jogos vêm de `nes/` e `snes/` (`docs/frontend-and-sd.md`) e, por comodidade, da raiz do
//! cartão.
//!
//! shortcut: lista só os primeiros `MAX_GAMES` jogos e sem subpastas (o frontend ordena); as
//! subpastas e o índice em cache vêm depois (item 12 do mapa).

use crate::serial::log;
use core::convert::Infallible;
use core::ops::{ControlFlow, Range};
use embedded_hal::delay::DelayNs;
use embedded_hal::spi::{ErrorType, Operation, SpiDevice};
use embedded_sdmmc::sdcard::spi::AcquireOpts;
use embedded_sdmmc::{
    Block, BlockDevice, BlockIdx, DirEntry, Directory, LfnBuffer, Mode, SdCard, ShortFileName,
    TimeSource, Timestamp, VolumeIdx, VolumeManager,
};
use interface::catalog::{self, System};
use interface::longname;
use rp235x_hal::pac;

const PIN_SCK: usize = 30;
const PIN_MOSI: usize = 31;
const PIN_MISO: usize = 40;
const PIN_CS: usize = 43;
/// o CS no banco alto do SIO (GPIO 32-47)
const CS_BIT: u32 = 1 << (PIN_CS - 32);

pub const MAX_GAMES: usize = interface::menu::MAX_GAMES;
/// um sistema com muitos jogos não tira o lugar dos outros
const PER_SYSTEM: usize = MAX_GAMES / System::ALL.len();
/// a lista mostra uns 23 caracteres, já sem as etiquetas; o resto do nome não é guardado
pub const NAME_LEN: usize = 40;

/// Tira o SPI1 do reset. Chamar antes do núcleo 1 ligar: ele mexe no mesmo registrador.
pub fn unreset(resets: &pac::RESETS) {
    resets.reset().modify(|_, w| w.spi1().clear_bit());
    while resets.reset_done().read().spi1().bit_is_clear() {}
}

/// O SPI1 nos pinos do cartão, com o CS: é o "dispositivo SPI" que a `embedded-sdmmc` espera.
pub struct Spi<D> {
    peri_hz: u32,
    delay: D,
}

impl<D: DelayNs> Spi<D> {
    /// Liga o SPI1 a 400 kHz e manda os 74 pulsos de clock com o CS solto que o cartão pede antes
    /// do primeiro comando. O SPI1 já tem que estar fora do reset ([`unreset`]).
    fn new(peri_hz: u32, delay: D) -> Self {
        // SAFETY: o SPI1 e os GPIO 30, 31, 40 e 43 são só deste módulo, e o CS é mexido pelos
        // registradores atômicos de set/clear do SIO.
        unsafe {
            let p = pac::Peripherals::steal();
            // (pino, função: 1 = SPI, 5 = SIO, entrada com pull-up)
            for (gpio, func, input) in [
                (PIN_SCK, 1, false),
                (PIN_MOSI, 1, false),
                (PIN_MISO, 1, true),
                (PIN_CS, 5, false),
            ] {
                p.PADS_BANK0.gpio(gpio).write(|w| {
                    w.ie()
                        .bit(input)
                        .pue()
                        .bit(input)
                        .pde()
                        .clear_bit()
                        .od()
                        .clear_bit()
                        .iso()
                        .clear_bit()
                });
                p.IO_BANK0
                    .gpio(gpio)
                    .gpio_ctrl()
                    .write(|w| w.funcsel().bits(func));
            }
            p.SIO.gpio_hi_out_set().write(|w| w.bits(CS_BIT));
            p.SIO.gpio_hi_oe_set().write(|w| w.bits(CS_BIT));
            p.SPI1.sspcr1().write(|w| w.bits(0));
        }
        let mut spi = Spi { peri_hz, delay };
        spi.set_baud(400_000);
        // SAFETY: como acima.
        unsafe {
            pac::Peripherals::steal()
                .SPI1
                .sspcr1()
                .write(|w| w.bits(1 << 1))
        }; // SSE
        for _ in 0..10 {
            spi.xfer(0xFF);
        }
        spi
    }

    /// Clock mais próximo de `hz` sem passar: clk_peri / (pré-divisor par x (1 + SCR)), a conta
    /// do pico-sdk. Quadros de 8 bits, modo 0.
    fn set_baud(&mut self, hz: u32) {
        let f = u64::from(self.peri_hz);
        let mut prescale = 2u64;
        while prescale < 254 && f >= prescale * 256 * u64::from(hz) {
            prescale += 2;
        }
        let mut postdiv = 256u64;
        while postdiv > 1 && f / (prescale * (postdiv - 1)) <= u64::from(hz) {
            postdiv -= 1;
        }
        // SAFETY: o SPI1 é só deste módulo.
        unsafe {
            let spi = pac::Peripherals::steal().SPI1;
            spi.sspcpsr().write(|w| w.bits(prescale as u32));
            spi.sspcr0()
                .write(|w| w.bits((((postdiv - 1) as u32) << 8) | 7));
        }
    }

    #[inline(always)]
    fn xfer(&mut self, out: u8) -> u8 {
        // SAFETY: o SPI1 é só deste módulo.
        unsafe {
            let spi = pac::Peripherals::steal().SPI1;
            spi.sspdr().write(|w| w.bits(u32::from(out)));
            while spi.sspsr().read().rne().bit_is_clear() {}
            spi.sspdr().read().bits() as u8
        }
    }

    /// Troca `n` bytes com o cartão, com a fila do SPI cheia o tempo todo: `out` dá cada byte que vai
    /// e `take` recebe cada um que vem.
    fn stream(&mut self, n: usize, out: impl Fn(usize) -> u8, mut take: impl FnMut(usize, u8)) {
        // SAFETY: o SPI1 é só deste módulo.
        let spi = unsafe { pac::Peripherals::steal().SPI1 };
        let (mut sent, mut got) = (0, 0);
        while got < n {
            let state = spi.sspsr().read();
            // a fila de volta tem 8 lugares: mais que isso no ar se perderia
            if sent < n && sent - got < 8 && state.tnf().bit_is_set() {
                // SAFETY: como acima.
                spi.sspdr()
                    .write(|w| unsafe { w.bits(u32::from(out(sent))) });
                sent += 1;
            }
            if state.rne().bit_is_set() {
                take(got, spi.sspdr().read().bits() as u8);
                got += 1;
            }
        }
    }

    fn select(&mut self, on: bool) {
        // SAFETY: registradores atômicos de set/clear; o bit do CS é só deste módulo.
        unsafe {
            let sio = pac::Peripherals::steal().SIO;
            if on {
                sio.gpio_hi_out_clr().write(|w| w.bits(CS_BIT));
            } else {
                sio.gpio_hi_out_set().write(|w| w.bits(CS_BIT));
            }
        }
    }
}

impl<D> ErrorType for Spi<D> {
    type Error = Infallible;
}

impl<D: DelayNs> SpiDevice for Spi<D> {
    fn transaction(&mut self, operations: &mut [Operation<'_, u8>]) -> Result<(), Infallible> {
        self.select(true);
        for op in operations {
            match op {
                // o cartão quer o MOSI em 1 enquanto responde
                Operation::Read(buf) => self.stream(buf.len(), |_| 0xFF, |i, b| buf[i] = b),
                Operation::Write(buf) => self.stream(buf.len(), |i| buf[i], |_, _| {}),
                Operation::Transfer(read, write) => {
                    for i in 0..read.len().max(write.len()) {
                        let v = self.xfer(write.get(i).copied().unwrap_or(0xFF));
                        if let Some(r) = read.get_mut(i) {
                            *r = v;
                        }
                    }
                }
                Operation::TransferInPlace(buf) => buf.iter_mut().for_each(|b| *b = self.xfer(*b)),
                Operation::DelayNs(ns) => self.delay.delay_ns(*ns),
            }
        }
        self.select(false);
        Ok(())
    }
}

/// A placa não tem relógio: os arquivos só são lidos, e a data não entra em nada.
pub struct Clock;

impl TimeSource for Clock {
    fn get_timestamp(&self) -> Timestamp {
        Timestamp {
            year_since_1970: 56,
            zero_indexed_month: 0,
            zero_indexed_day: 0,
            hours: 0,
            minutes: 0,
            seconds: 0,
        }
    }
}

/// Um jogo do cartão: o nome para a tela e o nome 8.3 para abrir o arquivo.
#[derive(Clone)]
pub struct Game {
    pub system: System,
    name: [u8; NAME_LEN],
    len: u8,
    short: Option<ShortFileName>,
    pub size: u32,
    in_folder: bool,
}

impl Game {
    pub const EMPTY: Game = Game {
        system: System::Nes,
        name: [0; NAME_LEN],
        len: 0,
        short: None,
        size: 0,
        in_folder: false,
    };

    /// a pasta do jogo no cartão (vazio: a raiz)
    fn folder(&self) -> &'static str {
        if self.in_folder {
            self.system.folder()
        } else {
            ""
        }
    }

    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.len)]).unwrap_or("?")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// o jogo não cabe na memória reservada
    TooBig,
    /// o cartão não respondeu ou o arquivo sumiu
    Card,
}

type Sd<D> = SdCard<Spi<D>, D>;

type Dir<'a, D> = Directory<'a, Sd<D>, Clock, 4, 4, 1>;

/// Onde o sistema de arquivos tem cada parte, em setores do cartão.
#[derive(Clone, Copy)]
struct Layout {
    fat: u32,
    /// o setor do grupo 2, o primeiro
    data: u32,
    per_cluster: u32,
    fat32: bool,
}

pub struct Card<D: DelayNs> {
    volumes: VolumeManager<Sd<D>, Clock>,
    sectors: u32,
    layout: Layout,
}

fn le16(b: &[u8], at: usize) -> u32 {
    u32::from(b[at]) | u32::from(b[at + 1]) << 8
}

fn le32(b: &[u8], at: usize) -> u32 {
    le16(b, at) | le16(b, at + 2) << 16
}

impl<D: DelayNs + Copy> Card<D> {
    /// Inicia o cartão e confere se a primeira partição é FAT. `None` sem cartão ou sem FAT (o
    /// motivo vai para o log).
    pub fn open(peri_hz: u32, delay: D) -> Option<Self> {
        // Sem cartão cada tentativa espera 0,3 s pela resposta. Com as 50 do padrão eram 15 s, e
        // a rede de segurança do `main.rs` reiniciava a placa em BOOTSEL aos 8.
        let options = AcquireOpts {
            acquire_retries: 5,
            ..AcquireOpts::default()
        };
        let sd = SdCard::new_with_options(Spi::new(peri_hz, delay), delay, options);
        let sectors = match sd.num_bytes() {
            Ok(n) => {
                log!("sd: cartao de {} MB", n >> 20);
                (n / 512) as u32
            }
            Err(e) => {
                log!("sd: sem cartao ({:?})", e);
                return None;
            }
        };
        // iniciado a 400 kHz; daqui em diante a 24 MHz (metade do clk_peri, que vem do PLL da USB)
        sd.spi(|spi| spi.set_baud(25_000_000));
        let volumes = VolumeManager::new(sd, Clock);
        if let Err(e) = volumes.open_volume(VolumeIdx(0)) {
            log!("sd: a primeira particao nao e FAT16/FAT32 ({:?})", e);
            return None;
        }
        let mut card = Card {
            volumes,
            sectors,
            layout: Layout {
                fat: 0,
                data: 0,
                per_cluster: 1,
                fat32: true,
            },
        };
        // a biblioteca já conferiu que é um FAT
        let start = le32(&card.sector(0)?, 0x1BE + 8);
        let b = card.sector(start)?;
        let (fat16, fat32) = (le16(&b, 22), le32(&b, 36));
        let fat = start + le16(&b, 14);
        let fats = u32::from(b[16]) * if fat16 != 0 { fat16 } else { fat32 };
        card.layout = Layout {
            fat,
            data: fat + fats + (le16(&b, 17) * 32).div_ceil(512),
            per_cluster: u32::from(b[13]).max(1),
            fat32: fat16 == 0,
        };
        Some(card)
    }

    fn sector(&self, at: u32) -> Option<[u8; 512]> {
        let mut block = [Block::new()];
        self.read_sectors(at, &mut block)
            .then_some(block[0].contents)
    }

    /// Lê o arquivo da entrada `entry` para `buf`, que tem o tamanho dele. A biblioteca lê um setor
    /// por vez; aqui cada trecho seguido do cartão vem num pedido só, umas quatro vezes mais rápido.
    fn read_whole(&self, entry: &DirEntry, buf: &mut [u8]) -> Option<()> {
        let Layout {
            fat,
            data,
            per_cluster,
            fat32,
        } = self.layout;
        let raw = self.sector(entry.entry_block.0)?;
        let raw = &raw[entry.entry_offset as usize..];
        let high = if fat32 { le16(raw, 20) } else { 0 };
        let mut cluster = le16(raw, 26) | high << 16;
        let (mut table, mut table_at) = ([0; 512], u32::MAX);
        let mut got = 0;
        while got < buf.len() {
            // até onde os grupos vêm em seguida, em no máximo 64 KB: de vez em quando o cartão demora
            // segundos, e a placa tem que dizer que está viva antes dos 8 s da rede de segurança
            crate::alive();
            let (first, mut sectors) = (cluster, 0);
            while cluster == first + sectors / per_cluster
                && sectors < 128
                && got + (sectors as usize) * 512 < buf.len()
            {
                // fora do disco: o arquivo acabou antes da hora, ou a tabela está estragada
                if cluster < 2 || cluster > self.sectors / per_cluster {
                    return None;
                }
                sectors += per_cluster;
                let at = cluster * if fat32 { 4 } else { 2 };
                if table_at != at / 512 {
                    table_at = at / 512;
                    table = self.sector(fat + table_at)?;
                }
                let at = at as usize % 512;
                cluster = if fat32 {
                    le32(&table, at) & 0x0FFF_FFFF
                } else {
                    le16(&table, at)
                };
            }
            let part = &mut buf[got..];
            let len = part.len().min(sectors as usize * 512);
            let part = &mut part[..len];
            let (whole, rest) = part.split_at_mut(len / 512 * 512);
            let at = data + (first - 2) * per_cluster;
            const { assert!(size_of::<Block>() == 512 && align_of::<Block>() == 1) };
            // SAFETY: um `Block` são os 512 bytes de um setor, sem alinhamento.
            let blocks = unsafe {
                core::slice::from_raw_parts_mut(whole.as_mut_ptr().cast::<Block>(), len / 512)
            };
            if !blocks.is_empty() && !self.read_sectors(at, blocks) {
                return None;
            }
            if !rest.is_empty() {
                let last = self.sector(at + (len / 512) as u32)?;
                rest.copy_from_slice(&last[..rest.len()]);
            }
            got += len;
        }
        Some(())
    }

    pub fn sectors(&self) -> u32 {
        self.sectors
    }

    /// Setores do cartão inteiro, para o PC (`disk.rs`). O `device` também esquece o setor que a
    /// `embedded-sdmmc` tinha guardado, que o PC pode ter mudado.
    pub fn read_sectors(&self, at: u32, to: &mut [Block]) -> bool {
        self.volumes.device(|sd| sd.read(to, BlockIdx(at)).is_ok())
    }

    pub fn write_sectors(&self, at: u32, from: &[Block]) -> bool {
        self.volumes
            .device(|sd| sd.write(from, BlockIdx(at)).is_ok())
    }

    /// Enche `games` com os jogos da pasta de cada sistema e da raiz; devolve quantos achou.
    pub fn list(&self, games: &mut [Game; MAX_GAMES]) -> usize {
        let Ok(volume) = self.volumes.open_volume(VolumeIdx(0)) else {
            return 0;
        };
        let Ok(root) = volume.open_root_dir() else {
            return 0;
        };
        let mut n = 0;
        for system in System::ALL {
            let room = &mut games[..n + PER_SYSTEM];
            if let Ok(folder) = root.open_dir(system.folder()) {
                n = scan(&folder, system, true, room, n);
            }
            n = scan(&root, system, false, room, n);
        }
        n
    }

    /// Lê o jogo inteiro para `space`, que começa num múltiplo de 8 KB, e o devolve. Os 512 bytes
    /// do copiador, que alguns arquivos de SNES têm na frente, ficam antes desse múltiplo e de fora.
    pub fn load(&self, game: &Game, space: &'static mut [u8]) -> Result<&'static [u8], LoadError> {
        let size = game.size as usize;
        let header = match game.system {
            System::Snes => snes_core::cart::copier_header(size),
            _ => 0,
        };
        let start = header.next_multiple_of(0x2000) - header;
        let buf = space
            .get_mut(start..start + size)
            .ok_or(LoadError::TooBig)?;
        let short = game.short.ok_or(LoadError::Card)?;
        let entry = self.in_dir(game.folder(), |dir| dir.find_directory_entry(short).ok());
        let entry = entry.filter(|e| e.size == game.size);
        self.read_whole(&entry.ok_or(LoadError::Card)?, buf)
            .ok_or(LoadError::Card)?;
        Ok(&buf[header..])
    }
}

/// Um arquivo de [`HOME`] que existe (ou pode existir) e não deu para ler.
#[derive(Debug)]
pub struct ReadError;

/// A pasta da placa no cartão: ajustes e saves. Os nomes nela são 8.3.
const HOME: &str = "PMISTER";

impl<D: DelayNs + Copy> Card<D> {
    /// Abre uma pasta (vazio: a raiz) para `f`. `None` também se ela não existe.
    fn in_dir<T>(&self, folder: &str, f: impl FnOnce(&Dir<D>) -> Option<T>) -> Option<T> {
        let volume = self.volumes.open_volume(VolumeIdx(0)).ok()?;
        let root = volume.open_root_dir().ok()?;
        if folder.is_empty() {
            f(&root)
        } else {
            f(&root.open_dir(folder).ok()?)
        }
    }

    /// Lê `name` de [`HOME`] para `buf` e devolve o tamanho; `Ok(None)` se não existe. Com erro
    /// (o cartão falhou, ou não cabe) quem chama não deve gravar por cima.
    pub fn read(&self, name: &str, buf: &mut [u8]) -> Result<Option<usize>, ReadError> {
        let volume = self
            .volumes
            .open_volume(VolumeIdx(0))
            .map_err(|_| ReadError)?;
        let root = volume.open_root_dir().map_err(|_| ReadError)?;
        let home = match root.open_dir(HOME) {
            Ok(home) => home,
            Err(embedded_sdmmc::Error::NotFound) => return Ok(None),
            Err(_) => return Err(ReadError),
        };
        match home.find_directory_entry(name) {
            Ok(entry) => {
                let size = entry.size as usize;
                let buf = buf.get_mut(..size).ok_or(ReadError)?;
                self.read_whole(&entry, buf).ok_or(ReadError)?;
                Ok(Some(size))
            }
            Err(embedded_sdmmc::Error::NotFound) => Ok(None),
            Err(_) => Err(ReadError),
        }
    }

    /// Grava `data` em `name` dentro de [`HOME`].
    pub fn write(&self, name: &str, data: &[u8]) -> bool {
        self.make_home()
            && self
                .in_dir(HOME, |home| {
                    let file = home
                        .open_file_in_dir(name, Mode::ReadWriteCreateOrTruncate)
                        .ok()?;
                    file.write(data).ok()?;
                    file.close().ok()
                })
                .is_some()
    }

    fn make_home(&self) -> bool {
        self.in_dir("", |root| {
            if root.open_dir(HOME).is_err() {
                root.make_dir_in_dir(HOME).ok()?;
            }
            Some(())
        })
        .is_some()
    }

    // ---- os saves

    /// Procura o save do jogo de soma `id`: ao lado da ROM, com o nome dela, ou na pasta da placa,
    /// onde eles ficavam antes. O que ainda está lá vai para o lado da ROM.
    pub fn find_save(&self, game: Option<&Game>, id: u32) -> Save {
        let mut base = *b"00000000";
        for (k, b) in base.iter_mut().enumerate() {
            *b = b"0123456789ABCDEF"[(id >> (28 - 4 * k) & 15) as usize];
        }
        let mut save = Save {
            base,
            rom: game.and_then(|g| Some((g.folder(), g.short?))),
            found: None,
        };
        save.found = self.save_beside(&save);
        if save.found.is_none() {
            let short = save.short();
            let old = self.in_dir(HOME, |home| home.find_directory_entry(short).ok());
            if let Some(old) = old {
                save.found = Some((HOME, short));
                if self.place(&mut save, Some(&old)) {
                    log!("save: foi da pasta {} para o lado da rom", HOME);
                }
            }
        }
        save
    }

    /// O save que está ao lado da ROM, se há um: o que tem o nome dela (o PC pode tê-lo posto ali)
    /// ou o que a placa fez antes de alguém trocar o nome da ROM.
    fn save_beside(&self, save: &Save) -> Option<(&'static str, ShortFileName)> {
        let (folder, _) = save.rom?;
        let mut buf = [0; 256];
        let wanted = self.long_save_name(save, &mut buf)?;
        let (mut named, mut made) = (None, None);
        self.each(folder, |entry, long| {
            if long.is_some_and(|l| l.eq_ignore_ascii_case(wanted)) {
                named = Some(entry.name);
                return ControlFlow::Break(());
            }
            if entry.name == save.short() {
                made = Some(entry.name);
            }
            ControlFlow::Continue(())
        })?;
        Some((folder, named.or(made)?))
    }

    /// "Nome da ROM.sav"
    fn long_save_name<'a>(&self, save: &Save, out: &'a mut [u8; 256]) -> Option<&'a str> {
        let (folder, rom) = save.rom?;
        let (mut name, mut len) = ([0; 256], 0);
        self.each(folder, |entry, long| {
            if entry.name != rom {
                return ControlFlow::Continue(());
            }
            let mut short = [0; 12];
            let long = long.unwrap_or_else(|| plain(&entry.name, &mut short));
            name[..long.len()].copy_from_slice(long.as_bytes());
            len = long.len();
            ControlFlow::Break(())
        })?;
        longname::save_name(core::str::from_utf8(&name[..len]).ok()?, out).filter(|_| len > 0)
    }

    /// Passa pelos arquivos de uma pasta, com o nome longo de cada um, se tem.
    fn each(
        &self,
        folder: &str,
        f: impl FnMut(&DirEntry, Option<&str>) -> ControlFlow<()>,
    ) -> Option<()> {
        let mut storage = [0u8; 256];
        let mut lfn = LfnBuffer::new(&mut storage);
        self.in_dir(folder, |dir| dir.iterate_dir_lfn(&mut lfn, f).ok())
    }

    /// Cria o arquivo do save ao lado da ROM, vazio ou, com `old`, com os dados do arquivo antigo,
    /// que sai de onde estava.
    ///
    /// A biblioteca só cria nomes 8.3. As entradas do nome longo têm que vir seguidas na pasta, logo
    /// antes da do arquivo: daqui saem arquivos vazios, um por lugar livre, até haver uma sequência
    /// que chegue, e as entradas deles viram as do nome e a do save.
    fn place(&self, save: &mut Save, old: Option<&DirEntry>) -> bool {
        /// tentativas até desistir: uma pasta com muitos buracos de arquivos apagados
        const MOST: usize = 64;
        let Some((folder, _)) = save.rom else {
            return false;
        };
        let mut buf = [0; 256];
        let mut short = *b"00000000SAV";
        short[..8].copy_from_slice(&save.base);
        let mut entries = [[0; 32]; longname::MOST];
        let Some(parts) = self
            .long_save_name(save, &mut buf)
            .and_then(|name| longname::entries(name, &short, &mut entries))
        else {
            return false;
        };
        let spare = |k: usize| {
            let mut name = *b"PM00.TMP";
            (name[2], name[3]) = (b'0' + (k / 10) as u8, b'0' + (k % 10) as u8);
            name
        };
        let mut places = [(0u32, 0usize); longname::MOST + 1];
        let (mut run, mut made) = (0, 0);
        let placed = self
            .in_dir(folder, |dir| {
                while run <= parts && made < MOST {
                    let name = spare(made);
                    let name = core::str::from_utf8(&name).ok()?;
                    made += 1;
                    let file = dir.open_file_in_dir(name, Mode::ReadWriteCreateOrTruncate);
                    file.ok()?.close().ok()?;
                    let e = dir.find_directory_entry(name).ok()?;
                    let at = (e.entry_block.0, e.entry_offset as usize);
                    let next = |(block, offset)| {
                        at == (block, offset + 32) || at == (block + 1, 0) && offset == 480
                    };
                    run = if run > 0 && next(places[run - 1]) {
                        run + 1
                    } else {
                        1
                    };
                    places[run - 1] = at;
                }
                (run > parts).then_some(())
            })
            .and_then(|()| {
                // a entrada do arquivo por último: sem ela as outras não valem nada
                let from = match old {
                    Some(old) => Some(self.sector(old.entry_block.0)?),
                    None => None,
                };
                for k in 0..=parts {
                    let (block, offset) = places[k];
                    let mut sector = [Block::new()];
                    sector[0].contents = self.sector(block)?;
                    let entry = &mut sector[0].contents[offset..offset + 32];
                    if k < parts {
                        entry.copy_from_slice(&entries[k]);
                    } else {
                        if let (Some(from), Some(old)) = (from, old) {
                            let at = old.entry_offset as usize;
                            entry.copy_from_slice(&from[at..at + 32]);
                        }
                        entry[11] = 0x20; // um arquivo comum
                        entry[..11].copy_from_slice(&short);
                    }
                    if !self.write_sectors(block, &sector) {
                        return None;
                    }
                }
                self.save_beside(save)
            });
        // o que sobrou dos arquivos vazios
        let kept = if placed.is_some() { parts + 1 } else { 0 };
        self.in_dir(folder, |dir| {
            for k in 0..made - kept {
                let name = spare(k);
                let _ = dir.delete_entry_in_dir(core::str::from_utf8(&name).ok()?);
            }
            Some(())
        });
        if placed.is_none() {
            log!("save: nao deu para criar ao lado da rom");
            return false;
        }
        // os dados já são do arquivo novo: do antigo sai só a entrada
        if let (Some(_), Some((at, name))) = (old, save.found) {
            self.in_dir(at, |dir| dir.delete_entry_in_dir(name).ok());
        }
        save.found = placed;
        true
    }

    /// Lê o save para `ram`. `Ok(false)`: ainda não há nada gravado. Com erro (não deu para ler, ou
    /// o tamanho é outro) quem chama não deve gravar por cima.
    pub fn read_save(&self, save: &Save, ram: &mut [u8]) -> Result<bool, ReadError> {
        let Some((folder, name)) = save.found else {
            return Ok(false);
        };
        let entry = self
            .in_dir(folder, |dir| dir.find_directory_entry(name).ok())
            .ok_or(ReadError)?;
        // criado, e a placa desligou antes de gravar
        if entry.size == 0 {
            return Ok(false);
        }
        if entry.size as usize != ram.len() {
            return Err(ReadError);
        }
        self.read_whole(&entry, ram).map(|()| true).ok_or(ReadError)
    }

    /// Grava os `bytes` do save, por cima do que está lá: o tamanho é sempre o mesmo, e desligar no
    /// meio não o deixa vazio. Um save novo vai inteiro.
    pub fn write_save(&self, save: &mut Save, data: &[u8], bytes: Range<usize>) -> bool {
        if save.found.is_none() && !self.place(save, None) {
            if !self.make_home() {
                return false;
            }
            save.found = Some((HOME, save.short()));
        }
        let Some((folder, name)) = save.found else {
            return false;
        };
        self.in_dir(folder, |dir| {
            let file = dir
                .open_file_in_dir(name, Mode::ReadWriteCreateOrAppend)
                .ok()?;
            let whole = file.length() as usize == data.len();
            let bytes = if whole { bytes.clone() } else { 0..data.len() };
            file.seek_from_start(bytes.start as u32).ok()?;
            file.write(&data[bytes]).ok()?;
            file.close().ok()
        })
        .is_some()
    }
}

/// O arquivo do save de um jogo.
pub struct Save {
    /// o nome curto dele, sem a extensão: a soma de verificação da ROM
    base: [u8; 8],
    /// a pasta da ROM e o nome dela; `None` se ela não veio do cartão
    rom: Option<(&'static str, ShortFileName)>,
    /// a pasta e o nome do arquivo, se ele existe
    found: Option<(&'static str, ShortFileName)>,
}

impl Save {
    /// ainda não há arquivo no cartão
    pub fn is_new(&self) -> bool {
        self.found.is_none()
    }

    fn short(&self) -> ShortFileName {
        let mut name = *b"00000000.SAV";
        name[..8].copy_from_slice(&self.base);
        let name = core::str::from_utf8(&name).unwrap_or("");
        // INFALLIBLE: oito dígitos e "SAV" são sempre um nome 8.3
        ShortFileName::create_from_str(name).unwrap_or(ShortFileName::this_dir())
    }
}

impl core::fmt::Display for Save {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self.found {
            Some((folder, name)) => write!(f, "{folder}/{name}"),
            None => f.write_str("sem arquivo"),
        }
    }
}

/// O nome 8.3 como se escreve, BASE.EXT.
fn plain<'a>(name: &ShortFileName, out: &'a mut [u8; 12]) -> &'a str {
    let (base, ext) = (name.base_name(), name.extension());
    out[..base.len()].copy_from_slice(base);
    out[base.len()] = b'.';
    out[base.len() + 1..base.len() + 1 + ext.len()].copy_from_slice(ext);
    core::str::from_utf8(&out[..base.len() + 1 + ext.len()]).unwrap_or("")
}

/// Acrescenta a `games`, a partir da posição `n`, os jogos de `system` de uma pasta.
fn scan<B: BlockDevice>(
    dir: &Directory<'_, B, Clock, 4, 4, 1>,
    system: System,
    in_folder: bool,
    games: &mut [Game],
    mut n: usize,
) -> usize {
    let mut storage = [0u8; 256];
    let mut lfn = LfnBuffer::new(&mut storage);
    let _ = dir.iterate_dir_lfn(&mut lfn, |entry, long| {
        if n >= games.len() {
            return ControlFlow::Break(());
        }
        let a = entry.attributes;
        if a.is_directory() || a.is_volume() || a.is_hidden() {
            return ControlFlow::Continue(());
        }
        // o nome longo, se o arquivo tem um; senão o 8.3 (BASE.EXT)
        let mut short = [0u8; 12];
        let name = match long {
            Some(long) => long,
            None => plain(&entry.name, &mut short),
        };
        if !catalog::accepts(system, name) {
            return ControlFlow::Continue(());
        }
        let shown = catalog::display_name(system, name, false);
        let shown = &shown[..shown.floor_char_boundary(NAME_LEN)];
        let game = &mut games[n];
        game.system = system;
        game.name[..shown.len()].copy_from_slice(shown.as_bytes());
        game.len = shown.len() as u8;
        game.short = Some(entry.name);
        game.size = entry.size;
        game.in_folder = in_folder;
        n += 1;
        ControlFlow::Continue(())
    });
    n
}
