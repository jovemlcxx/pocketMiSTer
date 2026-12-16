//! Navegação do frontend (`docs/frontend-and-sd.md`, seção 3): a tela de agora, o item marcado,
//! favoritos, recentes, os ajustes e o menu dentro do jogo. Sem hardware: quem usa passa os
//! botões seguros a cada quadro e desenha o que `draw` mandar. A placa e os testes do PC rodam o
//! mesmo código.
//!
//! O que vai para o cartão sai de [`Menu::save`] e volta por [`Menu::load`].

use crate::background::Style;
use crate::canvas::Canvas;
use crate::catalog::{Item, ListPos, System};
use crate::lang::{Language, Texts};
use crate::screens::{self, Folder, Home, LegendItem};
use core::fmt::{self, Write};

use crate::canvas;
use crate::sound::Cue;
use crate::theme::{self, SCHEMES};
use crate::video::{Monitor, SCANLINES, h_active, pixel_width};

/// Botões no formato do controle do SNES, como os controles da placa entregam (1 = apertado).
pub mod button {
    pub const B: u16 = 1 << 0;
    pub const Y: u16 = 1 << 1;
    pub const SELECT: u16 = 1 << 2;
    pub const START: u16 = 1 << 3;
    pub const UP: u16 = 1 << 4;
    pub const DOWN: u16 = 1 << 5;
    pub const LEFT: u16 = 1 << 6;
    pub const RIGHT: u16 = 1 << 7;
    pub const A: u16 = 1 << 8;
    pub const X: u16 = 1 << 9;
    pub const L: u16 = 1 << 10;
    pub const R: u16 = 1 << 11;
}

use button::{A, B, DOWN, L, LEFT, R, RIGHT, SELECT, START, UP, Y};

/// Quantos jogos a lista guarda, de todos os sistemas; favoritos e recentes são posições nela.
pub const MAX_GAMES: usize = 512;
/// recentes guardados
const RECENT: usize = 10;
/// itens visíveis numa lista: o passo do esquerda/direita
const PAGE: usize = 11;
/// os sistemas, depois Favoritos e Recentes
const HOME_ITEMS: usize = System::ALL.len() + 2;
/// cores, fundo, idioma, monitor, pixel perfeito, scanlines e overclock
const SETTINGS_ITEMS: usize = 7;

/// o relógio do overclock, como aparece nos ajustes (`MODES` no `clock.rs` da placa)
pub const OVERCLOCK: &str = "336 MHz";

/// Segurar um direcional repete: depois de 20 quadros, um passo a cada 6.
#[derive(Clone, Copy)]
struct Keys {
    prev: u16,
    hold: u32,
    /// o som do que foi apertado da última vez, até alguém o tocar
    cue: Option<Cue>,
}

impl Keys {
    /// os botões que já estão seguros só contam depois de soltos
    const IGNORE_HELD: Keys = Keys {
        prev: u16::MAX,
        hold: 0,
        cue: None,
    };

    /// Os botões que valem neste quadro: os que acabaram de descer e as repetições.
    fn press(&mut self, held: u16) -> u16 {
        const ARROWS: u16 = UP | DOWN | LEFT | RIGHT;
        let fresh = held & !self.prev;
        self.hold = if held & ARROWS != 0 && held == self.prev {
            self.hold.saturating_add(1)
        } else {
            0
        };
        self.prev = held;
        let repeat = self.hold > 20 && self.hold.is_multiple_of(6);
        let pressed = fresh | if repeat { held & ARROWS } else { 0 };
        self.cue = Cue::of(pressed).or(self.cue);
        pressed
    }
}

/// Cima e baixo num menu de `n` itens, dando a volta nas pontas.
fn turn(i: usize, dir: isize, n: usize) -> usize {
    (i as isize + dir).rem_euclid(n as isize) as usize
}

fn up_down(sel: usize, p: u16, n: usize) -> usize {
    let mut s = sel;
    if p & UP != 0 {
        s = (s + n - 1) % n;
    }
    if p & DOWN != 0 {
        s = (s + 1) % n;
    }
    s
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    /// a posição em `System::ALL`
    System(usize),
    Favorites,
    Recent,
}

