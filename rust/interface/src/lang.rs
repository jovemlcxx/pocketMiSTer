//! Os textos das telas em português do Brasil e inglês (os dois únicos idiomas). O idioma vem do
//! `config.ini` (`[interface] idioma = pt-br | en`); pt-br é o padrão.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    PtBr,
    En,
}

impl Language {
    /// Lê o valor do `config.ini` (sem diferença de maiúsculas; o resto cai no padrão).
    pub fn from_config(v: &str) -> Self {
        let v = v.trim();
        if v.eq_ignore_ascii_case("en") || v.eq_ignore_ascii_case("en-us") {
            Language::En
        } else {
            Language::PtBr
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Language::PtBr => "pt-br",
            Language::En => "en",
        }
    }

    pub fn texts(self) -> &'static Texts {
        match self {
            Language::PtBr => &PT_BR,
            Language::En => &EN,
        }
    }
}

/// Todos os textos que aparecem na tela.
pub struct Texts {
    // nomes das telas (coluna lateral)
    pub systems: &'static str,
    pub games: &'static str,
    pub menu: &'static str,
    // tela inicial
    pub favorites: &'static str,
    pub recent: &'static str,
    pub settings: &'static str,
    pub no_folder: &'static str,
    /// "1 jogo"
    pub game_one: &'static str,
    /// "N jogos" (vem depois do número)
    pub games_n: &'static str,
    // lista
    pub folder: &'static str,
    pub no_games: &'static str,
    pub copy_to: &'static str,
    // avisos
    pub mapper: &'static str,
    pub chip: &'static str,
    pub not_supported: &'static str,
    pub needs: &'static str,
    pub inside: &'static str,
    pub invalid: &'static str,
    // legenda (ação de cada botão)
    pub open: &'static str,
    pub enter: &'static str,
    pub back: &'static str,
    pub favorite: &'static str,
    /// "ajustes" na legenda (minúsculo, como as outras ações)
    pub settings_action: &'static str,
    pub letter: &'static str,
    pub ok: &'static str,
    pub back_to_game: &'static str,
    // menu do jogo
    pub resume: &'static str,
    pub reset: &'static str,
    pub save_state: &'static str,
    pub load_state: &'static str,
    pub scanlines: &'static str,
    pub quit_to_menu: &'static str,
    // ajustes
    pub colors: &'static str,
    pub background: &'static str,
    pub lang: &'static str,
    pub lang_name: &'static str,
    pub monitor: &'static str,
    pub overclock: &'static str,
    pub pixel_perfect: &'static str,
    /// pixel perfeito escolhido num monitor que estica a imagem
    pub needs_overclock: &'static str,
    /// as 8 colunas de cada lado do jogo
    pub on: &'static str,
    pub off: &'static str,
    /// o aviso antes de trocar de relógio
    pub restarting: [&'static str; 5],
    pub restart: &'static str,
    pub change: &'static str,
    // avisos da placa
    pub reading_card: &'static str,
    pub opening: &'static str,
    pub too_big: &'static str,
    pub card_error: &'static str,
    pub no_psram: &'static str,
    pub empty_file: &'static str,
    pub pc_writing: [&'static str; 2],
}

pub const PT_BR: Texts = Texts {
    systems: "Sistemas",
    games: "Jogos",
    menu: "Menu",
    favorites: "Favoritos",
    recent: "Recentes",
    settings: "Ajustes",
    no_folder: "Sem pasta",
    game_one: "jogo",
    games_n: "jogos",
    folder: "pasta",
    no_games: "Nenhum jogo aqui",
    copy_to: "Copie as ROMs para ",
    mapper: "Mapper ",
    chip: "Chip ",
    not_supported: " ainda nao suportado",
    needs: "Precisa de ",
    inside: " em ",
    invalid: "Arquivo invalido",
    open: "Abrir",
    enter: "Entrar",
    back: "Voltar",
    favorite: "Fav",
    settings_action: "Ajustes",
    letter: "Letra",
    ok: "OK",
    back_to_game: "Voltar ao jogo",
    resume: "Continuar",
    reset: "Reset",
    save_state: "Salvar estado",
    load_state: "Carregar estado",
    scanlines: "Scanlines",
    quit_to_menu: "Voltar ao menu",
    colors: "Cores",
    background: "Fundo",
    lang: "Idioma",
    lang_name: "Portugues (BR)",
    monitor: "Monitor",
    overclock: "Overclock",
    pixel_perfect: "Pixel perfeito",
    needs_overclock: "Pede overclock",
    on: "Ligado",
    off: "Desligado",
    restarting: [
        "A placa reinicia, e a tela",
        "apaga por uns segundos",
        "",
        "Se a imagem nao voltar,",
        "desligue e ligue a placa",
    ],
    restart: "Reiniciar",
    change: "Mudar",
    reading_card: "Lendo o cartao SD...",
    opening: "Abrindo...",
    too_big: "Jogo maior que a PSRAM",
    card_error: "Erro de leitura no cartao",
    no_psram: "Sem PSRAM: so jogos da flash",
    empty_file: "Arquivo vazio: copie de novo",
    pc_writing: ["O computador está gravando", "no cartão. Aguarde..."],
};

pub const EN: Texts = Texts {
    systems: "Systems",
    games: "Games",
    menu: "Menu",
    favorites: "Favorites",
    recent: "Recent",
    settings: "Settings",
    no_folder: "No folder",
    game_one: "game",
    games_n: "games",
    folder: "folder",
    no_games: "No games here",
    copy_to: "Copy your ROMs to ",
    mapper: "Mapper ",
    chip: "Chip ",
    not_supported: " not supported yet",
    needs: "Needs ",
    inside: " in ",
    invalid: "Invalid file",
    open: "Open",
    enter: "Enter",
    back: "Back",
    favorite: "Fav",
    settings_action: "Settings",
    letter: "Letter",
    ok: "OK",
    back_to_game: "Back to game",
    resume: "Resume",
    reset: "Reset",
    save_state: "Save state",
    load_state: "Load state",
    scanlines: "Scanlines",
    quit_to_menu: "Quit to menu",
    colors: "Colors",
    background: "Background",
    lang: "Language",
    lang_name: "English",
    monitor: "Monitor",
    overclock: "Overclock",
    pixel_perfect: "Pixel perfect",
    needs_overclock: "Needs overclock",
    on: "On",
    off: "Off",
    restarting: [
        "The board restarts and the",
        "screen goes dark for a bit",
        "",
        "If the picture does not come",
        "back, power it off and on",
    ],
    restart: "Restart",
    change: "Change",
    reading_card: "Reading the SD card...",
    opening: "Opening...",
    too_big: "Game larger than the PSRAM",
    card_error: "SD card read error",
    no_psram: "No PSRAM: flash games only",
    empty_file: "Empty file: copy it again",
    pc_writing: ["The computer is writing", "to the card. Please wait..."],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config() {
        assert_eq!(Language::from_config("EN"), Language::En);
        assert_eq!(Language::from_config(" pt-br "), Language::PtBr);
        assert_eq!(Language::from_config("pt-pt"), Language::PtBr);
        assert_eq!(Language::from_config(""), Language::PtBr);
    }
}
