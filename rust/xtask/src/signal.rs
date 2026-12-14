//! Confere o sinal de vídeo da placa sem monitor. O firmware amostra os oito pinos do HDMI a cada
//! ciclo do sistema (`board/src/probe.rs`), algumas linhas por vez; aqui o DVI é decodificado como
//! um monitor faria, até ter o quadro inteiro. A imagem que sai nos pinos vai para um PNG.

use crate::board::{self, Lines};
use std::io::Write;
use std::time::Duration;

/// O quadro tem 480 linhas a 60 Hz; a largura e o comprimento da linha mudam com o relógio da placa
/// (`interface::video::h_active`).
const HEIGHT: usize = 480;
const V_TOTAL: usize = 525;
/// linhas com o sincronismo vertical
const V_SYNC: std::ops::Range<usize> = 490..492;

/// Símbolos de controle, pela ordem de (C1 C0). Na pista 0, C0 é o sincronismo horizontal e C1 o
/// vertical, os dois ativos em 0.
const CTRL: [u16; 4] = [0x354, 0x0AB, 0x154, 0x2AB];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Symbol {
    Control(u8),
    Data(u8),
}

fn decode(sym: u16) -> Symbol {
    if let Some(c) = CTRL.iter().position(|&s| s == sym) {
        return Symbol::Control(c as u8);
    }
    let q = if sym & 0x200 != 0 { !sym } else { sym } & 0xFF;
    let differs = (q ^ q << 1) & 0xFE;
    let d = if sym & 0x100 != 0 {
        differs
    } else {
        !differs & 0xFE
    };
    Symbol::Data((d | q & 1) as u8)
}

/// Uma linha inteira, do começo de um pulso horizontal ao começo do seguinte.
#[derive(Debug, PartialEq)]
struct Line {
    /// pontos do pulso, entre ele e a imagem, da imagem, e dela até o próximo pulso
    sync: usize,
    back: usize,
    active: usize,
    front: usize,
    /// sincronismo vertical ativo no próximo pulso
    vsync: bool,
    rgb: Vec<[u8; 3]>,
}

/// A sonda lê os pinos no próprio relógio que os aciona, e num relógio alto a leitura cai em cima
/// da troca: uma vez ou outra o fio que sobe já subiu e o que desce ainda não. Um par assim está
/// trocando, e o bit é o contrário do anterior. Devolve quantas amostras foram arrumadas, ou um
/// erro se são tantas que há um fio preso.
fn settle(samples: &mut [u8]) -> Result<usize, String> {
    let mut fixed = 0;
    let mut last = 0x55;
    for s in samples.iter_mut() {
        // nos bits pares: os pares com os dois fios no mesmo nível
        let same = !(*s ^ *s >> 1) & 0x55;
        if same != 0 {
            let both = same | same << 1;
            *s = *s & !both | !last & both;
            fixed += 1;
        }
        last = *s;
    }
    if fixed * 1000 > samples.len() {
        return Err(format!(
            "um par diferencial com os dois fios no mesmo nível em {fixed} de {} amostras",
            samples.len()
        ));
    }
    Ok(fixed)
}

