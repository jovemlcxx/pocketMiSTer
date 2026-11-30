//! Do relatório de um controle USB para os botões do console, no formato do controle de SNES.
//!
//! Controle HID: o descritor de relatório diz onde ficam os botões, o direcional (hat) e os
//! eixos ([`Layout::parse`]). O que ele não diz é qual botão é qual: cada fabricante numera de
//! um jeito, então a ordem vem de [`button_map`]. XInput tem relatório fixo.
//!
//! shortcut: só os dois mapas de botões abaixo; controle com outra ordem aparece com os botões
//! trocados e ganha um mapa próprio pelo VID e PID (ou o ajuste pelo menu, no item 12 do mapa).

/// bits do controle de SNES, na ordem em que saem do conector
pub mod snes {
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

/// Um campo do relatório: posição e tamanho em bits, e a faixa de valores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub offset: u16,
    pub bits: u8,
    pub min: i32,
    pub max: i32,
}

/// quantos botões do relatório são lidos
pub const MAX_BUTTONS: usize = 16;

/// Onde está cada coisa no relatório de um controle HID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// 0 = o relatório não começa com um byte de identificação
    pub report_id: u8,
    /// posição em bits do botão 1, 2, ... (`None` = o controle não tem)
    pub buttons: [Option<u16>; MAX_BUTTONS],
    pub hat: Option<Field>,
    pub x: Option<Field>,
    pub y: Option<Field>,
}

/// `bits` bits a partir do bit `offset` (o menos significativo primeiro); 0 fora do relatório.
fn bits(report: &[u8], offset: usize, bits: usize) -> u32 {
    let mut v = 0;
    for k in 0..bits.min(32) {
        let at = offset + k;
        if report.get(at / 8).is_some_and(|b| b & (1 << (at % 8)) != 0) {
            v |= 1 << k;
        }
    }
    v
}

impl Field {
    /// Valor do campo, com sinal se a faixa tem negativos.
    fn read(&self, report: &[u8]) -> i32 {
        let n = usize::from(self.bits);
        let raw = bits(report, usize::from(self.offset), n);
        if self.min < 0 && n < 32 && raw & (1 << (n - 1)) != 0 {
            (raw | (u32::MAX << n)) as i32
        } else {
            raw as i32
        }
    }
}

