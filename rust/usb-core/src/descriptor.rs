//! Descritor de configuração USB: acha a interface de controle e o endpoint por onde chegam os
//! botões. Dois tipos de controle: HID (a classe padrão de joysticks e gamepads) e XInput (o
//! formato do controle de Xbox 360, que não é HID).

/// pedidos padrão de `bRequest`
pub mod request {
    pub const SET_ADDRESS: u8 = 5;
    pub const GET_DESCRIPTOR: u8 = 6;
    pub const SET_CONFIGURATION: u8 = 9;
    /// da classe HID
    pub const SET_IDLE: u8 = 0x0A;
}

/// tipos de descritor
pub mod kind {
    pub const DEVICE: u8 = 1;
    pub const CONFIGURATION: u8 = 2;
    pub const INTERFACE: u8 = 4;
    pub const ENDPOINT: u8 = 5;
    pub const HID: u8 = 0x21;
    pub const HID_REPORT: u8 = 0x22;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadKind {
    /// classe HID; o formato do relatório vem no descritor de relatório, de `report_len` bytes
    Hid { report_len: u16 },
    /// controle de Xbox 360 e compatíveis: relatório fixo de 20 bytes
    Xinput,
}

/// Onde ler os botões de um controle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadEndpoint {
    /// valor para o SET_CONFIGURATION
    pub configuration: u8,
    pub interface: u8,
    /// número do endpoint de interrupção de entrada (sem o bit de direção)
    pub endpoint: u8,
    pub max_packet: u16,
    /// de quantos em quantos quadros (ms) o aparelho quer ser consultado
    pub interval: u8,
    /// número do endpoint de interrupção de saída da mesma interface (0 = não tem): por onde vão
    /// os comandos para o controle, como o da luz do jogador
    pub out_endpoint: u8,
    pub kind: PadKind,
}

/// Pedido de controle de 8 bytes: `request_type`, `request`, `value`, `index` e `length`.
pub const fn setup(request_type: u8, request: u8, value: u16, index: u16, length: u16) -> [u8; 8] {
    let (v, i, l) = (
        value.to_le_bytes(),
        index.to_le_bytes(),
        length.to_le_bytes(),
    );
    [request_type, request, v[0], v[1], i[0], i[1], l[0], l[1]]
}