impl View {
    /// a posição da lista em [`Menu::lists`], que é também a do item dela na tela inicial
    fn slot(self) -> usize {
        match self {
            View::System(k) => k,
            View::Favorites => System::ALL.len(),
            View::Recent => System::ALL.len() + 1,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Home,
    List(View),
    Settings,
}

/// O frontend fora do jogo.
pub struct Menu {
    pub lang: Language,
    /// esquema de cores, posição em `theme::SCHEMES`
    pub scheme: usize,
    pub style: Style,
    /// formato do monitor: quem mostra a tela aperta a imagem para ela ficar 4:3 nele
    pub monitor: Monitor,
    /// o relógio mais alto da placa. Trocar pede um reinício, que é de quem roda o menu.
    pub overclock: bool,
    /// cada ponto do NES num bloco de 2x2 da saída (`video::game_width`)
    pub pixel_perfect: bool,
    /// mostra os 8 pontos de cada lado da imagem, que a TV de tubo escondia e onde muitos jogos
    /// deixam sujeira da rolagem
    /// o nível das scanlines, índice de `video::SCANLINES`; 0 = sem elas
    pub scanlines: usize,
    screen: Screen,
    /// para onde o B volta dos ajustes
    back: Screen,
    home: usize,
    /// item marcado em cada lista (os sistemas, favoritos, recentes)
    lists: [ListPos; HOME_ITEMS],
    setting: usize,
    favorite: [bool; MAX_GAMES],
    recent: [u16; RECENT],
    recent_len: usize,
    keys: Keys,
    /// algo que vai para o cartão mudou (ver [`Menu::take_dirty`])
    dirty: bool,
}

impl Default for Menu {
    fn default() -> Self {
        Menu {
            lang: Language::default(),
            scheme: 0,
            style: Style::Landscape,
            monitor: Monitor::Standard,
            overclock: false,
            pixel_perfect: false,
            dirty: false,
            scanlines: 0,
            screen: Screen::Home,
            back: Screen::Home,
            home: 0,
            lists: [ListPos::default(); HOME_ITEMS],
            setting: 0,
            favorite: [false; MAX_GAMES],
            recent: [0; RECENT],
            recent_len: 0,
            keys: Keys::IGNORE_HELD,
        }
    }
}

/// Uma lista montada: a posição em `games` de cada item, na ordem da tela.
struct List {
    index: [u16; MAX_GAMES],
    len: usize,
}

impl List {
    const EMPTY: List = List {
        index: [0; MAX_GAMES],
        len: 0,
    };

    fn order(&self) -> &[u16] {
        &self.index[..self.len]
    }

    fn push(&mut self, i: usize) {
        self.index[self.len] = i as u16;
        self.len += 1;
    }
}

impl Menu {
    /// A lista `v`: os jogos de um sistema, os favoritos (na ordem do catálogo) ou os recentes (o
    /// último primeiro). Enche a lista de quem chama: devolvê-la por valor a copiava na pilha,
    /// que na placa é pequena.
    fn list(&self, v: View, games: &[Item], l: &mut List) {
        let total = games.len().min(MAX_GAMES);
        match v {
            View::Recent => {
                for &i in &self.recent[..self.recent_len] {
                    if usize::from(i) < total {
                        l.push(usize::from(i));
                    }
                }
            }
            View::System(k) => {
                let of_system = |&i: &usize| games[i].system == System::ALL[k];
                (0..total).filter(of_system).for_each(|i| l.push(i));
            }
            View::Favorites => {
                (0..total)
                    .filter(|&i| self.favorite[i])
                    .for_each(|i| l.push(i));
            }
        }
    }

    /// Um quadro do menu com os botões seguros `held`. Devolve o jogo escolhido (posição em
    /// `games`).
    /// O som a tocar pelo que [`Menu::input`] recebeu, uma vez só.
    pub fn take_cue(&mut self) -> Option<Cue> {
        self.keys.cue.take()
    }

    pub fn input(&mut self, held: u16, games: &[Item]) -> Option<usize> {
        let p = self.keys.press(held);
        match self.screen {
            Screen::Home => {
                self.home = up_down(self.home, p, HOME_ITEMS);
                if p & SELECT != 0 {
                    self.open_settings();
                } else if p & (A | START) != 0 {
                    self.screen = Screen::List(match self.home.checked_sub(System::ALL.len()) {
                        None => View::System(self.home),
                        Some(0) => View::Favorites,
                        Some(_) => View::Recent,
                    });
                }
            }
            Screen::List(v) => {
                let mut list = List::EMPTY;
                self.list(v, games, &mut list);
                let n = list.len;
                let pos = &mut self.lists[v.slot()];
                // a lista pode ter encolhido (favorito desmarcado)
                pos.sel = pos.sel.min(n.saturating_sub(1));
                if n > 0 {
                    if p & UP != 0 {
                        pos.step(-1, n, PAGE);
                    }
                    if p & DOWN != 0 {
                        pos.step(1, n, PAGE);
                    }
                    if p & LEFT != 0 {
                        pos.page(-1, n, PAGE);
                    }
                    if p & RIGHT != 0 {
                        pos.page(1, n, PAGE);
                    }
                    if p & L != 0 {
                        pos.jump_letter(games, list.order(), -1, PAGE);
                    }
                    if p & R != 0 {
                        pos.jump_letter(games, list.order(), 1, PAGE);
                    }
                }
                let game = (n > 0).then(|| usize::from(list.index[pos.sel]));
                if p & B != 0 {
                    self.screen = Screen::Home;
                } else if p & SELECT != 0 {
                    self.open_settings();
                } else if let Some(g) = game {
                    if p & Y != 0 {
                        self.favorite[g] = !self.favorite[g];
                        self.dirty = true;
                    }
                    if p & (A | START) != 0 {
                        return Some(g);
                    }
                }
            }
            Screen::Settings => {
                self.setting = up_down(self.setting, p, SETTINGS_ITEMS);
                // o A só confirma coisas: valor se troca com as setas
                if p & RIGHT != 0 {
                    self.change(1);
                } else if p & LEFT != 0 {
                    self.change(-1);
                }
                if p & (B | SELECT) != 0 {
                    self.screen = self.back;
                }
            }
        }
        None
    }

    fn open_settings(&mut self) {
        self.back = self.screen;
        self.screen = Screen::Settings;
    }

    /// Troca o valor do ajuste marcado pelo seguinte (`dir` = 1) ou pelo anterior (-1).
    fn change(&mut self, dir: isize) {
        let next = |i: usize, n: usize| turn(i, dir, n);
        self.dirty = true;
        match self.setting {
            0 => self.scheme = next(self.scheme, SCHEMES.len()),
            1 => {
                let k = Style::ALL
                    .iter()
                    .position(|&s| s == self.style)
                    .unwrap_or(0);
                self.style = Style::ALL[next(k, Style::ALL.len())];
            }
            2 => {
                self.lang = match self.lang {
                    Language::PtBr => Language::En,
                    Language::En => Language::PtBr,
                }
            }
            3 => {
                let k = Monitor::ALL
                    .iter()
                    .position(|&m| m == self.monitor)
                    .unwrap_or(0);
                self.monitor = Monitor::ALL[next(k, Monitor::ALL.len())];
            }
            4 => {
                self.pixel_perfect = !self.pixel_perfect;
                // onde ele só cabe na linha do overclock, ligar um liga o outro: a placa já mostra
                // o aviso de reinício, em vez de só dizer que falta o overclock
                let fits = |overclock| pixel_width(self.monitor, h_active(overclock)).is_some();
                if self.pixel_perfect && !fits(false) && fits(true) {
                    self.overclock = true;
                }
            }
            5 => self.scanlines = next(self.scanlines, SCANLINES.len()),
            _ => self.overclock = !self.overclock,
        }
    }

    /// em 21:9 o pixel perfeito só cabe na linha mais larga do overclock (`video::pixel_width`)
    fn pixel_perfect_name(&self, tx: &Texts) -> &'static str {
        let fits = pixel_width(self.monitor, h_active(self.overclock)).is_some();
        match (self.pixel_perfect, fits) {
            (false, _) => tx.off,
            (true, true) => tx.on,
            (true, false) => tx.needs_overclock,
        }
    }

    /// Liga o overclock, para quem abriu um jogo que só roda com ele.
    pub fn set_overclock(&mut self) {
        self.overclock = true;
        self.dirty = true;
    }

    /// Troca o nível das scanlines, para o menu do jogo.
    fn turn_scanlines(&mut self, dir: isize) {
        self.scanlines = turn(self.scanlines, dir, SCANLINES.len());
        self.dirty = true;
    }
    /// Os ajustes num número, para eles passarem por um reinício da placa. O overclock fica de
    /// fora: quem sabe em que relógio ela voltou é ela.
    pub fn pack(&self) -> u32 {
        let style = Style::ALL.iter().position(|&s| s == self.style);
        let monitor = Monitor::ALL.iter().position(|&m| m == self.monitor);
        u32::from_le_bytes([
            self.scheme as u8,
            style.unwrap_or(0) as u8,
            self.scanlines as u8,
            u8::from(self.lang == Language::En)
                | u8::from(self.pixel_perfect) << 1
                | (monitor.unwrap_or(0) as u8) << 2,
        ])
    }

    /// Põe de volta os ajustes de [`Menu::pack`].
    pub fn unpack(&mut self, packed: u32) {
        let [scheme, style, scanlines, flags] = packed.to_le_bytes().map(usize::from);
        let monitor = flags >> 2 & 3;
        self.pixel_perfect = flags & 2 != 0;
        self.scheme = scheme % SCHEMES.len();
        self.style = Style::ALL[style % Style::ALL.len()];
        self.scanlines = scanlines.min(SCANLINES.len() - 1);
        self.monitor = Monitor::ALL[monitor % Monitor::ALL.len()];
        self.lang = if flags & 1 != 0 {
            Language::En
        } else {
            Language::PtBr
        };
    }

    /// Desenha uma mensagem nas cores, no fundo e no idioma escolhidos. As cores entram a cada vez:
    /// um jogo, ou a tentativa de abrir um, pode ter trocado as da tela.
    pub fn message(&self, t: &mut Canvas, title: &str, lines: &[&str], items: &[LegendItem]) {
        self.colors(t);
        let side = self.lang.texts().games;
        screens::message(t, &self.style, title, side, lines, items);
    }

    fn colors(&self, t: &mut Canvas) {
        theme::apply(&mut t.palette, &SCHEMES[self.scheme % SCHEMES.len()]);
    }

    /// Desenha a tela de agora; `version` vai no canto da tela inicial.
    pub fn draw(&self, t: &mut Canvas, games: &[Item], version: &str) {
        let tx = self.lang.texts();
        self.colors(t);
        match self.screen {
            Screen::Home => {
                let system = |s: System| Home::System {
                    system: s,
                    games: Some(games.iter().filter(|g| g.system == s).count()),
                };
                let [nes, snes] = System::ALL.map(system);
                let items = [nes, snes, Home::Fixed(tx.favorites), Home::Fixed(tx.recent)];
                screens::home(t, &self.style, &items, self.home, version, tx);
            }
            Screen::List(v) => {
                let mut list = List::EMPTY;
                self.list(v, games, &mut list);
                let (system, subfolder) = match v {
                    View::System(k) => (Some(System::ALL[k]), None),
                    View::Favorites => (None, Some(tx.favorites)),
                    View::Recent => (None, Some(tx.recent)),
                };
                let folder = Folder {
                    system,
                    subfolder,
                    items: games,
                    order: list.order(),
                    sel: self.lists[v.slot()].sel.min(list.len.saturating_sub(1)),
                    top: self.lists[v.slot()].top,
                    strip_tags: true,
                };
                let favorite = |i: &Item| self.is_favorite(games, i);
                screens::games(t, &self.style, &folder, favorite, tx);
            }
            Screen::Settings => {
                let scheme = &SCHEMES[self.scheme % SCHEMES.len()];
                let (style_pt, style_en) = self.style.name();
                let (scheme_name, style_name) = match self.lang {
                    Language::PtBr => (scheme.name_pt, style_pt),
                    Language::En => (scheme.name_en, style_en),
                };
                let items = [
                    (tx.colors, scheme_name),
                    (tx.background, style_name),
                    (tx.lang, tx.lang_name),
                    (tx.monitor, self.monitor.name()),
                    (tx.pixel_perfect, self.pixel_perfect_name(tx)),
                    (tx.scanlines, SCANLINES[self.scanlines]),
                    (
                        tx.overclock,
                        if self.overclock { OVERCLOCK } else { tx.off },
                    ),
                ];
                screens::settings(t, &self.style, &items, self.setting, tx);
            }
        }
    }

    fn is_favorite(&self, games: &[Item], item: &Item) -> bool {
        games
            .iter()
            .position(|g| core::ptr::eq(g, item))
            .is_some_and(|k| k < MAX_GAMES && self.favorite[k])
    }

    /// O jogo `game` (posição em `games`) abriu: vai para o começo dos recentes.
    pub fn played(&mut self, game: usize) {
        self.dirty = true;
        let g = game as u16;
        let n = self.recent_len;
        let k = self.recent[..n]
            .iter()
            .position(|&r| r == g)
            .unwrap_or(n.min(RECENT - 1));
        self.recent.copy_within(0..k, 1);
        self.recent[0] = g;
        if k == n {
            self.recent_len = (n + 1).min(RECENT);
        }
    }

    /// Algo mudou desde o último [`Menu::take_dirty`].
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// `true` uma vez depois de cada mudança de ajuste, favorito ou recente.
    pub fn take_dirty(&mut self) -> bool {
        core::mem::take(&mut self.dirty)
    }

    /// Os ajustes, os favoritos e os recentes em texto, uma chave por linha:
    /// o arquivo que vai para o cartão.
    pub fn save(&self, games: &[Item], out: &mut impl Write) -> fmt::Result {
        let lang = if self.lang == Language::En {
            "en"
        } else {
            "pt-br"
        };
        writeln!(out, "language = {lang}")?;
        writeln!(out, "colors = {}", SCHEMES[self.scheme].name_en)?;
        writeln!(out, "background = {}", self.style.name().1)?;
        writeln!(out, "monitor = {}", self.monitor.name())?;
        let pixel = if self.pixel_perfect { "yes" } else { "no" };
        writeln!(out, "pixel_perfect = {pixel}")?;
        writeln!(out, "scanlines = {}", SCANLINES[self.scanlines])?;
        let overclock = if self.overclock { "yes" } else { "no" };
        writeln!(out, "overclock = {overclock}")?;
        for (game, _) in games.iter().zip(&self.favorite).filter(|(_, f)| **f) {
            writeln!(out, "favorite = {}/{}", game.system.folder(), game.name)?;
        }
        // o mais antigo primeiro: é a ordem em que `load` os põe de volta
        for &i in self.recent[..self.recent_len].iter().rev() {
            if let Some(game) = games.get(usize::from(i)) {
                writeln!(out, "recent = {}/{}", game.system.folder(), game.name)?;
            }
        }
        Ok(())
    }

    /// Põe de volta o que [`Menu::save`] escreveu. Chave ou valor que não conhece fica como está.
    pub fn load(&mut self, text: &str, games: &[Item]) {
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let is = |name: &str| name.eq_ignore_ascii_case(value);
            // "snes/Nome"; sem a pasta, como era quando só havia NES, vale o primeiro com o nome
            let game = || {
                let named = |g: &Item| {
                    let rest = value.strip_prefix(g.system.folder());
                    let rest = rest.and_then(|r| r.strip_prefix('/'));
                    rest.unwrap_or(value) == g.name
                };
                games.iter().take(MAX_GAMES).position(named)
            };
            match key.trim() {
                "language" if is("en") => self.lang = Language::En,
                "language" if is("pt-br") => self.lang = Language::PtBr,
                "colors" => {
                    if let Some(i) = SCHEMES.iter().position(|s| is(s.name_en)) {
                        self.scheme = i;
                    }
                }
                "background" => {
                    if let Some(&s) = Style::ALL.iter().find(|s| is(s.name().1)) {
                        self.style = s;
                    }
                }
                "monitor" => {
                    if let Some(&m) = Monitor::ALL.iter().find(|m| is(m.name())) {
                        self.monitor = m;
                    }
                }
                "pixel_perfect" => self.pixel_perfect = is("yes"),
                "overclock" => self.overclock = is("yes"),
                "scanlines" => {
                    if let Some(i) = SCANLINES.iter().position(|&s| is(s)) {
                        self.scanlines = i;
                    }
                }
                "favorite" => {
                    if let Some(g) = game() {
                        self.favorite[g] = true;
                    }
                }
                "recent" => {
                    if let Some(g) = game() {
                        self.played(g);
                    }
                }
                _ => {}
            }
        }
        self.dirty = false;
    }

