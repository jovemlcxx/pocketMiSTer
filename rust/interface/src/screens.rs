//! As telas do frontend no layout do "MiSTer Menu" (ver `tema`): cabeçalho rosa com o título, coluna
//! lateral rosa com o nome da tela na vertical, painel vinho com a lista (seleção numa barra rosa
//! com texto vinho, centrada na 6ª das 11 linhas) e a legenda embaixo, com os botões do controle
//! desenhados, tudo sobre o papel de parede. Os textos vêm do idioma escolhido (`idioma`).
//!
//! Medidas: as do es-theme-misterfpga-fcamod em 640x480, divididas por 2 (a tela é 320x240,
//! dobrada para 640x480 na TV).

use crate::background::Wallpaper;
use crate::canvas::{BUTTON_SIZE, Button, Canvas, button_width};
use crate::catalog::{self, Item, Kind, System, Warning};
use crate::lang::Texts;
use crate::theme::*;

const X: usize = 28;
const PANEL_W: usize = 264;
const HEADER_Y: usize = 34;
const HEADER_H: usize = 20;
const BODY_Y: usize = 66;
const COLUMN_W: usize = 20;
const ROWS: usize = 11;
const ROW_H: usize = 12;
const BODY_H: usize = ROWS * ROW_H;
const LIST_X: usize = X + COLUMN_W;
const LIST_W: usize = PANEL_W - COLUMN_W;
const LEGEND_Y: usize = 212;
/// onde a moldura começa e que largura ela tem: a das telas do frontend e a do menu do jogo, que
/// cabe nos 256 pontos do SNES com o jogo aparecendo dos lados
const FULL: (usize, usize) = (X, PANEL_W);
const GAME: (usize, usize) = (40, 240);
/// caracteres que cabem numa linha do painel (margem de 4 pixels de cada lado) e no nome de um
/// item da lista, que deixa 6 colunas à direita
const LINE_MAX: usize = (LIST_W - 8) / 8;
const NAME_MAX: usize = LINE_MAX - 6;
/// espaço entre o botão e a ação, e entre um item da legenda e o seguinte
const LEGEND_GAP: usize = 4;
const LEGEND_SPACING: usize = 6;

/// Item da legenda: um ou mais botões e a ação deles ("L R letra").
pub type LegendItem<'a> = (&'a [Button], &'a str);

/// Largura que uma legenda ocupa.
pub fn legend_width(items: &[LegendItem]) -> usize {
    items
        .iter()
        .map(|(bs, txt)| {
            bs.iter().map(|&b| button_width(b) + 2).sum::<usize>() - 2
                + LEGEND_GAP
                + txt.chars().count() * 8
        })
        .sum::<usize>()
        + LEGEND_SPACING * items.len().saturating_sub(1)
}

/// Letras maiúsculas num buffer (o título do tema é sempre em caixa alta).
fn uppercase<'b>(s: &str, buf: &'b mut [u8; 64]) -> &'b str {
    let mut n = 0;
    for c in s.chars() {
        let mut tmp = [0u8; 4];
        let e = c.to_uppercase().next().unwrap_or(c).encode_utf8(&mut tmp);
        if n + e.len() > buf.len() {
            break;
        }
        buf[n..n + e.len()].copy_from_slice(e.as_bytes());
        n += e.len();
    }
    core::str::from_utf8(&buf[..n]).unwrap_or("")
}

/// Moldura comum: papel de parede (ou o que já está na tela), cabeçalho, coluna e painel.
fn frame(
    t: &mut Canvas,
    background: Option<&dyn Wallpaper>,
    title: &str,
    right: &str,
    side: &str,
    info: &str,
) {
    frame_in(t, FULL, background, title, right, side, info);
}