/// Procura no descritor de configuração (com as interfaces e os endpoints que vêm junto) a
/// primeira interface de controle com um endpoint de interrupção de entrada, e o de saída dela se
/// houver. Teclado e mouse (HID de boot) ficam de fora.
pub fn find_pad(config: &[u8]) -> Option<PadEndpoint> {
    let configuration = *config.get(5)?;
    // (interface, tipo) da interface que está sendo lida, se ela serve
    let mut current: Option<(u8, PadKind)> = None;
    let mut found: Option<PadEndpoint> = None;
    let mut out_endpoint = 0;
    let mut at = 0;
    while at + 2 <= config.len() {
        let len = usize::from(config[at]);
        if len < 2 || at + len > config.len() {
            break;
        }
        let d = &config[at..at + len];
        match d[1] {
            kind::INTERFACE if len >= 9 => {
                if found.is_some() {
                    // acabou a interface do controle
                    break;
                }
                out_endpoint = 0;
                let (class, subclass, protocol) = (d[5], d[6], d[7]);
                current = match (class, subclass, protocol) {
                    (0x03, 1, 1 | 2) => None, // teclado ou mouse de boot
                    (0x03, _, _) => Some((d[2], PadKind::Hid { report_len: 0 })),
                    (0xFF, 0x5D, 0x01) => Some((d[2], PadKind::Xinput)),
                    _ => None,
                };
            }
            kind::HID if len >= 9 && d[6] == kind::HID_REPORT => {
                if let Some((_, PadKind::Hid { report_len })) = &mut current {
                    *report_len = u16::from_le_bytes([d[7], d[8]]);
                }
            }
            // só os do tipo interrupção (3); o bit 7 do endereço é a direção (1 = entrada)
            kind::ENDPOINT if len >= 7 && d[3] & 3 == 3 => {
                if let Some((interface, kind)) = current {
                    if d[2] & 0x80 == 0 {
                        if out_endpoint == 0 {
                            out_endpoint = d[2] & 0x0F;
                        }
                    } else if found.is_none() {
                        found = Some(PadEndpoint {
                            configuration,
                            interface,
                            endpoint: d[2] & 0x0F,
                            max_packet: u16::from_le_bytes([d[4], d[5]]) & 0x7FF,
                            interval: d[6].max(1),
                            out_endpoint: 0,
                            kind,
                        });
                    }
                }
            }
            _ => {}
        }
        at += len;
    }
    found.map(|pad| PadEndpoint {
        out_endpoint,
        ..pad
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Controle HID comum: uma interface, um endpoint de entrada.
    const HID_PAD: [u8; 34] = [
        9, 2, 34, 0, 1, 1, 0, 0x80, 50, // configuração 1
        9, 4, 0, 0, 1, 3, 0, 0, 0, // interface 0, HID
        9, 0x21, 0x10, 0x01, 0, 1, 0x22, 101, 0, // HID, relatório de 101 bytes
        7, 5, 0x81, 3, 8, 0, 10, // EP1 IN, interrupção, 8 bytes, 10 ms
    ];

    #[test]
    fn finds_hid_pad() {
        assert_eq!(
            find_pad(&HID_PAD),
            Some(PadEndpoint {
                configuration: 1,
                interface: 0,
                endpoint: 1,
                max_packet: 8,
                interval: 10,
                out_endpoint: 0,
                kind: PadKind::Hid { report_len: 101 },
            })
        );
    }

    /// Controle de Xbox 360: classe do fabricante, com um descritor próprio no meio.
    #[test]
    fn finds_xinput_pad() {
        let config = [
            9, 2, 48, 0, 1, 1, 0, 0xA0, 250, // configuração
            9, 4, 0, 0, 2, 0xFF, 0x5D, 0x01, 0, // interface 0, XInput
            17, 0x21, 0x10, 0x01, 0x01, 0x25, 0x81, 0x14, 0, 0, 0, 0, 0x13, 0x01, 0x08, 0, 0, 7, 5,
            0x81, 3, 32, 0, 4, // EP1 IN
            7, 5, 0x01, 3, 32, 0, 8, // EP1 OUT
        ];
        let pad = find_pad(&config).expect("interface XInput");
        assert_eq!(pad.kind, PadKind::Xinput);
        assert_eq!((pad.endpoint, pad.max_packet, pad.interval), (1, 32, 4));
        assert_eq!(pad.out_endpoint, 1);
    }

    /// O endpoint de saída vale só se for da interface do controle, venha antes ou depois do de
    /// entrada; o de outra interface não conta.
    #[test]
    fn out_endpoint_belongs_to_the_pad_interface() {
        let config = [
            9, 2, 55, 0, 2, 1, 0, 0x80, 50, // configuração, 2 interfaces
            9, 4, 0, 0, 1, 0xFF, 0, 0, 0, // interface 0: outra coisa
            7, 5, 0x03, 3, 8, 0, 1, // EP3 OUT (não é do controle)
            9, 4, 1, 0, 2, 3, 0, 0, 0, // interface 1, HID
            9, 0x21, 0x10, 0x01, 0, 1, 0x22, 50, 0, // HID
            7, 5, 0x02, 3, 64, 0, 1, // EP2 OUT, antes do de entrada
            7, 5, 0x81, 3, 64, 0, 4, // EP1 IN
        ];
        let pad = find_pad(&config).expect("interface HID");
        assert_eq!((pad.interface, pad.endpoint, pad.out_endpoint), (1, 1, 2));
        // sem o de saída da interface 1, o da interface 0 não entra no lugar
        let mut none = config;
        none[9 + 9 + 7 + 9 + 9 + 3] = 1; // o EP2 OUT vira isócrono
        assert_eq!(find_pad(&none).map(|pad| pad.out_endpoint), Some(0));
    }

    /// Teclado de boot não é controle; cortado no meio ou vazio também não dá nada (sem pânico).
    #[test]
    fn rejects_what_is_not_a_pad() {
        let mut keyboard = HID_PAD;
        keyboard[9 + 6] = 1;
        keyboard[9 + 7] = 1;
        assert_eq!(find_pad(&keyboard), None);
        for cut in 0..HID_PAD.len() {
            assert_eq!(find_pad(&HID_PAD[..cut]), None);
        }
    }

    #[test]
    fn setup_packet_layout() {
        assert_eq!(
            setup(0x80, request::GET_DESCRIPTOR, 0x0100, 0, 64),
            [0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x40, 0x00]
        );
    }
}