    /// A lista de jogos é outra: `text` é o [`Menu::save`] com a de antes. O que ainda ia para o
    /// cartão continua a ir.
    pub fn reload(&mut self, text: &str, games: &[Item]) {
        let dirty = self.dirty;
        self.favorite = [false; MAX_GAMES];
        self.recent_len = 0;
        self.load(text, games);
        self.dirty = dirty;
    }

    /// Os botões seguros agora só contam depois de soltos (voltando de um jogo, por exemplo).
    pub fn ignore_held(&mut self) {
        self.keys = Keys::IGNORE_HELD;
    }
}

/// O que escolheram no menu do jogo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameAction {
    Resume,
    Reset,
    /// as scanlines mudaram na prévia: o menu continua aberto
    Scanlines,
    Quit,
}

const GAME_OPTIONS: [GameAction; 4] = [
    GameAction::Resume,
    GameAction::Reset,
    GameAction::Scanlines,
    GameAction::Quit,
];

/// Menu dentro do jogo (Select + Start): continuar, reset, scanlines e voltar à lista. B e Start
/// continuam.
pub struct GameMenu {
    sel: usize,
    /// confirmaram as scanlines: a lista saiu da frente do jogo, e só a faixa do ajuste fica
    adjusting: bool,
    keys: Keys,
}