fn frame_in(
    t: &mut Canvas,
    (x, w): (usize, usize),
    background: Option<&dyn Wallpaper>,
    title: &str,
    right: &str,
    side: &str,
    info: &str,
) {
    if let Some(f) = background {
        f.draw(t);
    }
    // direto no papel de parede: o contorno deixa ler também nos esquemas de barra escura
    for (dx, y) in [(0, 14), (1, 13), (1, 15), (2, 14)] {
        t.text_right(x + w - 1 + dx, y, info, PANEL);
    }
    t.text_right(x + w, 14, info, BAR);
    t.rect(x, HEADER_Y, w, HEADER_H, BAR);
    let mut b = [0u8; 64];
    let max = (w - 8) / 8 - right.chars().count() - 1;
    t.text_clipped(x + 4, HEADER_Y + 6, uppercase(title, &mut b), max, BAR_TEXT);
    t.text_right(x + w - 4, HEADER_Y + 6, right, BAR_TEXT_DIM);
    t.rect(x, BODY_Y, COLUMN_W, BODY_H, BAR);
    let mut b = [0u8; 64];
    let lat = uppercase(side, &mut b);
    let base = BODY_Y + BODY_H / 2 + lat.chars().count() * 4;
    t.text_vertical(x + 6, base, lat, BAR_TEXT);
    t.rect(x + COLUMN_W, BODY_Y, w - COLUMN_W, BODY_H, PANEL);
}

/// Legenda com os botões desenhados (rosa com a letra em vinho) seguidos da ação.
fn legend(t: &mut Canvas, items: &[LegendItem]) {
    legend_in(t, FULL, items);
}

fn legend_in(t: &mut Canvas, (left, w): (usize, usize), items: &[LegendItem]) {
    legend_strip(t, (left, w));
    // centrada na largura do painel
    let mut x = left + w.saturating_sub(legend_width(items)) / 2;
    let by = LEGEND_Y + 4 - BUTTON_SIZE / 2;
    for (k, (buttons, txt)) in items.iter().enumerate() {
        if k > 0 {
            x += LEGEND_SPACING;
        }
        for (i, &b) in buttons.iter().enumerate() {
            if i > 0 {
                x += 2;
            }
            x += t.button(x, by, b, BAR, BAR_TEXT);
        }
        x += LEGEND_GAP;
        x += t.text(x, LEGEND_Y, txt, TEXT);
    }
}

fn warning(t: &mut Canvas, text: &str) {
    legend_strip(t, FULL);
    t.text(X, LEGEND_Y, text, WARN);
}

/// Faixa vinho atrás da legenda: lê bem sobre qualquer papel de parede, claro ou escuro.
fn legend_strip(t: &mut Canvas, (x, w): (usize, usize)) {
    t.rect(x, LEGEND_Y - 5, w, 18, PANEL);
}

/// Uma linha da lista: barra rosa e texto vinho se marcada; texto nas cores dadas senão.
fn row(
    t: &mut Canvas,
    i: usize,
    selected: bool,
    name: &str,
    name_color: u8,
    right: &str,
    right_color: u8,
) {
    row_in(
        t,
        FULL,
        i,
        selected,
        (name, name_color),
        (right, right_color),
    );
}

fn row_in(
    t: &mut Canvas,
    (x, w): (usize, usize),
    i: usize,
    selected: bool,
    (name, name_color): (&str, u8),
    (right, right_color): (&str, u8),
) {
    let (list, width) = (x + COLUMN_W, w - COLUMN_W);
    let y = BODY_Y + i * ROW_H;
    if selected {
        t.rect(list, y, width, ROW_H, BAR);
    }
    let cn = if selected { BAR_TEXT } else { name_color };
    let cd = match (selected, right_color) {
        (_, WARN) => WARN,
        (true, _) => BAR_TEXT_DIM,
        (false, c) => c,
    };
    t.text_clipped(list + 4, y + 2, name, NAME_MAX, cn);
    t.text_right(list + width - 4, y + 2, right, cd);
}

/// Item da tela inicial: um sistema (com a contagem) ou uma entrada fixa.
pub enum Home<'a> {
    System {
        system: System,
        games: Option<usize>,
    },
    Fixed(&'a str),
}

