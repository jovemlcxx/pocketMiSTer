# pocketMiSTer

Um videogame pequeno, barato e aberto, que cabe numa caixinha de fita cassete.

Por dentro tem uma placa com o microcontrolador RP2350, um cartão micro SD com os jogos e duas entradas para
controle de Super Nintendo. O emulador foi escrito do zero, em Rust, pensado para essa placa.

A ideia é que qualquer pessoa consiga montar o seu, em casa, na escola ou num projeto do bairro. E que, montando,
pegue noções de eletrônica e de informática, entendendo como um computador funciona por dentro, do processador até
a imagem na tela.

Toda a documentação é em português e vai passo a passo.

> O projeto está em alfa. O emulador de NES já está completo e testado no computador. O firmware já roda na placa,
> com imagem, o menu no estilo do MiSTer, jogos do cartão SD e um controle USB, a 60 quadros por segundo nos jogos
> já medidos, mas ainda sem som.

## Do que você precisa

Uma Waveshare RP2350-PiZero, que já vem com 16 MB de flash, entrada de micro SD e saída mini HDMI.

Um chip de memória PSRAM APS6404L-3SQR-SN, de 8 MB, soldado no espaço que a placa deixa reservado para ele.

Dois conectores de controle de Super Nintendo e um adaptador de mini HDMI para HDMI. A imagem sai em 4:3,
centralizada. Se o monitor esticar a imagem para a tela toda, como muitos 16:9 e ultrawide fazem, escolha o formato
dele no menu, em Ajustes > Monitor: a imagem volta a 4:3, com faixas pretas dos lados.

O esquema de ligação está na pasta [`hardware/`](hardware/).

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
| `xtask/` | Os comandos de apoio: testes, simulação das telas, esquemas e o pacote de jogos |
| `m33-bench/` e `bench-m33-fw/` | A bancada que mede quanto o emulador custa no processador da placa |

O que já foi feito e o que falta está em `rust/MAP.md`. As decisões de projeto, com o motivo de cada uma, estão em
`rust/DECISIONS.md`.

## Onde estamos

O processador do NES bate instrução por instrução com o `nestest`, o teste de referência mais usado.

O vídeo tem duas versões, uma exata e outra rápida para a placa, e as duas geram a mesma imagem, pixel por pixel.

O som tem todos os canais do NES e mais os chips extras do Castlevania III japonês e do Gimmick. Dos testes do
blargg, passa em 51 de 56. Os cinco que faltam só mostram um código na tela, sem um valor certo para comparar.

Os cartuchos suportados cobrem a maior parte da biblioteca do NES (NROM, MMC1, UxROM, CNROM, MMC3, VRC6 e FME-7),
e o save dos jogos que têm bateria funciona.

Na placa, a emulação de um quadro leva de 10 a 14 ms nos jogos medidos em 01/12 e de 7 a 9 ms no 1943 e no 8 Eyes
com o núcleo de 03/12 (o quadro tem 16,7 ms), o que dá 60 quadros por segundo. Os números e as contas estão em [`docs/performance-and-snes.md`](docs/performance-and-snes.md), e o que
ainda falta polir em [`docs/optimization-plan.md`](docs/optimization-plan.md).

O menu roda na placa: a lista de sistemas, os jogos do cartão em ordem alfabética, favoritos, recentes e os ajustes
(cores, fundo, idioma e monitor). Dentro do jogo, Select+Start abre o menu do jogo, com continuar, reset e voltar ao
menu. Os favoritos e os ajustes ainda não ficam gravados no cartão, e por enquanto a placa liga com o monitor em 21:9.
Os jogos do cartão são abertos na PSRAM. Na placa ainda falta o som.

Depois do NES vêm outros consoles, começando pelo Super Nintendo, sempre usando o Mesen2 como referência. O plano
está em [`docs/consoles-roadmap.md`](docs/consoles-roadmap.md).

## Rodando no computador

Você precisa do Rust instalado (pelo `rustup`). Os comandos rodam de dentro da pasta `rust/`:

```sh
cargo xtask nestest                      # processador contra o teste de referência
cargo xtask identity                     # vídeo rápido contra o exato, quadro a quadro
cargo xtask blargg                       # testes do blargg (ROMs de teste em referencias/nes-test-roms)
cargo test --workspace --release         # todos os testes
cargo run --release -p nes_run -- jogo.nes 600 tela.ppm --wav som.wav
cargo xtask simulate                     # telas do menu em PNG
```

## Gravando na placa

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

Os jogos vão num cartão micro SD em FAT32, na pasta `nes/` ou na raiz. Para usar sem cartão, eles podem ir num
pacote gravado na flash:

```sh
cargo xtask pack pacote.bin roms/*.nes           # junta os jogos num pacote
picotool load -v pacote.bin -t bin -o 0x10800000 # grava o pacote na flash (placa em modo BOOTSEL)
```

Depois da primeira gravação a placa aparece no computador como porta serial, pela mesma USB. O log é mostrado
desde o começo a cada vez que a porta é aberta (no Windows, `COM` seguido de um número):

```sh
(stty raw -echo; cat) < /dev/ttyACM0             # mostra o log do firmware
stty -F /dev/ttyACM0 1200                        # reinicia em BOOTSEL, para gravar de novo sem o botão
```

O controle USB vai na outra porta, a "PIO-USB", com um adaptador OTG. Até agora foi testado um só, um 8BitDo SN30
no modo de Xbox 360 (XInput); o código para controles HID comuns existe, mas ainda não viu nenhum. Aparelho de
baixa velocidade não funciona nessa porta (ADR-013).

Nenhum jogo vem junto com o projeto. Use só os que você tem direito de usar.

## Por que um emulador próprio

Os emuladores que já rodam nesse tipo de placa abrem mão de precisão para ganhar velocidade.

Aqui a gente quis o contrário: começar exato e só depois ficar rápido, provando a cada passo que nada mudou. O
mesmo código roda no computador, onde é testado contra referências, e na placa, sem depender de nenhuma
biblioteca. As referências de comportamento são a NESdev Wiki e o Mesen, que tem a mesma licença.

## Quer ajudar?

Testar, montar em outras placas, traduzir a documentação ou usar o projeto numa oficina, tudo ajuda.

No emulador, a regra é uma só: comportamento novo chega junto com um teste que compare com uma referência.

## Licença

O código é GPL-3.0-or-later, e a documentação e os esquemas são CC BY-SA 4.0. Os detalhes estão em
[`LICENSE.md`](LICENSE.md).