/// As linhas inteiras de uma captura. `samples`: bit 0 = GPIO 32; os pares são 36/37 (pista 0),
/// 34/35 (pista 1), 32/33 (pista 2) e 38/39 (relógio), o primeiro de cada um o positivo.
fn lines(samples: &[u8]) -> Result<Vec<Line>, String> {
    let bit = |s: u8, n: u8| s >> n & 1;
    let clock = |i: usize| bit(samples[i], 6);
    if (0..samples.len() - 10).any(|i| clock(i) == clock(i + 5) || clock(i) != clock(i + 10)) {
        return Err("o relógio não é de 10 bits (5 altos e 5 baixos)".into());
    }
    let symbol = |at: usize, pin: u8| {
        (0..10).fold(0u16, |v, k| v | u16::from(bit(samples[at + k], pin)) << k)
    };
    let count = |phase: usize| (samples.len() - phase) / 10;
    let controls = |phase: &usize| {
        (0..count(*phase))
            .filter(|n| CTRL.contains(&symbol(phase + 10 * n, 4)))
            .count()
    };
    let phase = (0..10).max_by_key(controls).unwrap_or(0);
    let symbols: Vec<[Symbol; 3]> = (0..count(phase))
        .map(|n| [4, 2, 0].map(|pin| decode(symbol(phase + 10 * n, pin))))
        .collect();

    let hsync = |s: &[Symbol; 3]| matches!(s[0], Symbol::Control(c) if c & 1 == 0);
    let starts: Vec<usize> = (1..symbols.len())
        .filter(|&n| hsync(&symbols[n]) && !hsync(&symbols[n - 1]))
        .collect();
    starts
        .windows(2)
        .map(|w| {
            let line = &symbols[w[0]..w[1]];
            let data = |s: &&[Symbol; 3]| matches!(s[0], Symbol::Data(_));
            let sync = line.iter().take_while(|s| hsync(s)).count();
            let active = line.iter().filter(data).count();
            let front = match active {
                0 => 0,
                _ => line.iter().rev().take_while(|s| !data(s)).count(),
            };
            let mut rgb = Vec::new();
            for s in line {
                match s {
                    [Symbol::Data(b), Symbol::Data(g), Symbol::Data(r)] => rgb.push([*r, *g, *b]),
                    // nas pistas 1 e 2 os sinais de controle são sempre 0
                    [Symbol::Control(_), Symbol::Control(0), Symbol::Control(0)] => {}
                    other => return Err(format!("pistas fora de passo: {other:?}")),
                }
            }
            Ok(Line {
                sync,
                back: line.len() - sync - active - front,
                active,
                front,
                vsync: matches!(symbols[w[1]][0], Symbol::Control(c) if c & 2 == 0),
                rgb,
            })
        })
        .collect()
}

/// Pede as amostras a partir da linha `from` da tela.
fn capture(port: &mut Lines, from: usize) -> Result<Vec<u8>, String> {
    let packet = [0xFC, (from & 0x7F) as u8, (from >> 7) as u8];
    port.port.write_all(&packet).map_err(|e| e.to_string())?;
    let mut samples = Vec::new();
    loop {
        let line = port
            .next(Duration::from_secs(5))
            .ok_or("a placa não mandou o sinal (ela só manda no menu ou num jogo)")?;
        let Some(hex) = line.strip_prefix("sinal: ") else {
            continue;
        };
        if hex == "fim" {
            return Ok(samples);
        }
        for k in (0..hex.len()).step_by(2) {
            let byte = hex
                .get(k..k + 2)
                .and_then(|b| u8::from_str_radix(b, 16).ok());
            samples.push(byte.ok_or("linha de sinal cortada")?);
        }
    }
}