impl Default for GameMenu {
    fn default() -> Self {
        GameMenu {
            sel: 0,
            adjusting: false,
            keys: Keys::IGNORE_HELD,
        }
    }
}

impl GameMenu {
    /// O A em "Scanlines" abre a prévia sobre o jogo ([`GameMenu::preview`]). Nela as setas para
    /// os lados trocam o nível em `menu`, e o A ou o B voltam para a lista.
    pub fn input(&mut self, held: u16, menu: &mut Menu) -> Option<GameAction> {
        let p = self.keys.press(held);
        if p & START != 0 {
            return Some(GameAction::Resume);
        }
        if self.adjusting {
            if p & (A | B) != 0 {
                self.adjusting = false;
                return None;
            }
            let dir = isize::from(p & RIGHT != 0) - isize::from(p & LEFT != 0);
            if dir == 0 {
                return None;
            }
            menu.turn_scanlines(dir);
            return Some(GameAction::Scanlines);
        }
        if p & B != 0 {
            return Some(GameAction::Resume);
        }
        self.sel = up_down(self.sel, p, GAME_OPTIONS.len());
        if p & A == 0 {
            return None;
        }
        match GAME_OPTIONS[self.sel] {
            GameAction::Scanlines => {
                self.adjusting = true;
                None
            }
            a => Some(a),
        }
    }

