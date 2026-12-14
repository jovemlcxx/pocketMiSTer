//! Navegação do frontend (`docs/frontend-and-sd.md`, seção 3): a tela de agora, o item marcado,
//! favoritos, recentes, os ajustes e o menu dentro do jogo. Sem hardware: quem usa passa os
//! botões seguros a cada quadro e desenha o que `draw` mandar. A placa e os testes do PC rodam o
//! mesmo código.
//!
//! O que vai para o cartão sai de [`Menu::save`] e volta por [`Menu::load`].

use crate::background::Style;
use crate::canvas::Canvas;
use crate::catalog::{Item, Kind, ListPos, System};
use crate::lang::{Language, Texts};
use crate::screens::{self, Folder, Home};
use core::fmt::{self, Write};

use crate::canvas;
use crate::shader::{SHADERS, STRENGTHS};
use crate::theme::{self, SCHEMES};
use crate::video::{Monitor, h_active, pixel_width};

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

/// Quantos jogos a lista guarda; favoritos e recentes são posições nela.
pub const MAX_GAMES: usize = 256;
/// recentes guardados
const RECENT: usize = 10;
/// itens visíveis numa lista: o passo do esquerda/direita
const PAGE: usize = 11;
/// os sistemas, depois Favoritos, Recentes e Ajustes
const HOME_ITEMS: usize = System::ALL.len() + 3;
/// cores, fundo, idioma, monitor, pixel perfeito, shader, intensidade e overclock
const SETTINGS_ITEMS: usize = 8;

/// o relógio do overclock, como aparece nos ajustes (`MODES` no `clock.rs` da placa)
pub const OVERCLOCK: &str = "336 MHz";

/// Segurar um direcional repete: depois de 20 quadros, um passo a cada 6.
#[derive(Clone, Copy)]
struct Keys {
    prev: u16,
    hold: u32,
}

impl Keys {
    /// os botões que já estão seguros só contam depois de soltos
    const IGNORE_HELD: Keys = Keys {
        prev: u16::MAX,
        hold: 0,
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
        fresh | if repeat { held & ARROWS } else { 0 }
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
    All,
    Favorites,
    Recent,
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
    /// o número do shader em `shader::SHADERS`; 0 = nenhum
    pub shader: usize,
    /// a força da máscara do shader, índice de `shader::STRENGTHS`
    pub strength: usize,
    screen: Screen,
    /// para onde o B volta dos ajustes
    back: Screen,
    home: usize,
    /// item marcado em cada lista (todos, favoritos, recentes)
    lists: [ListPos; 3],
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
            shader: 0,
            strength: STRENGTHS.len() - 1,
            screen: Screen::Home,
            back: Screen::Home,
            home: 0,
            lists: [ListPos::default(); 3],
            setting: 0,
            favorite: [false; MAX_GAMES],
            recent: [0; RECENT],
            recent_len: 0,
            keys: Keys::IGNORE_HELD,
        }
    }
}

/// Uma lista montada: os itens na ordem da tela e a posição de cada um em `games`.
struct List<'a> {
    items: [Item<'a>; MAX_GAMES],
    index: [u16; MAX_GAMES],
    len: usize,
}

impl<'a> List<'a> {
    const EMPTY: List<'a> = List {
        items: [Item {
            name: "",
            tipo: Kind::Folder,
        }; MAX_GAMES],
        index: [0; MAX_GAMES],
        len: 0,
    };

    fn items(&self) -> &[Item<'a>] {
        &self.items[..self.len]
    }

    fn push(&mut self, games: &[Item<'a>], i: usize) {
        self.items[self.len] = games[i];
        self.index[self.len] = i as u16;
        self.len += 1;
    }
}