impl Layout {
    /// Lê o descritor de relatório HID e guarda os campos da primeira coleção de joystick ou
    /// gamepad. `None` se o descritor não tem uma, ou se ela não tem botões nem direcional.
    pub fn parse(desc: &[u8]) -> Option<Layout> {
        let mut out = Layout {
            report_id: 0,
            buttons: [None; MAX_BUTTONS],
            hat: None,
            x: None,
            y: None,
        };
        // estado global do descritor
        let (mut page, mut min, mut max, mut size, mut count, mut id) =
            (0u32, 0i32, 0i32, 0u32, 0u32, 0u8);
        // usos locais: até 16 avulsos, ou uma faixa
        let mut usages = [0u32; 16];
        let (mut n_usages, mut usage_min, mut usage_max) = (0usize, 0u32, 0u32);
        // posição no relatório em andamento, profundidade das coleções e a do controle (0 = fora)
        let (mut pos, mut depth, mut pad_depth) = (0u32, 0u32, 0u32);
        let mut found = false;
        let mut at = 0;
        while at < desc.len() {
            let prefix = desc[at];
            if prefix == 0xFE {
                // item longo: não usamos nenhum
                at += 3 + usize::from(*desc.get(at + 1)?);
                continue;
            }
            let len = [0, 1, 2, 4][usize::from(prefix & 3)];
            let data = desc.get(at + 1..at + 1 + len)?;
            at += 1 + len;
            let unsigned = data
                .iter()
                .rev()
                .fold(0u32, |v, &b| (v << 8) | u32::from(b));
            let signed = match len {
                1 => i32::from(unsigned as u8 as i8),
                2 => i32::from(unsigned as u16 as i16),
                _ => unsigned as i32,
            };
            match prefix & 0xFC {
                // globais
                0x04 => page = unsigned,
                0x14 => min = signed,
                0x24 => max = signed,
                0x74 => size = unsigned,
                0x94 => count = unsigned,
                0x84 => {
                    id = unsigned as u8;
                    pos = 0;
                }
                // locais
                0x08 => {
                    if n_usages < usages.len() {
                        usages[n_usages] = unsigned;
                        n_usages += 1;
                    }
                }
                0x18 => usage_min = unsigned,
                0x28 => usage_max = unsigned,
                // coleção: a de aplicação com uso joystick (4) ou gamepad (5) é a do controle
                0xA0 => {
                    depth += 1;
                    let usage = usages[0];
                    if pad_depth == 0 && unsigned == 1 && page == 1 && matches!(usage, 4 | 5) {
                        pad_depth = depth;
                    }
                }
                0xC0 => {
                    if depth == pad_depth && pad_depth != 0 {
                        break;
                    }
                    depth = depth.saturating_sub(1);
                }
                // entrada: `count` campos de `size` bits
                0x80 => {
                    let constant = unsigned & 1 != 0;
                    let wanted = pad_depth != 0 && !constant && (!found || id == out.report_id);
                    for k in 0..count.min(64) {
                        if !wanted {
                            break;
                        }
                        let usage = if n_usages > 0 {
                            usages[(k as usize).min(n_usages - 1)]
                        } else {
                            usage_min.saturating_add(k).min(usage_max)
                        };
                        // o descritor vem do aparelho: tamanhos absurdos param aqui, sem estourar
                        let Ok(offset) = u16::try_from(pos.saturating_add(k.saturating_mul(size)))
                        else {
                            break;
                        };
                        let field = Field {
                            offset,
                            bits: size.min(32) as u8,
                            min,
                            max,
                        };
                        let slot = match (page, usage) {
                            (9, 1..=16) if size == 1 => {
                                out.buttons[usage as usize - 1] = Some(field.offset);
                                None
                            }
                            (1, 0x30) => Some(&mut out.x),
                            (1, 0x31) => Some(&mut out.y),
                            (1, 0x39) => Some(&mut out.hat),
                            _ => continue,
                        };
                        if let Some(slot) = slot
                            && slot.is_none()
                        {
                            *slot = Some(field);
                        }
                        if !found {
                            found = true;
                            out.report_id = id;
                        }
                    }
                    pos = pos.saturating_add(size.saturating_mul(count));
                }
                _ => {}
            }
            // todo item principal zera os usos locais
            if prefix & 0x0C == 0 {
                n_usages = 0;
                usage_min = 0;
                usage_max = 0;
            }
        }
        let has_dpad = out.hat.is_some() || (out.x.is_some() && out.y.is_some());
        (found && (has_dpad || out.buttons.iter().any(Option::is_some))).then_some(out)
    }

    /// Os botões de um relatório, no formato do SNES. Relatório de outro tipo (identificação
    /// diferente) devolve `None`: os botões ficam como estavam.
    pub fn decode(&self, map: &ButtonMap, report: &[u8]) -> Option<u16> {
        let report = if self.report_id != 0 {
            if *report.first()? != self.report_id {
                return None;
            }
            &report[1..]
        } else {
            report
        };
        let mut pad = 0;
        for (button, target) in self.buttons.iter().zip(map.0) {
            if let Some(offset) = button
                && bits(report, usize::from(*offset), 1) != 0
            {
                pad |= target;
            }
        }
        if let Some(hat) = self.hat {
            // 8 direções a partir do norte, no sentido horário; fora disso é o centro
            pad |= match hat.read(report) - hat.min {
                0 => snes::UP,
                1 => snes::UP | snes::RIGHT,
                2 => snes::RIGHT,
                3 => snes::DOWN | snes::RIGHT,
                4 => snes::DOWN,
                5 => snes::DOWN | snes::LEFT,
                6 => snes::LEFT,
                7 => snes::UP | snes::LEFT,
                _ => 0,
            };
        }
        // eixos: o quarto de cada ponta da faixa conta como direção
        for (axis, low, high) in [
            (self.x, snes::LEFT, snes::RIGHT),
            (self.y, snes::UP, snes::DOWN),
        ] {
            if let Some(axis) = axis {
                let (v, quarter) = (axis.read(report), (axis.max - axis.min) / 4);
                if quarter > 0 && v < axis.min + quarter {
                    pad |= low;
                } else if quarter > 0 && v > axis.max - quarter {
                    pad |= high;
                }
            }
        }
        Some(pad)
    }
}

/// O botão do SNES que cada botão HID (1, 2, ...) aperta; 0 = nenhum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonMap(pub [u16; MAX_BUTTONS]);

/// Ordem dos controles "de SNES" USB genéricos e dos adaptadores (X A B Y L R - - Select Start).
pub const GENERIC: ButtonMap = ButtonMap([
    snes::X,
    snes::A,
    snes::B,
    snes::Y,
    snes::L,
    snes::R,
    snes::L,
    snes::R,
    snes::SELECT,
    snes::START,
    0,
    0,
    0,
    0,
    0,
    0,
]);