    /// Com um ajuste de imagem confirmado, o menu sai da frente: quem chama mostra o quadro do jogo
    /// pelo caminho do jogo, com o shader valendo, e [`GameMenu::draw_preview`] escreve nele.
    /// O som a tocar pelo que [`GameMenu::input`] recebeu, uma vez só.
    pub fn take_cue(&mut self) -> Option<Cue> {
        self.keys.cue.take()
    }

    pub fn preview(&self) -> bool {
        self.adjusting
    }

    /// A faixa do ajuste nas últimas linhas do quadro parado `fb`, com o preto e a cor do texto no
    /// formato dele.
    pub fn draw_preview<P: Copy>(&self, fb: &mut [[P; 256]], black: P, ink: P, menu: &Menu) {
        let tx = menu.lang.texts();
        let top = fb.len() - 32;
        for row in &mut fb[top..top + 16] {
            row[8..248].fill(black);
        }
        for (x, s) in [
            (12, tx.scanlines),
            (108, "<"),
            (120, SCANLINES[menu.scanlines]),
            (234, ">"),
        ] {
            canvas::game_text(fb, x, top + 4, s, ink);
        }
    }

    /// O menu por cima do quadro do jogo que quem chama já pôs em `t` ([`Canvas::nes_image`]), ou de
    /// uma cor que marca o que é jogo ([`Canvas::overlay`]),
    /// nas cores e no idioma de `menu`. O quadro em volta não ganha efeito nenhum: as scanlines
    /// escolhidas valem para a tela toda.
    pub fn draw(&self, t: &mut Canvas, game: &str, menu: &Menu) {
        let tx = menu.lang.texts();
        menu.colors(t);
        let options = GAME_OPTIONS.map(|a| match a {
            GameAction::Scanlines => (label(a, tx), SCANLINES[menu.scanlines]),
            _ => (label(a, tx), ""),
        });
        screens::game_menu(t, game, &options, self.sel, tx);
    }
}

