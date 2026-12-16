# Parte elétrica

Tudo o que é preciso para ligar o pocketMiSTer está nesta página: o esquema dos controles, a pinagem completa do
header e os pinos que a placa usa por dentro.

A placa é a Waveshare RP2350-PiZero (chip RP2350B). As tabelas daqui vêm do esquema elétrico da Waveshare (conector
J5 para o header) e do código do firmware, e a ligação dos controles foi conferida numa placa de verdade.

> **Atenção:** o header tem o formato do Raspberry Pi, mas os números de GPIO **não** são os mesmos em todos os
> pinos. Não use uma tabela de Raspberry Pi para esta placa: use a desta página.

## Esquema de ligação dos controles

![Header de 40 pinos e os dois conectores de controle SNES](pocketmister-wiring.png)

O desenho também existe em vetor: [`pocketmister-wiring.svg`](pocketmister-wiring.svg).

A mesma ligação numa montagem de verdade, com o controle 1 (o GND está no pino 39, que também serve):

| No conector, pelo lado da solda | No header da placa |
|:---:|:---:|
| <img src="../docs/images/connector-wires.jpg" width="400" alt="Conector com os cinco fios soldados e os pinos identificados"> | <img src="../docs/images/header-wires.jpg" width="440" alt="Os cinco fios no header, com os pinos identificados"> |

### Conector de controle de Super Nintendo

O conector tem 7 pinos. Olhando o conector fêmea **por trás** (o lado onde se solda), o pino 1 fica no lado reto
e o pino 7 no lado arredondado.

| Pino do conector | Sinal | Cor no desenho |
|---|---|---|
| 1 | 5V | vermelho |
| 2 | clock | azul |
| 3 | latch | verde-azulado |
| 4 | data | amarelo |
| 5 | não usado | |
| 6 | não usado | |
| 7 | GND (terra) | preto |

### Controle 1

| Pino do conector | Sinal | Pino do header | GPIO |
|---|---|---|---|
| 1 | 5V | 2 | |
| 2 | clock | 19 | GPIO11 |
| 3 | latch | 23 | GPIO10 |
| 4 | data | 32 | GPIO9 |
| 7 | GND | 6 | |

### Controle 2

| Pino do conector | Sinal | Pino do header | GPIO |
|---|---|---|---|
| 1 | 5V | 4 | |
| 2 | clock | 29 | GPIO15 |
| 3 | latch | 21 | GPIO12 |
| 4 | data | 31 | GPIO6 |
| 7 | GND | 34 | |

Notas:

- Os dois pinos de 5V (2 e 4) são o mesmo ponto, e todos os pinos de GND também (6, 9, 14, 20, 25, 30, 34, 39).
  Pode usar qualquer um deles, e os dois controles podem dividir o mesmo.
- Clock e latch são saídas da placa. O data é entrada, com resistor de pull-up interno: sem controle ligado, a
  leitura dá "nenhum botão".
- Solde e mexa nos fios com a placa desligada.
- Testado com um receptor 8BitDo SN30 2.4G (versão para Super Nintendo original) no controle 1. O controle 2 usa a
  mesma leitura, mas ainda não foi testado com um controle de verdade.

## Pinagem completa do header de 40 pinos

Visto de cima, com o micro SD à esquerda: o pino 1 é o de dentro, no canto do micro SD, e o pino 2 fica ao lado
dele, na borda. Os ímpares ficam na fileira de dentro e os pares na fileira da borda.