/// Tela inicial: sistemas e entradas fixas (Favoritos e Recentes); a seleção anda pela lista,
/// como no menu do MiSTer. Os ajustes abrem pelo Select, como a legenda diz.
pub fn home(
    t: &mut Canvas,
    background: &dyn Wallpaper,
    items: &[Home],
    sel: usize,
    version: &str,
    tx: &Texts,
) {
    let total: usize = items
        .iter()
        .map(|i| match i {
            Home::System { games: Some(n), .. } => *n,
            _ => 0,
        })
        .sum();
    let mut b = [0u8; 24];
    frame(
        t,
        Some(background),
        "pocketMiSTer",
        count_text(total, tx, &mut b),
        tx.systems,
        version,
    );
    for (k, item) in items.iter().enumerate().take(ROWS) {
        let mut b = [0u8; 24];
        let mut nb = [0u8; 64];
        match item {
            Home::System { system, games } => {
                let active = games.is_some_and(|n| n > 0);
                let dir = match games {
                    None => tx.no_folder,
                    Some(n) => count_text(*n, tx, &mut b),
                };
                let name = uppercase(system.name(), &mut nb);
                row(
                    t,
                    k,
                    k == sel,
                    name,
                    if active { TEXT } else { TEXT_DIM },
                    dir,
                    TEXT_DIM,
                );
            }
            Home::Fixed(name) => row(t, k, k == sel, uppercase(name, &mut nb), TEXT, "", TEXT_DIM),
        }
    }
    legend(
        t,
        &[
            (&[Button::A], tx.enter),
            (&[Button::Select], tx.settings_action),
        ],
    );
}

/// "8 jogos" / "1 game"
fn count_text<'b>(n: usize, tx: &Texts, buf: &'b mut [u8; 24]) -> &'b str {
    let mut tmp = [0u8; 10];
    let mut k = tmp.len();
    let mut v = n;
    loop {
        k -= 1;
        tmp[k] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    let num = core::str::from_utf8(&tmp[k..]).unwrap_or("?");
    join(
        buf,
        &[num, " ", if n == 1 { tx.game_one } else { tx.games_n }],
    )
}

/// O que a lista de jogos mostra.
pub struct Folder<'a> {
    /// `None`: a lista mistura os sistemas (favoritos e recentes), e o título é só `subfolder`
    pub system: Option<System>,
    /// subpasta (vai no título depois do nome do sistema)
    pub subfolder: Option<&'a str>,
    pub items: &'a [Item<'a>],
    /// quais de `items` a lista mostra, na ordem dela
    pub order: &'a [u16],
    pub sel: usize,
    /// primeira linha visível (`ListPos::top`): a lista só rola quando a seleção passa da borda
    pub top: usize,
    pub strip_tags: bool,
}