fn label(a: GameAction, tx: &Texts) -> &'static str {
    match a {
        GameAction::Resume => tx.resume,
        GameAction::Reset => tx.reset,
        GameAction::Scanlines => tx.scanlines,
        GameAction::Quit => tx.quit_to_menu,
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::catalog::Kind;

    fn game(name: &str) -> Item<'_> {
        Item {
            system: System::Nes,
            name,
            tipo: Kind::Game {
                size: 40976,
                warning: None,
            },
        }
    }

    /// Aperta e solta cada botão, um quadro de cada; devolve o último jogo escolhido.
    fn tap(m: &mut Menu, games: &[Item], buttons: &[u16]) -> Option<usize> {
        let mut got = m.input(0, games);
        for &b in buttons {
            got = m.input(b, games).or(got);
            got = m.input(0, games).or(got);
        }
        got
    }

    const NAMES: [&str; 6] = [
        "Zelda",
        "Contra",
        "Battletoads",
        "Kirby",
        "Metroid",
        "Rygar",
    ];

    /// o menu não põe o próprio efeito no jogo em volta dele: só as scanlines escolhidas
    #[test]
    fn game_menu_leaves_the_game_around_it_untouched() {
        let mut t = Canvas::default();
        t.nes_image(&[[0x21; 256]; 240]);
        GameMenu::default().draw(&mut t, "Jogo", &Menu::default());
        for (x, y) in [(0, 0), (1, 0), (319, 0), (0, 239), (319, 239)] {
            assert_eq!(t.px[y][x], 0x21, "({x},{y})");
        }
    }

    /// no SNES o jogo em volta do menu sai com as cores dele, todas, e o menu não perde nada no
    /// corte para 256 colunas
    #[test]
    fn game_menu_over_the_snes_frame_keeps_its_colors() {
        const KEY: u8 = 255;
        let mut t = Canvas::default();
        t.clear(KEY);
        GameMenu::default().draw(
            &mut t,
            "Super Mario RPG - Legend of the Seven",
            &Menu::default(),
        );
        for rows in [224, 239] {
            let game: std::vec::Vec<[u16; 256]> = (0..rows)
                .map(|y| core::array::from_fn(|x| ((y * 256 + x) & 0x7FFF) as u16))
                .collect();
            let mut out = std::vec![[0u16; 256]; rows];
            t.overlay(KEY, &game, out.iter_mut().map(|l| &mut l[..]), |c| {
                t.bgr555(c)
            });
            let top = (240 - rows) / 2;
            let mut menu = 0;
            for (y, line) in t.px.iter().enumerate() {
                for (x, &c) in line.iter().enumerate() {
                    let seen = (32..288).contains(&x) && (top..top + rows).contains(&y);
                    assert!(c == KEY || seen, "o menu passa do quadro em ({x},{y})");
                    if seen && c == KEY {
                        assert_eq!(out[y - top][x - 32], game[y - top][x - 32]);
                    }
                    menu += usize::from(c != KEY);
                }
            }
            assert!(menu > 1000);
            // o jogo aparece dos dois lados do painel
            assert_eq!((out[100][0], out[100][255]), (game[100][0], game[100][255]));
        }
    }

    #[test]
    fn home_list_and_play() {
        let games = NAMES.map(game);
        let mut m = Menu::default();
        // o A que já estava seguro não conta
        assert_eq!(m.input(A, &games), None);
        assert_eq!(m.screen, Screen::Home);
        assert_eq!(tap(&mut m, &games, &[A]), None);
        assert_eq!(m.screen, Screen::List(View::System(0)));
        assert_eq!(tap(&mut m, &games, &[DOWN, A]), Some(1));
        // o B volta, e a lista inicial só tem o que abre: passar do último dá a volta
        tap(&mut m, &games, &[B]);
        assert_eq!(m.screen, Screen::Home);
        tap(&mut m, &games, &[DOWN; HOME_ITEMS]);
        assert_eq!(m.home, 0);
    }

    #[test]
    fn messages_use_the_chosen_colors() {
        for (scheme, colors) in SCHEMES.iter().enumerate() {
            let menu = Menu {
                scheme,
                ..Menu::default()
            };
            // a tela como um jogo recusado a deixa: com as cores padrão
            let mut t = Canvas::default();
            menu.message(&mut t, "Jogo", &["Chip SA-1"], &[]);
            let mut wanted = theme::default_palette();
            theme::apply(&mut wanted, colors);
            // o papel de parede põe as dele
            let of_scheme = |k: &usize| wanted[*k] != [0; 3];
            assert!(
                (0..256)
                    .filter(of_scheme)
                    .all(|k| t.palette[k] == wanted[k])
            );
        }
    }

    #[test]
    fn favorites_and_recent() {
        let games = NAMES.map(game);
        let mut m = Menu::default();
        // marca o 5º e depois o 2º; os favoritos saem na ordem da lista
        tap(
            &mut m,
            &games,
            &[A, DOWN, DOWN, DOWN, DOWN, Y, UP, UP, UP, Y, B],
        );
        tap(&mut m, &games, &[DOWN, DOWN, A]);
        assert_eq!(m.screen, Screen::List(View::Favorites));
        assert_eq!(tap(&mut m, &games, &[A]), Some(1));
        assert_eq!(tap(&mut m, &games, &[DOWN, A]), Some(4));
        // desmarcar na própria lista de favoritos encolhe a lista sem sair dela
        assert_eq!(tap(&mut m, &games, &[Y, A]), Some(1));
        // recentes: o último aberto primeiro, sem repetir
        tap(&mut m, &games, &[B, DOWN, A]);
        assert_eq!(m.screen, Screen::List(View::Recent));
        assert_eq!(tap(&mut m, &games, &[A]), None);
        for g in [2, 0, 2] {
            m.played(g);
        }
        assert_eq!(&m.recent[..m.recent_len], &[2, 0]);
        assert_eq!(tap(&mut m, &games, &[A]), Some(2));
        assert_eq!(tap(&mut m, &games, &[DOWN, A]), Some(0));
        for g in 0..15 {
            m.played(g);
        }
        assert_eq!(m.recent_len, RECENT);
        assert_eq!(m.recent[0], 14);
        assert_eq!(m.recent[RECENT - 1], 5);
    }

    /// cada sistema mostra só os jogos dele, e os favoritos juntam os dois
    #[test]
    fn each_system_has_its_list() {
        extern crate std;
        use std::string::String;
        let mut games = NAMES.map(game);
        for g in &mut games[4..] {
            g.system = System::Snes;
        }
        // o mesmo nome nos dois sistemas
        games[5].name = games[1].name;
        let mut m = Menu::default();
        tap(&mut m, &games, &[A, DOWN, Y, B, DOWN, A]);
        assert_eq!(m.screen, Screen::List(View::System(1)));
        assert_eq!(tap(&mut m, &games, &[A]), Some(4));
        assert_eq!(tap(&mut m, &games, &[DOWN, Y, A]), Some(5));
        assert_eq!(tap(&mut m, &games, &[DOWN, A]), Some(4));
        assert_eq!(tap(&mut m, &games, &[B, DOWN, A, A]), Some(1));
        assert_eq!(tap(&mut m, &games, &[DOWN, A]), Some(5));
        let mut text = String::new();
        m.save(&games, &mut text).unwrap();
        let mut back = Menu::default();
        back.load(&text, &games);
        assert_eq!(back.favorite, m.favorite);
        // o arquivo de quando só havia NES não tinha a pasta
        let mut old = Menu::default();
        old.load("favorite = Contra", &games);
        assert!(old.favorite[1] && !old.favorite[5]);
    }

    #[test]
    fn holding_repeats() {
        let games = NAMES.map(game);
        let mut m = Menu::default();
        tap(&mut m, &games, &[A]);
        for _ in 0..40 {
            m.input(DOWN, &games);
        }
        // 1 passo ao apertar e repetições nos quadros 25, 31 e 37
        assert_eq!(m.lists[0].sel, 4);
    }

    #[test]
    fn cursor_walks_and_list_scrolls_past_the_edge() {
        const MANY: [&str; 14] = [
            "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n",
        ];
        let games = MANY.map(game);
        let mut m = Menu::default();
        tap(&mut m, &games, &[A]);
        // a seleção desce pela página parada...
        tap(&mut m, &games, &[DOWN; 10]);
        assert_eq!(m.lists[0], ListPos { sel: 10, top: 0 });
        // ...e a lista só rola quando ela passa da última linha
        tap(&mut m, &games, &[DOWN]);
        assert_eq!(m.lists[0], ListPos { sel: 11, top: 1 });
        tap(&mut m, &games, &[UP]);
        assert_eq!(m.lists[0], ListPos { sel: 10, top: 1 });
    }

    #[test]
    fn monitor_setting_cycles() {
        let games = NAMES.map(game);
        let mut m = Menu::default();
        // nos ajustes, o monitor é o quarto item
        tap(&mut m, &games, &[SELECT, DOWN, DOWN, DOWN, RIGHT]);
        assert_eq!(m.monitor, Monitor::Wide);
        tap(&mut m, &games, &[RIGHT, RIGHT]);
        assert_eq!(m.monitor, Monitor::Standard);
        tap(&mut m, &games, &[LEFT]);
        assert_eq!(m.monitor, Monitor::Ultrawide);
    }

    /// ajustes, favoritos e recentes vão para o texto do cartão e voltam
    #[test]
    fn settings_favorites_and_recents_round_trip_as_text() {
        extern crate std;
        use std::string::String;
        let games = NAMES.map(game);
        let mut m = Menu {
            lang: Language::En,
            scheme: 2,
            style: Style::Plain,
            monitor: Monitor::Wide,
            pixel_perfect: true,
            scanlines: 37,
            overclock: true,
            ..Menu::default()
        };
        m.favorite[4] = true;
        m.played(5);
        m.played(2);
        assert!(m.take_dirty() && !m.take_dirty());
        let mut text = String::new();
        m.save(&games, &mut text).unwrap();
        let mut back = Menu::default();
        back.load(&text, &games);
        let mut again = String::new();
        back.save(&games, &mut again).unwrap();
        assert_eq!(again, text);
        assert_eq!(back.pack(), m.pack());
        assert!(back.overclock);
        assert!(back.favorite[4] && back.recent[..back.recent_len] == [2, 5]);
        // lixo no arquivo não muda nada nem derruba
        back.load(
            "colors = nada\n???\nrecent = nao existe\nscanlines = 999",
            &games,
        );
        assert_eq!(back.pack(), m.pack());
    }

    /// o overclock liga e desliga, e os outros ajustes passam por um reinício
    #[test]
    fn overclock_and_settings_survive_a_restart() {
        let games = NAMES.map(game);
        let mut m = Menu::default();
        tap(&mut m, &games, &[SELECT, UP, RIGHT]);
        assert!(m.overclock);
        tap(&mut m, &games, &[LEFT]);
        assert!(!m.overclock);
        // os outros seis: cada um num valor que não é o primeiro
        for _ in 0..6 {
            tap(&mut m, &games, &[UP, LEFT]);
        }
        let mut after = Menu::default();
        after.unpack(m.pack());
        assert_eq!(after.scheme, SCHEMES.len() - 1);
        assert_eq!(after.style, Style::Plain);
        assert_eq!(after.lang, Language::En);
        assert_eq!(after.monitor, Monitor::Ultrawide);
        assert_eq!(after.scanlines, SCANLINES.len() - 1);
        assert!(after.pixel_perfect);
        // um número qualquer não derruba o menu
        after.unpack(u32::MAX);
        after.draw(&mut Canvas::default(), &games, "");
    }

    #[test]
    fn settings_change_and_go_back() {
        let games = NAMES.map(game);
        let mut m = Menu::default();
        tap(&mut m, &games, &[A, SELECT]);
        assert_eq!(m.screen, Screen::Settings);
        tap(&mut m, &games, &[RIGHT, DOWN, RIGHT, DOWN, LEFT, B]);
        assert_eq!(m.scheme, 1);
        assert_eq!(m.style, Style::Starry);
        assert_eq!(m.lang, Language::En);
        // o B volta para onde os ajustes foram abertos
        assert_eq!(m.screen, Screen::List(View::System(0)));
        // o ajuste marcado fica onde estava; para trás volta ao primeiro esquema
        tap(&mut m, &games, &[SELECT, UP, UP, LEFT]);
        assert_eq!(m.scheme, 0);
        tap(&mut m, &games, &[LEFT]);
        assert_eq!(m.scheme, SCHEMES.len() - 1);
    }

    #[test]
    fn game_menu_choices() {
        let m = &mut Menu::default();
        let mut g = GameMenu::default();
        // o Select + Start que abriu o menu ainda está seguro
        assert_eq!(g.input(SELECT | START, m), None);
        assert_eq!(g.input(0, m), None);
        assert_eq!(g.input(DOWN, m), None);
        assert_eq!(g.input(0, m), None);
        assert_eq!(g.input(A, m), Some(GameAction::Reset));
        g.input(0, m);
        g.input(DOWN, m);
        g.input(0, m);
        // só passar pelas scanlines não abre a prévia nem troca nada; o A abre, e o B volta à lista
        assert!(!g.preview());
        g.input(RIGHT, m);
        assert_eq!(m.scanlines, 0);
        g.input(0, m);
        assert_eq!(g.input(A, m), None);
        assert!(g.preview());
        g.input(0, m);
        assert_eq!(g.input(B, m), None);
        assert!(!g.preview());
        g.input(0, m);
        g.input(A, m);
        g.input(0, m);
        assert_eq!(g.input(RIGHT, m), Some(GameAction::Scanlines));
        assert_eq!(m.scanlines, 1);
        assert!(g.preview());
        let mut g = GameMenu::default();
        g.input(0, m);
        g.input(UP, m);
        g.input(0, m);
        assert_eq!(g.input(A, m), Some(GameAction::Quit));
        g.input(0, m);
        assert_eq!(g.input(B, m), Some(GameAction::Resume));
    }

    #[test]
    fn turning_pixel_perfect_on_in_21x9_turns_overclock_on() {
        let games = NAMES.map(game);
        let mut m = Menu {
            monitor: Monitor::Ultrawide,
            ..Menu::default()
        };
        // ajustes, sobe do primeiro item ao último e mais dois: pixel perfeito
        tap(&mut m, &games, &[SELECT, UP, UP, UP, RIGHT]);
        assert!(m.pixel_perfect && m.overclock);
        // em 4:3 ele cabe na linha comum: o overclock fica como está
        let mut m = Menu {
            monitor: Monitor::Standard,
            ..Menu::default()
        };
        tap(&mut m, &games, &[SELECT, UP, UP, UP, RIGHT]);
        assert!(m.pixel_perfect && !m.overclock);
    }

    #[test]
    fn pixel_perfect_asks_for_overclock_in_21x9() {
        let mut m = Menu::default();
        let tx = m.lang.texts();
        assert_eq!(m.pixel_perfect_name(tx), tx.off);
        m.pixel_perfect = true;
        assert_eq!(m.pixel_perfect_name(tx), tx.on);
        m.monitor = Monitor::Ultrawide;
        assert_eq!(m.pixel_perfect_name(tx), tx.needs_overclock);
        m.overclock = true;
        assert_eq!(m.pixel_perfect_name(tx), tx.on);
    }

    /// toda tela desenha a moldura (o cabeçalho na cor da barra), com e sem jogos
    #[test]
    fn draws_every_screen() {
        let games = NAMES.map(game);
        let none: [Item; 0] = [];
        let steps: [&[u16]; 6] = [
            &[],
            &[A],
            &[Y, B, DOWN, A],
            &[B, DOWN, A],
            &[B, DOWN, A],
            &[SELECT],
        ];
        for list in [&games[..], &none[..]] {
            let mut m = Menu::default();
            let mut t = Canvas::default();
            for buttons in steps {
                tap(&mut m, list, buttons);
                t.clear(0);
                m.draw(&mut t, list, "v0.1.0");
                assert_eq!(t.px[34][28], theme::BAR, "{:?}", m.screen);
            }
        }
        let mut t = Canvas::default();
        GameMenu::default().draw(&mut t, "Kirby", &Menu::default());
        // o painel do menu do jogo é mais estreito que o das outras telas
        assert_eq!(t.px[34][40], theme::BAR);
        let mut fb = [[0x21u8; 256]; 240];
        GameMenu::default().draw_preview(&mut fb, 0x0F, 0x28, &Menu::default());
        assert_eq!((fb[207][8], fb[208][8], fb[224][8]), (0x21, 0x0F, 0x21));
    }
}