/// `cargo xtask signal [--port COM5] [saida.png]`, com a placa no menu ou num jogo, que para
/// enquanto a tela é lida
pub fn signal(args: &[String]) -> Result<bool, String> {
    let at = args.iter().position(|a| a == "--port");
    let asked = at.and_then(|at| args.get(at + 1)).map(String::as_str);
    let out = args
        .iter()
        .enumerate()
        .find(|(k, _)| at.is_none_or(|at| *k != at && *k != at + 1))
        .map_or("target/signal.png", |(_, a)| a);
    let mut port = board::open(&board::find_port(asked)?)?;
    let mut khz = 0;
    while let Some(line) = port.next(Duration::from_millis(1500)) {
        if let Some(rest) = line.strip_prefix("relogio: ") {
            khz = rest
                .split(' ')
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
        }
    }

    // shortcut: a largura vem do relógio, como no firmware; se um dia houver outro modo, ler da linha
    let width = interface::video::h_active(khz > 300_000);
    let mut image = image::RgbImage::new(width as u32, HEIGHT as u32);
    let (mut y, mut shape) = (0, None);
    let (mut taken, mut fixed) = (0, 0);
    while y < V_TOTAL {
        // A captura começa na virada para a linha pedida, e a primeira linha inteira (de pulso a
        // pulso) é a seguinte a ela.
        let mut samples = capture(&mut port, (y + V_TOTAL - 1) % V_TOTAL)?;
        taken += samples.len();
        let found = settle(&mut samples)
            .and_then(|n| {
                fixed += n;
                lines(&samples)
            })
            .map_err(|e| format!("linhas a partir da {y}: {e}"))?;
        if found.is_empty() {
            return Err(format!("nenhuma linha inteira a partir da {y}"));
        }
        for line in found {
            if y == V_TOTAL {
                break;
            }
            let wrong = |what: &str| {
                Err(format!(
                    "linha {y}: {what}: {:?}",
                    (line.sync, line.back, line.active, line.front, line.vsync)
                ))
            };
            if line.active != if y < HEIGHT { width } else { 0 } || line.rgb.len() != line.active {
                return wrong("imagem fora do lugar");
            }
            if line.vsync != V_SYNC.contains(&y) {
                return wrong("sincronismo vertical fora do lugar");
            }
            let total = line.sync + line.back + line.active + line.front;
            if y < HEIGHT {
                let this = (total, line.sync, line.back, line.front);
                if *shape.get_or_insert(this) != this {
                    return wrong("linha diferente das outras");
                }
                for (x, &rgb) in line.rgb.iter().enumerate() {
                    image.put_pixel(x as u32, y as u32, image::Rgb(rgb));
                }
            } else if shape.is_some_and(|s| (s.0, s.1) != (total, line.sync)) {
                return wrong("linha apagada diferente das outras");
            }
            y += 1;
        }
    }
    image.save(out).map_err(|e| format!("{out}: {e}"))?;
    let (total, sync, back, front) = shape.unwrap_or_default();
    let khz = f64::from(khz);
    println!(
        "sinal certo nas {V_TOTAL} linhas: {width}x{HEIGHT}, linha de {total} pontos (imagem {width}, borda {front}, pulso {sync}, resto {back})"
    );
    println!(
        "ponto a {:.3} MHz, {:.3} kHz, {:.3} Hz; imagem em {out}",
        khz / 10_000.0,
        khz / 10.0 / total as f64,
        khz * 100.0 / total as f64 / V_TOTAL as f64
    );
    println!("{fixed} de {taken} amostras pegaram um fio no meio da troca");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Os pinos enquanto saem `symbols` (pistas 0, 1 e 2), a partir do bit `skip`.
    fn pins(symbols: &[[u16; 3]], skip: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for lanes in symbols {
            for k in 0..10 {
                let pair = |on: bool| if on { 0b01 } else { 0b10 };
                let [blue, green, red] = lanes.map(|s| pair(s >> k & 1 != 0));
                out.push(red | green << 2 | blue << 4 | pair(k < 5) << 6);
            }
        }
        out.split_off(skip)
    }

    #[test]
    fn finds_lines_at_any_bit_offset() {
        // 4 pontos de imagem (preto 0x10: símbolo 0x1F0; branco 0xEF: 0x2F0), 1 + 2 + 3 apagados
        let mut line = vec![[0x1F0, 0x2F0, 0x1F0]; 4];
        line.extend([[CTRL[3], CTRL[0], CTRL[0]]]);
        line.extend([[CTRL[2], CTRL[0], CTRL[0]]; 2]);
        line.extend([[CTRL[3], CTRL[0], CTRL[0]]; 3]);
        let three: Vec<_> = line.iter().cycle().take(30).copied().collect();
        let (low, high) = (decode(0x1F0), decode(0x2F0));
        let (Symbol::Data(low), Symbol::Data(high)) = (low, high) else {
            panic!("símbolos de dados");
        };
        for skip in [0, 7, 13] {
            let found = lines(&pins(&three, skip)).unwrap();
            assert_eq!(found.len(), 2, "{skip}");
            assert_eq!(
                found[0],
                Line {
                    sync: 2,
                    back: 3,
                    active: 4,
                    front: 1,
                    vsync: false,
                    rgb: vec![[low, high, low]; 4],
                }
            );
        }
    }

    #[test]
    fn late_edges_are_settled_and_a_stuck_wire_is_not() {
        let line: Vec<_> = (0..200).map(|k| [0x1F0 ^ k, 0x2F0, CTRL[0]]).collect();
        let good = pins(&line, 0);
        // num bit que trocou, o fio que desce ainda está alto
        let at = (1..good.len())
            .find(|&i| (good[i] ^ good[i - 1]) & 0b11_0000 != 0)
            .unwrap();
        let mut late = good.clone();
        late[at] |= 0b11_0000;
        assert_eq!(settle(&mut late), Ok(1));
        assert_eq!(late, good);

        let mut stuck = good;
        stuck.iter_mut().for_each(|s| *s |= 0b01_0000);
        assert!(settle(&mut stuck).is_err());
    }
}