/// Lista de jogos de um sistema ou de uma subpasta.
pub fn games(
    t: &mut Canvas,
    background: &dyn Wallpaper,
    p: &Folder,
    favorite: impl Fn(&Item) -> bool,
    tx: &Texts,
) {
    let mut title = [0u8; 64];
    let sep = match (p.system, p.subfolder) {
        (Some(_), Some(_)) => " / ",
        _ => "",
    };
    let name = p.system.map_or("", System::name);
    let tit = join(&mut title, &[name, sep, p.subfolder.unwrap_or("")]);
    let shown = || p.order.iter().map(|&i| &p.items[usize::from(i)]);
    let mut b = [0u8; 24];
    let n_games = shown()
        .filter(|i| matches!(i.tipo, Kind::Game { .. }))
        .count();
    frame(
        t,
        Some(background),
        tit,
        count_text(n_games, tx, &mut b),
        tx.games,
        "",
    );
    if p.order.is_empty() {
        t.text(LIST_X + 8, BODY_Y + 8, tx.no_games, TEXT_DIM);
        // onde pôr as ROMs só serve na pasta do sistema (não nos favoritos ou numa subpasta)
        let mut b = [0u8; 48];
        if let (Some(system), None) = (p.system, p.subfolder) {
            t.text(
                LIST_X + 8,
                BODY_Y + 24,
                join(&mut b, &[tx.copy_to, system.folder(), "/"]),
                TEXT_DIM,
            );
        }
        legend(t, &[(&[Button::B], tx.back)]);
        return;
    }
    // a de quem chama, puxada só o bastante para a seleção aparecer
    let top = p
        .top
        .clamp((p.sel + 1).saturating_sub(ROWS), p.sel)
        .min(p.order.len().saturating_sub(ROWS));
    let mut buf = [0u8; 8];
    for (r, item) in shown().skip(top).take(ROWS).enumerate() {
        let k = top + r;
        let mut nb = [0u8; 64];
        match item.tipo {
            Kind::Folder => {
                let name = join(&mut nb, &[item.name, "/"]);
                row(t, r, k == p.sel, name, TEXT, tx.folder, TEXT_DIM);
            }
            Kind::Game { size, warning } => {
                let base = catalog::display_name(item.system, item.name, p.strip_tags);
                let name = if favorite(item) {
                    join(&mut nb, &["* ", base])
                } else {
                    base
                };
                match warning {
                    None => row(
                        t,
                        r,
                        k == p.sel,
                        name,
                        TEXT,
                        catalog::short_size(size, &mut buf),
                        TEXT_DIM,
                    ),
                    Some(_) => row(t, r, k == p.sel, name, TEXT_DIM, "!", WARN),
                }
            }
        }
    }
    // a legenda vira o aviso quando o jogo marcado não abre
    match shown().nth(p.sel).map(|i| (i.system, i.tipo)) {
        Some((
            system,
            Kind::Game {
                warning: Some(a), ..
            },
        )) => {
            let mut b = [0u8; 48];
            warning(t, warning_text(system, a, tx, &mut b));
        }
        _ => legend(t, &games_legend(tx)),
    }
}

/// Legenda da lista de jogos.
fn games_legend(tx: &Texts) -> [LegendItem<'_>; 4] {
    [
        (&[Button::A], tx.open),
        (&[Button::B], tx.back),
        (&[Button::Y], tx.favorite),
        (&[Button::L, Button::R], tx.letter),
    ]
}

/// Junta pedaços de texto num buffer (sem alocação), cortando num limite de caractere.
fn join<'b>(buf: &'b mut [u8], partes: &[&str]) -> &'b str {
    let mut n = 0;
    for p in partes {
        for &b in p.as_bytes() {
            if n < buf.len() {
                buf[n] = b;
                n += 1;
            }
        }
    }
    let mut end = n;
    while core::str::from_utf8(&buf[..end]).is_err() {
        end -= 1;
    }
    core::str::from_utf8(&buf[..end]).unwrap_or("")
}

/// Por que o jogo não abre ("mapper 5 ainda nao suportado"): na legenda da lista e no aviso de
/// quem tentou abrir.
pub fn warning_text<'b>(system: System, a: Warning, tx: &Texts, buf: &'b mut [u8; 48]) -> &'b str {
    match a {
        Warning::Mapper(m) => {
            let mut num = [0u8; 5];
            let mut k = num.len();
            let mut v = m;
            loop {
                k -= 1;
                num[k] = b'0' + (v % 10) as u8;
                v /= 10;
                if v == 0 {
                    break;
                }
            }
            let n = core::str::from_utf8(&num[k..]).unwrap_or("?");
            join(buf, &[tx.mapper, n, tx.not_supported])
        }
        Warning::Chip(name) => join(buf, &[tx.chip, name, tx.not_supported]),
        Warning::Bios(arq) => join(buf, &[tx.needs, arq, tx.inside, system.folder(), "/bios"]),
        Warning::Invalid => join(buf, &[tx.invalid]),
    }
}