/// Ordem dos controles da 8BitDo no modo DInput (A B - X Y - L R L2 R2 Select Start).
pub const EIGHTBITDO: ButtonMap = ButtonMap([
    snes::A,
    snes::B,
    0,
    snes::X,
    snes::Y,
    0,
    snes::L,
    snes::R,
    snes::L,
    snes::R,
    snes::SELECT,
    snes::START,
    0,
    0,
    0,
    0,
]);

/// O mapa de botões de um controle HID, pelo fabricante.
pub fn button_map(vid: u16, _pid: u16) -> &'static ButtonMap {
    match vid {
        0x2DC8 => &EIGHTBITDO,
        _ => &GENERIC,
    }
}

/// Os botões de um relatório de controle XInput (Xbox 360). O A do Xbox fica embaixo, onde o
/// SNES tem o B, e assim por diante: vale a posição, não a letra. O analógico esquerdo também
/// serve de direcional.
pub fn decode_xinput(report: &[u8]) -> Option<u16> {
    // relatório de botões: tipo 0x00 e 20 bytes
    if report.len() < 14 || report[0] != 0x00 {
        return None;
    }
    let buttons = u16::from_le_bytes([report[2], report[3]]);
    let map = [
        (0x0001, snes::UP),
        (0x0002, snes::DOWN),
        (0x0004, snes::LEFT),
        (0x0008, snes::RIGHT),
        (0x0010, snes::START),
        (0x0020, snes::SELECT),
        (0x0100, snes::L),
        (0x0200, snes::R),
        (0x1000, snes::B),
        (0x2000, snes::A),
        (0x4000, snes::Y),
        (0x8000, snes::X),
    ];
    let mut pad = 0;
    for (bit, target) in map {
        if buttons & bit != 0 {
            pad |= target;
        }
    }
    let (x, y) = (
        i16::from_le_bytes([report[6], report[7]]),
        i16::from_le_bytes([report[8], report[9]]),
    );
    const EDGE: i16 = 16_000;
    if x < -EDGE {
        pad |= snes::LEFT;
    } else if x > EDGE {
        pad |= snes::RIGHT;
    }
    // no XInput o eixo Y cresce para cima
    if y > EDGE {
        pad |= snes::UP;
    } else if y < -EDGE {
        pad |= snes::DOWN;
    }
    Some(pad)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Controle "de SNES" USB genérico (0810:e501): X e Y de 8 bits e 10 botões, sem
    /// identificação de relatório.
    const GENERIC_SNES: [u8; 89] = [
        0x05, 0x01, 0x09, 0x04, 0xA1, 0x01, 0xA1, 0x02, 0x75, 0x08, 0x95, 0x02, 0x15, 0x00, 0x26,
        0xFF, 0x00, 0x35, 0x00, 0x46, 0xFF, 0x00, 0x09, 0x30, 0x09, 0x31, 0x81, 0x02, 0x95, 0x03,
        0x81, 0x01, 0x75, 0x01, 0x95, 0x04, 0x25, 0x01, 0x45, 0x01, 0x81, 0x01, 0x65, 0x00, 0x75,
        0x01, 0x95, 0x0A, 0x25, 0x01, 0x45, 0x01, 0x05, 0x09, 0x19, 0x01, 0x29, 0x0A, 0x81, 0x02,
        0x06, 0x00, 0xFF, 0x75, 0x01, 0x95, 0x02, 0x25, 0x01, 0x45, 0x01, 0x09, 0x01, 0x81, 0x02,
        0xC0, 0xA1, 0x02, 0x75, 0x08, 0x95, 0x04, 0x46, 0xFF, 0x00, 0x26, 0xFF, 0x00, 0xC0,
    ];

    #[test]
    fn parses_generic_snes_pad() {
        let layout = Layout::parse(&GENERIC_SNES).expect("controle");
        assert_eq!(layout.report_id, 0);
        assert_eq!(
            layout.x,
            Some(Field {
                offset: 0,
                bits: 8,
                min: 0,
                max: 255
            })
        );
        assert_eq!(
            layout.y,
            Some(Field {
                offset: 8,
                bits: 8,
                min: 0,
                max: 255
            })
        );
        assert_eq!(layout.hat, None);
        // 2 eixos + 3 bytes fixos + 4 bits fixos, depois os 10 botões
        assert_eq!(layout.buttons[0], Some(44));
        assert_eq!(layout.buttons[9], Some(53));
        assert_eq!(layout.buttons[10], None);

        // parado: eixos no meio
        let idle = [0x7F, 0x7F, 0, 0x80, 0x80, 0x0F, 0x00, 0x00];
        assert_eq!(layout.decode(&GENERIC, &idle), Some(0));
        // esquerda + cima, botão 2 (A) e botão 10 (Start)
        let mut r = idle;
        r[0] = 0x00;
        r[1] = 0x00;
        r[5] |= 0x20;
        r[6] |= 0x20;
        assert_eq!(
            layout.decode(&GENERIC, &r),
            Some(snes::LEFT | snes::UP | snes::A | snes::START)
        );
        // direita + baixo
        r = idle;
        r[0] = 0xFF;
        r[1] = 0xFF;
        assert_eq!(layout.decode(&GENERIC, &r), Some(snes::RIGHT | snes::DOWN));
    }

    /// Gamepad com identificação de relatório, 12 botões e hat de 4 bits (0-7, 8 = centro).
    const WITH_HAT: [u8; 44] = [
        0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, 0x85, 0x03, 0x05, 0x09, 0x19, 0x01, 0x29, 0x0C, 0x15,
        0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x0C, 0x81, 0x02, 0x95, 0x04, 0x81, 0x01, 0x05, 0x01,
        0x09, 0x39, 0x15, 0x00, 0x25, 0x07, 0x75, 0x04, 0x95, 0x01, 0x81, 0x42, 0xC0, 0xC0,
    ];

    #[test]
    fn parses_pad_with_hat_and_report_id() {
        let layout = Layout::parse(&WITH_HAT).expect("controle");
        assert_eq!(layout.report_id, 3);
        assert_eq!(layout.buttons[11], Some(11));
        assert_eq!(
            layout.hat,
            Some(Field {
                offset: 16,
                bits: 4,
                min: 0,
                max: 7
            })
        );
        // identificação 3, botão 1 (A da 8BitDo) e 12 (Start), hat para a esquerda (6)
        assert_eq!(
            layout.decode(&EIGHTBITDO, &[3, 0x01, 0x08, 0x06]),
            Some(snes::A | snes::START | snes::LEFT)
        );
        // hat no centro (8) e nada apertado
        assert_eq!(layout.decode(&EIGHTBITDO, &[3, 0, 0, 0x08]), Some(0));
        // relatório de outro tipo não mexe nos botões
        assert_eq!(layout.decode(&EIGHTBITDO, &[1, 0xFF, 0xFF, 0x00]), None);
    }

    /// Teclado (sem coleção de joystick), lixo e descritor cortado não viram controle, sem pânico.
    #[test]
    fn rejects_what_is_not_a_pad() {
        let keyboard = [
            0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x75, 0x01,
            0x95, 0x08, 0x81, 0x02, 0xC0,
        ];
        assert_eq!(Layout::parse(&keyboard), None);
        assert_eq!(Layout::parse(&[]), None);
        for cut in 0..GENERIC_SNES.len() {
            let _ = Layout::parse(&GENERIC_SNES[..cut]);
        }
        let mut x = 7u32;
        for _ in 0..2000 {
            let mut junk = [0u8; 48];
            for b in junk.iter_mut() {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                *b = (x >> 16) as u8;
            }
            if let Some(layout) = Layout::parse(&junk) {
                let _ = layout.decode(&GENERIC, &junk);
            }
        }
    }

    #[test]
    fn decodes_xinput() {
        let mut r = [0u8; 20];
        r[1] = 0x14;
        assert_eq!(decode_xinput(&r), Some(0));
        r[2] = 0x01 | 0x10; // cima + start
        r[3] = 0x10 | 0x80 | 0x02; // A (embaixo), Y (em cima), RB
        assert_eq!(
            decode_xinput(&r),
            Some(snes::UP | snes::START | snes::B | snes::X | snes::R)
        );
        // analógico todo para a esquerda e para baixo
        r[2] = 0;
        r[3] = 0;
        r[6..8].copy_from_slice(&(-32768i16).to_le_bytes());
        r[8..10].copy_from_slice(&(-32768i16).to_le_bytes());
        assert_eq!(decode_xinput(&r), Some(snes::LEFT | snes::DOWN));
        // relatório de outro tipo (LED, por exemplo) e curto demais
        r[0] = 0x01;
        assert_eq!(decode_xinput(&r), None);
        assert_eq!(decode_xinput(&[0; 4]), None);
    }
}
