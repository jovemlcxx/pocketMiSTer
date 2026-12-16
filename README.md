# pocketMiSTer

Um videogame pequeno e aberto, feito com uma placa, um cartão de memória e controles de Super Nintendo.

Muita gente entrou na tecnologia pelo videogame: teve um em casa, quis saber como funcionava e foi atrás. Só que
console, computador e curso custam dinheiro, e muita gente com a mesma curiosidade ficou olhando de fora.

O pocketMiSTer é feito pensando nessa gente. Queremos que jogar, montar e programar caibam na vida de mais pessoas,
e que quem nunca se viu nesse meio encontre aqui um lugar. Por isso ele usa poucas peças, liga em TV ou monitor com
HDMI, tem o código e os esquemas abertos e a documentação toda em português. Dá para só jogar. Dá também para abrir o
projeto, ver como cada parte funciona e mudar o que quiser.

Por dentro tem uma placa com o microcontrolador RP2350 e dois emuladores escritos do zero, em Rust, para ela: um de NES
e um de Super Nintendo.

> O projeto está em alfa. Na placa já funcionam a imagem e o som pelo HDMI, o menu no estilo do MiSTer, os jogos
> do cartão SD, os saves, os controles de Super Nintendo e um controle USB. Os 215 jogos de NES da nossa coleção
> de teste rodam a 60 quadros por segundo. Os de Super Nintendo acabaram de chegar: 27 dos 37 que testamos abrem, e os
> outros 10 usam um chip extra no cartucho, que ainda não emulamos.

![Ligação dos controles na placa](hardware/pocketmister-wiring.png)

## Antes de começar

Ainda é um projeto em construção, e é justo saber disso antes de gastar dinheiro com peças:

- **Ele foi testado em uma placa só.** A sua pode se comportar um pouco diferente.
- **Tem solda.** O chip de memória é pequeno e pede calma. Se for a sua primeira solda, treine antes numa placa velha
  ou peça ajuda a quem já fez.
- **Precisa de um computador para gravar o programa na placa.** Pode ser emprestado: com a placa gravada e os jogos no
  cartão, ela funciona sozinha.
- **Ainda não temos uma estimativa de preço.** A placa e o chip costumam vir de fora do Brasil, então some o frete e o
  imposto antes de comprar.
- **Ainda não há uma caixa pronta para ele.**

Montar em grupo ajuda: o ferro de solda e o computador podem ser divididos, e o mesmo arquivo de firmware serve para
todas as placas.

## Por onde começar

