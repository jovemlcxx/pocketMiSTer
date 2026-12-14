# pocketMiSTer

Um videogame pequeno, barato e aberto, que cabe numa caixinha de fita cassete.

Por dentro tem uma placa com o microcontrolador RP2350, um cartão micro SD com os jogos e duas entradas para
controle de Super Nintendo. O emulador foi escrito do zero, em Rust, pensado para essa placa.

A ideia é que qualquer pessoa consiga montar o seu, em casa, na escola ou num projeto do bairro. E que, montando,
pegue noções de eletrônica e de informática, entendendo como um computador funciona por dentro, do processador até
a imagem na tela.

Toda a documentação é em português e vai passo a passo.

> O projeto está em alfa. O emulador de NES já está completo e testado no computador. O firmware já roda na placa,
> com imagem, o menu no estilo do MiSTer, jogos do cartão SD e um controle USB. Os 215 jogos da nossa coleção de
> teste rodam nela a 60 quadros por segundo. Ainda falta o som.

## Do que você precisa

Uma Waveshare RP2350-PiZero, que já vem com 16 MB de flash, entrada de micro SD e saída mini HDMI.

Um chip de memória PSRAM APS6404L-3SQR-SN, de 8 MB, soldado no espaço que a placa deixa reservado para ele.

Dois conectores de controle de Super Nintendo e um adaptador de mini HDMI para HDMI. A imagem sai em 4:3,
centralizada. Se o monitor esticar a imagem para a tela toda, como muitos 16:9 e ultrawide fazem, escolha o formato
dele no menu, em Ajustes > Monitor: a imagem volta a 4:3, com faixas pretas dos lados.

Em Ajustes dá para ligar também o pixel perfeito, em que cada ponto do jogo vira um bloco de largura inteira (a imagem fica um
pouco fora de 4:3; num monitor 21:9 pede o overclock, que manda uma linha mais larga), e as scanlines, as linhas escuras da TV de tubo.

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
| `xtask/` | Os comandos de apoio: testes, medição na placa, simulação das telas, esquemas e o pacote de jogos |
| `m33-bench/` e `bench-m33-fw/` | A bancada que mede quanto o emulador custa no processador da placa |

O que já foi feito e o que falta está em `rust/MAP.md`. As decisões de projeto, com o motivo de cada uma, estão em
`rust/DECISIONS.md`.

## Onde estamos

O processador do NES bate instrução por instrução com o `nestest`, o teste de referência mais usado. Das ROMs de teste
da comunidade que dizem sozinhas se passaram, o emulador passa nas 130.

O vídeo tem duas versões, uma exata e outra rápida para a placa. As duas geram a mesma imagem, pixel por pixel, e o
mesmo som.

A imagem de cada jogo também é comparada com a do Mesen, por 90 segundos de jogo. Dos 215 jogos, 130 saem iguais em
todos os quadros e 77 têm diferenças mínimas. Os 8 que sobram, e o motivo de cada diferença, estão na ADR-018 de
`rust/DECISIONS.md`.

Os cartuchos suportados são NROM, MMC1 a MMC5, UxROM, CNROM, AxROM, VRC2, VRC4, VRC6, Namco 163, FME-7 e mais alguns
menos comuns: os 215 jogos da coleção abrem. O som tem todos os canais do NES e mais os chips extras do Castlevania III
japonês e do Gimmick. O save dos jogos que têm bateria funciona no computador, e na placa ainda não é gravado no cartão.

Na placa, os 215 jogos da coleção de teste rodam com todo quadro dentro do prazo, sem overclock. O quadro tem 16,7 ms,
e o jogo mediano gasta 5,81 ms. As medidas, e o que ainda falta polir, estão em
[`docs/optimization-plan.md`](docs/optimization-plan.md). O que cabe nesta placa além do NES está em
[`docs/performance-and-snes.md`](docs/performance-and-snes.md).

O menu roda na placa: a lista de sistemas, os jogos do cartão em ordem alfabética, favoritos, recentes e os ajustes
(cores, fundo, idioma, monitor, pixel perfeito, shader, intensidade e overclock). Dentro do jogo, Select+Start
abre o menu do jogo, com continuar, reset, shader e voltar ao menu (o A em shader abre a prévia sobre o jogo, onde se troca também a intensidade). Ajustes, favoritos, recentes e os saves
dos jogos com bateria ficam na pasta `PMISTER` do cartão. Os shaders são as scanlines ou uma das máscaras do
OSSC, sem as linhas pretas; a intensidade é a transparência da máscara sobre o jogo. A placa não tem relógio com bateria, então não guarda data nem hora.

A placa liga a 252 MHz, e isso basta para os 215 jogos. Quem quiser mais folga liga o overclock de 336 MHz em Ajustes.
Ele passa bastante do que o fabricante do chip garante (150 MHz), e a sua placa pode aguentar menos que a nossa. Se a
imagem sumir ou a placa travar, é só desligar e ligar: ela sempre volta em 252 MHz.

Depois do NES vêm outros consoles, começando pelo Super Nintendo, sempre usando o Mesen2 como referência. O plano
está em [`docs/consoles-roadmap.md`](docs/consoles-roadmap.md).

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

Com a placa ligada e no menu, o computador também pode pedir que ela jogue sozinha os jogos do cartão, para medir o
tempo de cada quadro e conferir a imagem. Os mesmos jogos têm que estar na pasta `roms/`:

```sh
cargo xtask board                        # todos os jogos (cerca de 45 minutos)
cargo xtask board --games 3,17-20        # só alguns, pelo número na lista do cartão
cargo xtask board --minutes 2            # cada jogo por mais 2 minutos, com botões sorteados
cargo xtask board --clock 1              # no overclock
cargo xtask signal sinal.png             # uma foto da tela que sai nos pinos do HDMI, no menu ou num jogo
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