| Uso | Sinal | Pino | Pino | Sinal | Uso |
|---|---|---|---|---|---|
| | 3V3 | 1 | 2 | 5V | controle 1: 5V |
| | GPIO2 | 3 | 4 | 5V | controle 2: 5V |
| | GPIO3 | 5 | 6 | GND | controle 1: GND |
| | GPIO14 | 7 | 8 | GPIO4 | |
| | GND | 9 | 10 | GPIO5 | |
| | GPIO17 | 11 | 12 | GPIO18 | |
| | GPIO27 | 13 | 14 | GND | |
| | GPIO22 | 15 | 16 | GPIO23 | |
| | 3V3 | 17 | 18 | GPIO24 | |
| controle 1: clock | GPIO11 | 19 | 20 | GND | |
| controle 2: latch | GPIO12 | 21 | 22 | GPIO25 | |
| controle 1: latch | GPIO10 | 23 | 24 | GPIO8 | |
| | GND | 25 | 26 | GPIO7 | |
| | GPIO0 | 27 | 28 | GPIO1 | |
| controle 2: clock | GPIO15 | 29 | 30 | GND | |
| controle 2: data | GPIO6 | 31 | 32 | GPIO9 | controle 1: data |
| | GPIO13 | 33 | 34 | GND | controle 2: GND |
| | GPIO19 | 35 | 36 | GPIO16 | |
| | GPIO26 | 37 | 38 | GPIO20 | |
| | GND | 39 | 40 | GPIO21 | |

Os pinos sem uso estão livres para projetos seus.

## Pinos que a placa usa por dentro

As partes numeradas estão na [foto do guia de montagem](../docs/build-guide.md#conheça-a-placa).

Estes não passam pelo header: já vêm ligados na própria placa.

| Parte | GPIO | Função |
|---|---|---|
| Saída mini HDMI | 32, 33 | par de dados 2 (+ e -) |
| | 34, 35 | par de dados 1 (+ e -) |
| | 36, 37 | par de dados 0 (+ e -) |
| | 38, 39 | par do clock (+ e -) |
| | 44, 45 | DDC, a conversa com o monitor (SDA e SCL) |
| | 46 | CEC |
| Cartão micro SD | 30 | SCK |
| | 31 | MOSI (CMD) |
| | 40 | MISO (D0) |
| | 43 | CS (D3) |
| Memória PSRAM | 47 | chip-select (o resto dos fios é dividido com a flash) |
| Porta "PIO-USB" | 28, 29 | D+ e D- do controle USB |
| Porta "USB" | | alimentação, gravação do firmware, porta serial e o cartão como disco no computador |

O vídeo e o som saem juntos pelo mini HDMI. O firmware ainda não usa o DDC nem o CEC.

## Memória PSRAM

A placa vem com o lugar da PSRAM vazio. O chip é o APS6404L-3SQR-SN, de 8 MB, com 8 pinos, soldado nas 8 ilhas
vazias ao lado do conector BAT. Confira a posição do pino 1 do chip antes de soldar. Sem ele o firmware funciona, mas só
abre jogos de NES gravados na flash. Os de Super Nintendo precisam dele.

## Controle USB

Um controle USB vai na porta "PIO-USB", com um adaptador OTG. Os 5V dele vêm da porta "USB", então a placa precisa
estar alimentada por ela. Aparelhos de baixa velocidade não funcionam nessa porta.

## Arquivos desta pasta

| Arquivo | O que é |
|---|---|
| `pocketmister-wiring.svg` / `.png` | Header de 40 pinos da RP2350-PiZero e os dois conectores de controle SNES |
| `_fonts.svgfrag` | Fontes IBM Plex Sans e Barlow (licença OFL) embutidas nos SVGs |

## Regerar o desenho

O esquema sai do gerador em Rust (dentro de `rust/`), que grava o SVG. O PNG é o mesmo SVG aberto num navegador
e salvo como imagem, com o dobro do tamanho.

```sh
cargo xtask schematic
```

O gerador também desenha `pocketmister-board.svg` (a placa com cada parte apontada, inclusive o lugar da PSRAM) e
há um manual de montagem em `pocketmister-manual.html`. Os dois usam uma foto da placa que não é nossa e por isso
ficam fora do repositório (`.gitignore`) até existir uma foto própria em `../referencias/fotos/rp2350-pizero-frente.jpg`.