| Você quer | Leia |
|---|---|
| Montar o seu | [Guia de montagem](docs/build-guide.md): peças, solda, gravação e primeira ligação |
| Ligar os fios | [Parte elétrica](hardware/README.md): esquema dos controles e pinagem completa da placa |
| Usar | [Guia de uso](docs/user-guide.md): menus, botões, ajustes, cartão e saves |
| Entender ou mexer no código | As seções abaixo e a [lista de documentos](#documentação) |

## O que ele faz hoje

| Parte | Estado |
|---|---|
| NES (Nintendinho) | Os cartuchos mais comuns |
| Super Nintendo | Jogos sem chip extra no cartucho, com o overclock ligado |
| Imagem | HDMI, 640x480 a 60 Hz, jogo em 4:3, com pixel perfeito e scanlines reguláveis |
| Som | Pelo HDMI, com todos os canais dos dois consoles e os chips de som extras de alguns cartuchos de NES |
| Jogos | No cartão micro SD (FAT32), até 256 de cada console |
| Cartão no computador | Com a placa ligada na USB, o cartão aparece como um pendrive |
| Controles | Dois de Super Nintendo pelos pinos da placa, ou um USB |
| Menu | Lista de jogos, favoritos, recentes, 9 esquemas de cores, português e inglês |
| Saves | Jogos com bateria gravam no cartão, ao lado da ROM e com o nome dela |
| Ainda falta | Salvar estado, subpastas no cartão, chips extras do Super Nintendo, outros consoles |

## Do que você precisa

- Uma Waveshare RP2350-PiZero, que já vem com 16 MB de flash, entrada de micro SD e saída mini HDMI.
- Um chip de memória PSRAM APS6404L-3SQR-SN, de 8 MB, soldado no espaço que a placa reserva para ele.
- Um cartão micro SD e um cabo ou adaptador de mini HDMI para HDMI.
- Um ou dois conectores de controle de Super Nintendo, com 5 fios cada.

A lista completa, com ferramentas e o passo a passo, está no [guia de montagem](docs/build-guide.md).

### Ligação dos controles, em resumo

| Sinal | Pino do conector SNES | Controle 1 (pino do header) | Controle 2 (pino do header) |
|---|---|---|---|
| 5V | 1 | 2 | 4 |
| clock | 2 | 19 | 29 |
| latch | 3 | 23 | 21 |
| data | 4 | 32 | 31 |
| GND | 7 | 6 | 34 |

O header desta placa **não** segue a numeração de GPIO do Raspberry Pi em todos os pinos. A pinagem dos 40 pinos e
dos pinos internos (HDMI, cartão, PSRAM, USB) está em [`hardware/README.md`](hardware/README.md).

## Como o projeto está organizado

Todo o código fica em [`rust/`](rust/), a parte elétrica em [`hardware/`](hardware/) e os textos sobre desempenho,
frontend e próximos consoles em [`docs/`](docs/).

Dentro de `rust/`, cada pasta cuida de uma coisa:

| Pasta | O que tem |
|---|---|
| `nes-core/` | O emulador de NES. O mesmo código roda no computador e na placa |
| `interface/` | O menu de jogos, no estilo do menu do MiSTer, com temas e fundos |
| `board/` | O firmware da placa, com vídeo, menu e controles |
| `app/` | O `nes_run`, que roda um jogo no computador e salva imagem e som |
| `xtask/` | Os comandos de apoio: testes, medição na placa, simulação das telas, esquemas e o pacote de jogos |
| `m33-bench/` e `bench-m33-fw/` | A bancada que mede quanto o emulador custa no processador da placa |

O que já foi feito e o que falta está em `rust/MAP.md`. As decisões de projeto, com o motivo de cada uma, estão em
`rust/DECISIONS.md`.

## Como o emulador é testado

O processador do NES bate instrução por instrução com o `nestest`, o teste de referência mais usado. Das ROMs de teste
da comunidade que dizem sozinhas se passaram, o emulador passa nas 130.

O vídeo tem duas versões, uma exata e outra rápida para a placa. As duas geram a mesma imagem, pixel por pixel, e o
mesmo som.

A imagem de cada jogo também é comparada com a do Mesen, por 90 segundos de jogo. Dos 215 jogos, 130 saem iguais em
todos os quadros e 77 têm diferenças mínimas. Os 8 que sobram, e o motivo de cada diferença, estão na ADR-018 de
`rust/DECISIONS.md`.

Na placa, os 215 jogos rodam com todo quadro dentro do prazo, sem overclock. O quadro tem 16,7 ms, e o jogo mediano
gasta 5,81 ms. As medidas estão em [`docs/optimization-plan.md`](docs/optimization-plan.md).

## Rodando no computador

Você precisa do Rust instalado (pelo `rustup`). Os comandos rodam de dentro da pasta `rust/`:

```sh
cargo xtask nestest                      # processador contra o teste de referência
cargo xtask identity                     # versão rápida contra a exata, quadro a quadro
cargo xtask blargg                       # ROMs de teste da comunidade (em referencias/nes-test-roms)
cargo xtask mesen Mesen.exe              # os jogos contra o Mesen, linha a linha da imagem
cargo test --workspace --release         # todos os testes
cargo run --release -p nes_run -- jogo.nes 600 tela.ppm --wav som.wav
cargo xtask simulate                     # telas do menu em PNG
```

## Gravando na placa

O passo a passo para quem está montando está no [guia de montagem](docs/build-guide.md). Aqui ficam os comandos
de quem desenvolve.

```sh
cd board && cargo run --release                  # compila e grava o firmware (placa em modo BOOTSEL)
```

Esse comando usa o `picotool`. Sem ele, dá para gravar arrastando um arquivo: com a placa em modo BOOTSEL ela
aparece no computador como uma unidade chamada `RP2350`.

```sh
cd board && cargo build --release
cd .. && cargo xtask uf2 board/target/thumbv8m.main-none-eabihf/release/pocketmister-board firmware.uf2
```

Copie o `firmware.uf2` para essa unidade. A placa reinicia sozinha quando a cópia termina.

Os jogos vão num cartão micro SD em FAT32: os de NES na pasta `nes/`, os de Super Nintendo na pasta `snes/`. Para usar
sem cartão, os de NES podem ir num pacote gravado na flash:

```sh
cargo xtask pack pacote.bin roms/*.nes           # junta os jogos num pacote
picotool load -v pacote.bin -t bin -o 0x10800000 # grava o pacote na flash (placa em modo BOOTSEL)
```

Depois da primeira gravação a placa aparece no computador de duas formas, pela mesma USB: como um disco, que é o
cartão dela, e como porta serial. O log é mostrado desde o começo a cada
vez que a porta é aberta (no Windows, `COM` seguido de um número):

```sh
(stty raw -echo; cat) < /dev/ttyACM0             # mostra o log do firmware
stty -F /dev/ttyACM0 1200                        # reinicia em BOOTSEL, para gravar de novo sem o botão
```

Com a placa ligada e no menu, o computador também pode pedir que ela jogue sozinha os jogos do cartão, para medir o
tempo de cada quadro e conferir a imagem. Os mesmos jogos têm que estar na pasta `roms/`:

```sh
cargo xtask board                        # todos os jogos (cerca de 45 minutos)
cargo xtask board --games 3,17-20        # só alguns, pelo número na lista do cartão
cargo xtask board --minutes 2            # cada jogo por mais 2 minutos, com botões sorteados
cargo xtask board --clock 1              # no overclock
cargo xtask board --roms pasta           # procura os jogos também nessa pasta (os de Super Nintendo, por exemplo)
cargo xtask signal sinal.png             # uma foto da tela que sai nos pinos do HDMI, no menu ou num jogo
```

Nenhum jogo vem junto com o projeto. Use só os que você tem direito de usar.

## Documentação

| Documento | Assunto |
|---|---|
| [`docs/build-guide.md`](docs/build-guide.md) | Montagem passo a passo e solução de problemas |
| [`docs/user-guide.md`](docs/user-guide.md) | Menus, botões, ajustes, cartão e saves |
| [`hardware/README.md`](hardware/README.md) | Esquema elétrico dos controles e todas as pinagens |
| [`docs/frontend-and-sd.md`](docs/frontend-and-sd.md) | Projeto do menu, do cartão SD e do firmware por baixo |
| [`docs/optimization-plan.md`](docs/optimization-plan.md) | Medidas de desempenho na placa e o que foi otimizado |
| [`docs/performance-and-snes.md`](docs/performance-and-snes.md) | Medidas do NES e do Super Nintendo na placa, e o que cabe além deles |
| [`docs/consoles-roadmap.md`](docs/consoles-roadmap.md) | O Super Nintendo, parte por parte, e os próximos consoles |
| [`rust/MAP.md`](rust/MAP.md) | O que já foi feito e o que falta |
| [`rust/DECISIONS.md`](rust/DECISIONS.md) | As decisões de projeto, com o motivo de cada uma |
| [`rust/GLOSSARY.md`](rust/GLOSSARY.md) | Os termos usados no código e nos textos |

## Por que um emulador próprio

Os emuladores que já rodam nesse tipo de placa abrem mão de precisão para ganhar velocidade.

Aqui a gente quis o contrário: começar exato e só depois ficar rápido, provando a cada passo que nada mudou. O
mesmo código roda no computador, onde é testado contra referências, e na placa, sem depender de nenhuma
biblioteca. As referências de comportamento são a NESdev Wiki e o Mesen, que tem a mesma licença.

## Quer ajudar?

Não precisa saber programar. Se você tentou montar e travou em algum passo, conte onde foi: a explicação é que tem
que melhorar. Também ajuda testar em outra placa, anotar quanto pagou nas peças, desenhar uma caixa, ou ensinar alguém
a montar e contar como foi.

Para quem vai mexer no emulador, a regra é uma só: comportamento novo chega junto com um teste que compare com uma referência.

## Licença

O código é GPL-3.0-or-later, e a documentação e os esquemas são CC BY-SA 4.0. Os detalhes estão em
[`LICENSE.md`](LICENSE.md).
