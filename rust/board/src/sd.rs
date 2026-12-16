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
use core::ops::ControlFlow;
use embedded_hal::delay::DelayNs;
use embedded_hal::spi::{ErrorType, Operation, SpiDevice};
use embedded_sdmmc::sdcard::spi::AcquireOpts;
use embedded_sdmmc::{
    Block, BlockDevice, BlockIdx, Directory, LfnBuffer, Mode, SdCard, ShortFileName, TimeSource,
    Timestamp, VolumeIdx, VolumeManager,
};
use interface::catalog::{self, System};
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
                Operation::Read(buf) => buf.iter_mut().for_each(|b| *b = self.xfer(0xFF)),
                Operation::Write(buf) => buf.iter().for_each(|&b| {
                    self.xfer(b);
                }),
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

pub struct Card<D: DelayNs> {
    volumes: VolumeManager<Sd<D>, Clock>,
    sectors: u32,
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
        Some(Card { volumes, sectors })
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
        let short = game.short.as_ref().ok_or(LoadError::Card)?;
        let card = |_| LoadError::Card;
        let volume = self.volumes.open_volume(VolumeIdx(0)).map_err(card)?;
        let root = volume.open_root_dir().map_err(card)?;
        let folder;
        let dir = if game.in_folder {
            folder = root.open_dir(game.system.folder()).map_err(card)?;
            &folder
        } else {
            &root
        };
        let file = dir.open_file_in_dir(short, Mode::ReadOnly).map_err(card)?;
        // em pedaços de 64 KB: de vez em quando uma leitura demora segundos, e a placa tem que dizer
        // que está viva antes dos 8 s da rede de segurança (`main.rs`)
        let mut got = 0;
        while got < size {
            crate::alive();
            match file.read(&mut buf[got..size.min(got + 0x1_0000)]) {
                Ok(0) | Err(_) => return Err(LoadError::Card),
                Ok(n) => got += n,
            }
        }
        Ok(&buf[header..])
    }
}

/// Um arquivo de [`HOME`] que existe (ou pode existir) e não deu para ler.
#[derive(Debug)]
pub struct ReadError;

/// A pasta da placa no cartão: ajustes e saves. Os nomes nela são 8.3.
const HOME: &str = "PMISTER";

impl<D: DelayNs + Copy> Card<D> {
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
        let file = match home.open_file_in_dir(name, Mode::ReadOnly) {
            Ok(file) => file,
            Err(embedded_sdmmc::Error::NotFound) => return Ok(None),
            Err(_) => return Err(ReadError),
        };
        let size = file.length() as usize;
        let buf = buf.get_mut(..size).ok_or(ReadError)?;
        let mut got = 0;
        while got < size {
            match file.read(&mut buf[got..]) {
                Ok(0) | Err(_) => return Err(ReadError),
                Ok(n) => got += n,
            }
        }
        Ok(Some(size))
    }

    /// Grava `data` em `name` dentro de [`HOME`]. Com `in_place` escreve por cima, sem zerar o
    /// arquivo antes (um save tem tamanho fixo, e desligar no meio não o deixa vazio).
    pub fn write(&self, name: &str, data: &[u8], in_place: bool) -> bool {
        let done = || -> Option<()> {
            let volume = self.volumes.open_volume(VolumeIdx(0)).ok()?;
            let root = volume.open_root_dir().ok()?;
            if root.open_dir(HOME).is_err() {
                root.make_dir_in_dir(HOME).ok()?;
            }
            let home = root.open_dir(HOME).ok()?;
            let mode = if in_place {
                Mode::ReadWriteCreateOrAppend
            } else {
                Mode::ReadWriteCreateOrTruncate
            };
            let file = home.open_file_in_dir(name, mode).ok()?;
            file.seek_from_start(0).ok()?;
            file.write(data).ok()?;
            file.close().ok()
        };
        done().is_some()
    }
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
            None => {
                let (base, ext) = (entry.name.base_name(), entry.name.extension());
                short[..base.len()].copy_from_slice(base);
                short[base.len()] = b'.';
                short[base.len() + 1..base.len() + 1 + ext.len()].copy_from_slice(ext);
                core::str::from_utf8(&short[..base.len() + 1 + ext.len()]).unwrap_or("")
            }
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