/// Menu dentro do jogo, na mesma moldura, por cima da imagem do jogo (que o chamador já pôs na
/// tela). `opcoes` são (rótulo, valor); valor vazio = só ação.
pub fn game_menu(t: &mut Canvas, game: &str, options: &[(&str, &str)], sel: usize, tx: &Texts) {
    frame_in(t, GAME, None, game, "", tx.menu, "");
    for (i, (label, value)) in options.iter().enumerate().take(ROWS) {
        row_in(t, GAME, i, i == sel, (label, TEXT), (value, TEXT_DIM));
    }
    let items: [LegendItem; 2] = [(&[Button::A], tx.ok), (&[Button::B], tx.back_to_game)];
    legend_in(t, GAME, &items);
}

/// Aviso na moldura das telas: o título no cabeçalho e as linhas no painel (lendo o cartão,
/// abrindo um jogo, jogo que não abriu). Legenda vazia enquanto não há o que apertar.
pub fn message(
    t: &mut Canvas,
    background: &dyn Wallpaper,
    title: &str,
    side: &str,
    lines: &[&str],
    items: &[LegendItem],
) {
    frame(t, Some(background), title, "", side, "");
    for (i, l) in lines.iter().enumerate().take(ROWS - 1) {
        let y = BODY_Y + (i + 1) * ROW_H + 2;
        t.text_clipped(LIST_X + 4, y, l, LINE_MAX, TEXT);
    }
    legend(t, items);
}

/// Ajustes: cada linha é (rótulo, valor); esquerda e direita trocam o valor e a tela já mostra o
/// resultado (as cores e o fundo aplicados).
pub fn settings(
    t: &mut Canvas,
    background: &dyn Wallpaper,
    items: &[(&str, &str)],
    sel: usize,
    tx: &Texts,
) {
    frame(t, Some(background), tx.settings, "", tx.settings, "");
    let mut b = [0u8; 64];
    for (i, (label, value)) in items.iter().enumerate().take(ROWS) {
        // o marcado mostra as setas de troca
        let v = if i == sel {
            join(&mut b, &["< ", value, " >"])
        } else {
            value
        };
        row(t, i, i == sel, label, TEXT, v, TEXT_DIM);
    }
    legend(t, &settings_legend(tx));
}

fn settings_legend(tx: &Texts) -> [LegendItem<'_>; 2] {
    [(&[Button::Dpad], tx.change), (&[Button::B], tx.back)]
}

/// O aviso antes de a placa reiniciar para trocar de relógio: A confirma, B desiste.
pub fn restart(t: &mut Canvas, background: &dyn Wallpaper, tx: &Texts) {
    message(
        t,
        background,
        tx.overclock,
        tx.settings,
        &tx.restarting,
        &restart_legend(tx),
    );
}

fn restart_legend(tx: &Texts) -> [LegendItem<'_>; 2] {
    [(&[Button::A], tx.restart), (&[Button::B], tx.back)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{EN, PT_BR};

    /// as legendas cabem numa linha a partir da margem do tema, nos dois idiomas
    #[test]
    fn legends_fit() {
        for tx in [&PT_BR, &EN] {
            let todas: [&[LegendItem]; 5] = [
                &games_legend(tx),
                &[
                    (&[Button::A], tx.enter),
                    (&[Button::Select], tx.settings_action),
                ],
                &[(&[Button::A], tx.ok), (&[Button::B], tx.back_to_game)],
                &settings_legend(tx),
                &restart_legend(tx),
            ];
            for l in todas {
                assert!(legend_width(l) <= PANEL_W, "{} px", X + legend_width(l));
            }
            let game: [LegendItem; 2] = [(&[Button::A], tx.ok), (&[Button::B], tx.back_to_game)];
            assert!(legend_width(&game) <= GAME.1);
            for l in tx.restarting {
                assert!(l.len() <= LINE_MAX, "{l}");
            }
        }
    }
}