impl Menu {
    /// A lista `v`: todos os jogos, os favoritos (na ordem do catálogo) ou os recentes (o último
    /// primeiro). Enche a lista de quem chama: ela tem 3,5 KB, e devolvê-la por valor a copiava
    /// na pilha, que na placa não tem lugar para as cópias.
    fn list<'a>(&self, v: View, games: &[Item<'a>], l: &mut List<'a>) {
        let total = games.len().min(MAX_GAMES);
        match v {
            View::Recent => {
                for &i in &self.recent[..self.recent_len] {
                    if usize::from(i) < total {
                        l.push(games, usize::from(i));
                    }
                }
            }
            View::All | View::Favorites => {
                for (i, &favorite) in self.favorite[..total].iter().enumerate() {
                    if v == View::All || favorite {
                        l.push(games, i);
                    }
                }
            }
        }
    }

    /// Um quadro do menu com os botões seguros `held`. Devolve o jogo escolhido (posição em
    /// `games`).
    pub fn input(&mut self, held: u16, games: &[Item]) -> Option<usize> {
        let p = self.keys.press(held);
        match self.screen {
            Screen::Home => {
                self.home = up_down(self.home, p, HOME_ITEMS);
                if p & SELECT != 0 {
                    self.open_settings();
                } else if p & (A | START) != 0 {
                    match self.home.checked_sub(System::ALL.len()) {
                        // sistema sem núcleo: fica no "em breve"
                        None if System::ALL[self.home].has_core() => {
                            self.screen = Screen::List(View::All)
                        }
                        None => {}
                        Some(0) => self.screen = Screen::List(View::Favorites),
                        Some(1) => self.screen = Screen::List(View::Recent),
                        Some(_) => self.open_settings(),
                    }
                }
            }
            Screen::List(v) => {
                let mut list = List::EMPTY;
                self.list(v, games, &mut list);
                let n = list.len;
                let pos = &mut self.lists[v as usize];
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
                        pos.jump_letter(list.items(), -1, PAGE);
                    }
                    if p & R != 0 {
                        pos.jump_letter(list.items(), 1, PAGE);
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
            4 => self.pixel_perfect = !self.pixel_perfect,
            5 => self.shader = next(self.shader, SHADERS.len()),
            6 if self.has_strength() => self.strength = next(self.strength, STRENGTHS.len()),
            6 => {}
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

    fn shader_name(&self, tx: &Texts) -> &'static str {
        match SHADERS[self.shader].0 {
            "" => tx.no_shader,
            name => name,
        }
    }

    /// só as máscaras têm força; as linhas pretas são sempre pretas
    /// só os shaders com máscara têm intensidade: as scanlines saem sempre pretas
    fn has_strength(&self) -> bool {
        !SHADERS[self.shader].1.is_empty()
    }

    fn strength_name(&self) -> &'static str {
        if !self.has_strength() {
            "-"
        } else {
            STRENGTHS[self.strength]
        }
    }

    /// Troca o shader, para o menu do jogo.
    fn turn_shader(&mut self, dir: isize) {
        self.shader = turn(self.shader, dir, SHADERS.len());
        self.dirty = true;
    }

    /// Troca a intensidade, para o menu do jogo.
    fn turn_strength(&mut self, dir: isize) {
        if !self.has_strength() {
            return;
        }
        self.strength = turn(self.strength, dir, STRENGTHS.len());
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
            // invertida: zero, o de uma placa que nunca gravou, é a intensidade máxima
            (STRENGTHS.len() - 1 - self.strength) as u8,
            u8::from(self.lang == Language::En)
                | u8::from(self.pixel_perfect) << 1
                | (monitor.unwrap_or(0) as u8) << 2
                | (self.shader as u8) << 4,
        ])
    }

    /// Põe de volta os ajustes de [`Menu::pack`].
    pub fn unpack(&mut self, packed: u32) {
        let [scheme, style, strength, flags] = packed.to_le_bytes().map(usize::from);
        let monitor = flags >> 2 & 3;
        self.pixel_perfect = flags & 2 != 0;
        self.shader = (flags >> 4).min(SHADERS.len() - 1);
        self.scheme = scheme % SCHEMES.len();
        self.style = Style::ALL[style % Style::ALL.len()];
        self.strength = (STRENGTHS.len() - 1).saturating_sub(strength);
        self.monitor = Monitor::ALL[monitor % Monitor::ALL.len()];
        self.lang = if flags & 1 != 0 {
            Language::En
        } else {
            Language::PtBr
        };
    }

    /// Desenha a tela de agora; `version` vai no canto da tela inicial.
    pub fn draw(&self, t: &mut Canvas, games: &[Item], version: &str) {
        let tx = self.lang.texts();
        theme::apply(&mut t.palette, &SCHEMES[self.scheme % SCHEMES.len()]);
        match self.screen {
            Screen::Home => {
                let system = |s: System| Home::System {
                    system: s,
                    games: s.has_core().then_some(games.len()),
                };
                let [a, b, c] = System::ALL.map(system);
                let items = [
                    a,
                    b,
                    c,
                    Home::Fixed(tx.favorites),
                    Home::Fixed(tx.recent),
                    Home::Fixed(tx.settings),
                ];
                screens::home(t, &self.style, &items, self.home, version, tx);
            }
            Screen::List(v) => {
                let mut list = List::EMPTY;
                self.list(v, games, &mut list);
                let subfolder = match v {
                    View::All => None,
                    View::Favorites => Some(tx.favorites),
                    View::Recent => Some(tx.recent),
                };
                let folder = Folder {
                    system: System::Nes,
                    subfolder,
                    items: list.items(),
                    sel: self.lists[v as usize].sel.min(list.len.saturating_sub(1)),
                    top: self.lists[v as usize].top,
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
                    (tx.shader, self.shader_name(tx)),
                    (tx.strength, self.strength_name()),
                    (
                        tx.overclock,
                        if self.overclock { OVERCLOCK } else { tx.off },
                    ),
                ];
                screens::settings(t, &self.style, &items, self.setting, tx);
            }
        }
    }

    /// Os itens das listas são cópias dos de `games`: o nome é o mesmo `&str`.
    fn is_favorite(&self, games: &[Item], item: &Item) -> bool {
        games
            .iter()
            .position(|g| core::ptr::eq(g.name, item.name))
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

    /// `true` uma vez depois de cada mudança de ajuste, favorito ou recente.
    pub fn take_dirty(&mut self) -> bool {
        core::mem::take(&mut self.dirty)
    }

    /// Os ajustes (menos o overclock), os favoritos e os recentes em texto, uma chave por linha:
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
        writeln!(out, "shader = {}", SHADERS[self.shader].0)?;
        writeln!(out, "strength = {}", STRENGTHS[self.strength])?;
        for (game, _) in games.iter().zip(&self.favorite).filter(|(_, f)| **f) {
            writeln!(out, "favorite = {}", game.name)?;
        }
        // o mais antigo primeiro: é a ordem em que `load` os põe de volta
        for &i in self.recent[..self.recent_len].iter().rev() {
            if let Some(game) = games.get(usize::from(i)) {
                writeln!(out, "recent = {}", game.name)?;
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
            let game = || games.iter().take(MAX_GAMES).position(|g| g.name == value);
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
                "shader" => {
                    if let Some(i) = SHADERS.iter().position(|s| is(s.0)) {
                        self.shader = i;
                    }
                }
                "strength" => {
                    if let Some(i) = STRENGTHS.iter().position(|&s| is(s)) {
                        self.strength = i;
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
    /// o shader ou a intensidade mudou na prévia: o menu continua aberto
    Shader,
    Quit,
}

const GAME_OPTIONS: [GameAction; 4] = [
    GameAction::Resume,
    GameAction::Reset,
    GameAction::Shader,
    GameAction::Quit,
];

/// Menu dentro do jogo (Select + Start): continuar, reset, shader e voltar à lista. B e Start
/// continuam.
pub struct GameMenu {
    sel: usize,
    /// confirmaram o shader: a lista saiu da frente do jogo, e a linha marcada na faixa (0 o
    /// shader, 1 a intensidade)
    adjusting: Option<usize>,
    keys: Keys,
}

impl Default for GameMenu {
    fn default() -> Self {
        GameMenu {
            sel: 0,
            adjusting: None,
            keys: Keys::IGNORE_HELD,
        }
    }
}

impl GameMenu {
    /// O A em "Shader" abre a prévia sobre o jogo ([`GameMenu::preview`]). Nela o cima e o baixo
    /// escolhem entre o shader e a intensidade, as setas para os lados trocam em `menu`, e o A ou o
    /// B voltam para a lista.
    pub fn input(&mut self, held: u16, menu: &mut Menu) -> Option<GameAction> {
        let p = self.keys.press(held);
        if p & START != 0 {
            return Some(GameAction::Resume);
        }
        if let Some(row) = self.adjusting {
            if p & (A | B) != 0 {
                self.adjusting = None;
                return None;
            }
            let row = up_down(row, p, 2);
            self.adjusting = Some(row);
            let dir = isize::from(p & RIGHT != 0) - isize::from(p & LEFT != 0);
            if dir == 0 {
                return None;
            }
            if row == 0 {
                menu.turn_shader(dir);
            } else {
                menu.turn_strength(dir);
            }
            return Some(GameAction::Shader);
        }
        if p & B != 0 {
            return Some(GameAction::Resume);
        }
        self.sel = up_down(self.sel, p, GAME_OPTIONS.len());
        if p & A == 0 {
            return None;
        }
        match GAME_OPTIONS[self.sel] {
            GameAction::Shader => {
                self.adjusting = Some(0);
                None
            }
            a => Some(a),
        }
    }

    /// Com um ajuste de imagem confirmado, o menu sai da frente: quem chama mostra o quadro do jogo
    /// pelo caminho do jogo, com o shader valendo, e [`GameMenu::draw_preview`] escreve nele.
    pub fn preview(&self) -> bool {
        self.adjusting.is_some()
    }

    /// A faixa com o shader e a intensidade sobre o quadro parado, nas cores do NES.
    pub fn draw_preview(&self, fb: &mut [[u8; 256]; 240], menu: &Menu) {
        let tx = menu.lang.texts();
        for row in &mut fb[196..224] {
            // o preto do console (0x0F), e não o da interface: a máscara só conhece as 64 cores dele
            row[8..248].fill(0x0F);
        }
        for (k, (name, value)) in [
            (tx.shader, menu.shader_name(tx)),
            (tx.strength, menu.strength_name()),
        ]
        .into_iter()
        .enumerate()
        {
            // amarelo na linha marcada, branco na outra
            let color = if self.adjusting == Some(k) {
                0x28
            } else {
                0x30
            };
            let y = 200 + 12 * k;
            canvas::nes_text(fb, 12, y, name, color);
            canvas::nes_text(fb, 108, y, "<", color);
            canvas::nes_text(fb, 120, y, value, color);
            canvas::nes_text(fb, 234, y, ">", color);
        }
    }

    /// O quadro do jogo escurecido com o menu por cima, nas cores e no idioma de `menu`.
    pub fn draw(&self, t: &mut Canvas, fb: &[[u8; 256]; 240], game: &str, menu: &Menu) {
        let tx = menu.lang.texts();
        theme::apply(&mut t.palette, &SCHEMES[menu.scheme % SCHEMES.len()]);
        t.nes_image(fb);
        let options = GAME_OPTIONS.map(|a| match a {
            GameAction::Shader => (label(a, tx), menu.shader_name(tx)),
            _ => (label(a, tx), ""),
        });
        screens::game_menu(t, game, &options, self.sel, tx);
    }
}

fn label(a: GameAction, tx: &Texts) -> &'static str {
    match a {
        GameAction::Resume => tx.resume,
        GameAction::Reset => tx.reset,
        GameAction::Shader => tx.shader,
        GameAction::Quit => tx.quit_to_menu,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(name: &str) -> Item<'_> {
        Item {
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

    #[test]
    fn home_list_and_play() {
        let games = NAMES.map(game);
        let mut m = Menu::default();
        // o A que já estava seguro não conta
        assert_eq!(m.input(A, &games), None);
        assert_eq!(m.screen, Screen::Home);
        assert_eq!(tap(&mut m, &games, &[A]), None);
        assert_eq!(m.screen, Screen::List(View::All));
        assert_eq!(tap(&mut m, &games, &[DOWN, A]), Some(1));
        // de volta, e os sistemas sem núcleo não abrem
        assert_eq!(tap(&mut m, &games, &[B, DOWN, A]), None);
        assert_eq!(m.screen, Screen::Home);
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
        tap(&mut m, &games, &[DOWN, DOWN, DOWN, A]);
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
            shader: 3,
            strength: 0,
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
        assert!(back.favorite[4] && back.recent[..back.recent_len] == [2, 5]);
        // lixo no arquivo não muda nada nem derruba
        back.load(
            "colors = nada\n???\nrecent = nao existe\nshader = 999",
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
        // os outros sete: cada um num valor que não é o primeiro. A intensidade só muda num shader
        // com máscara
        m.shader = 2;
        for _ in 0..7 {
            tap(&mut m, &games, &[UP, LEFT]);
        }
        let mut after = Menu::default();
        after.unpack(m.pack());
        assert_eq!(after.scheme, SCHEMES.len() - 1);
        assert_eq!(after.style, Style::Plain);
        assert_eq!(after.lang, Language::En);
        assert_eq!(after.monitor, Monitor::Ultrawide);
        assert_eq!(after.strength, STRENGTHS.len() - 2);
        assert!(after.pixel_perfect && after.shader != 0);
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
        assert_eq!(m.screen, Screen::List(View::All));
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
        // só passar pelo shader não abre a prévia nem troca nada; o A abre, e o B volta para a lista
        assert!(!g.preview());
        g.input(RIGHT, m);
        assert_eq!(m.shader, 0);
        g.input(0, m);
        assert_eq!(g.input(A, m), None);
        assert!(g.preview());
        g.input(0, m);
        assert_eq!(g.input(B, m), None);
        assert!(!g.preview());
        g.input(0, m);
        g.input(A, m);
        g.input(0, m);
        assert_eq!(g.input(RIGHT, m), Some(GameAction::Shader));
        assert_eq!(m.shader, 1);
        g.input(0, m);
        g.input(LEFT, m);
        assert_eq!(m.shader, 0);
        // a intensidade é a segunda linha da prévia; no shader de só scanlines ela não muda
        m.shader = 1;
        g.input(0, m);
        g.input(DOWN, m);
        g.input(0, m);
        g.input(LEFT, m);
        assert_eq!(m.strength, STRENGTHS.len() - 1);
        g.input(0, m);
        g.input(UP, m);
        m.shader = 2;
        g.input(0, m);
        g.input(DOWN, m);
        g.input(0, m);
        g.input(LEFT, m);
        assert_eq!(m.strength, STRENGTHS.len() - 2);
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
        let steps: [&[u16]; 5] = [
            &[],
            &[A],
            &[Y, B, DOWN, DOWN, DOWN, A],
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
        let fb = [[0x21u8; 256]; 240];
        GameMenu::default().draw(&mut t, &fb, "Kirby", &Menu::default());
        assert_eq!(t.px[34][28], theme::BAR);
    }
}
