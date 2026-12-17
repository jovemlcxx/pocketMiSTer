# pocketMiSTer

Console de baixo custo e código aberto que roda jogos de NES e de Super Nintendo, inclusive os de chip SA-1, feito com uma placa RP2350, cartão micro SD e controles de Super Nintendo.

O pocketMiSTer usa poucas peças, liga em TV ou monitor com HDMI e tem o código, os esquemas e a documentação abertos,
em português. A ideia é que mais gente possa ter um videogame e, se quiser, aprender como ele funciona.

Os dois emuladores, de NES e de Super Nintendo, foram escritos em Rust para este projeto.

> **Trabalho em andamento (WIP).** O projeto está em alfa e muda com frequência. O suporte a mais chips de cartucho vai
> sendo acrescentado com o tempo.
>
> Na placa já funcionam a imagem e o som pelo HDMI, o menu no estilo do MiSTer, os jogos
> do cartão SD, os saves, os controles de Super Nintendo e um controle USB. Os 215 jogos de NES da coleção de teste
> rodam a 60 quadros por segundo. No Super Nintendo, adicionado recentemente, 32 dos 37 jogos testados abrem; os outros 5
> usam um chip extra no cartucho que ainda não é emulado. Todo jogo de Super Nintendo exige o overclock.

| Montado, com um controle sem fio | O menu na tela |
|:---:|:---:|
| <img src="docs/images/console.jpg" width="380" alt="A placa numa caixinha transparente, ligada por cinco fios coloridos a um conector de controle de Super Nintendo, com um receptor sem fio encaixado e um controle verde na frente"> | <img src="docs/images/menu-games.png" width="440" alt="Lista de jogos recentes no menu do pocketMiSTer, com os favoritos marcados"> |

## Super Nintendo e SA-1

O pocketMiSTer roda jogos de Super Nintendo na própria placa, com imagem e som pelo HDMI.

O chip SA-1 também já funciona. Ele é um segundo processador que vem dentro do cartucho de alguns jogos, três vezes mais
rápido que o do console, e é emulado junto com o resto.

| Jogos | Estado | Exemplos |
|---|---|---|
| Sem chip extra | Rodam | Super Mario World, A Link to the Past, Chrono Trigger, Super Castlevania IV |
| Com SA-1 | Rodam | Super Mario RPG, Kirby Super Star |
| Convertidos por fãs para SA-1 | Rodam os testados | Super Mario World, Mega Man X, Super Mario Kart |
| SuperFX, DSP, Cx4, S-DD1 e outros chips | Ainda não abrem | Yoshi's Island, Super Mario Kart original |

O suporte ao Super Nintendo é um trabalho em andamento (WIP). A intenção é acrescentar os chips que faltam com o tempo,
sem data prometida.

O que saber antes:

- Todo jogo de Super Nintendo exige o overclock. A placa oferece ligar ao abrir o primeiro.
- Nem todo jogo mantém os 60 quadros o tempo todo. Os de SA-1 são os que mais podem atrasar quadros ou mostrar alguma
  falha de imagem.
- O som sai em mono. O do console original é estéreo.

As medidas jogo a jogo estão em [desempenho](docs/performance-and-snes.md).

## Estado do projeto

O projeto ainda está em desenvolvimento. Antes de comprar as peças:

- Ele foi testado em uma placa só.
- A montagem pede solda, inclusive de um chip pequeno.
- Para gravar o programa na placa é preciso um computador. Depois disso ela funciona sozinha.
- Ainda não há estimativa de preço. A placa e o chip costumam ser importados, então considere frete e imposto.
- Ainda não há uma caixa própria. A da foto é uma caixinha de fita cassete adaptada.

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
| Super Nintendo | [Jogos sem chip extra e jogos com SA-1](#super-nintendo-e-sa-1), com o overclock ligado |
| Imagem | HDMI, 640x480 a 60 Hz (960x480 no overclock), jogo em 4:3, com pixel perfeito e scanlines reguláveis |
| Som | Pelo HDMI, com todos os canais dos dois consoles e os chips de som extras de alguns cartuchos de NES |
| Jogos | No cartão micro SD (FAT32), até 256 de cada console |
| Cartão no computador | Com a placa ligada na USB, o cartão aparece como um pendrive |
| Controles | Dois de Super Nintendo pelos pinos da placa, ou um USB |
| Menu | Lista de jogos, favoritos, recentes, 9 esquemas de cores, português e inglês |
| Saves | Jogos com bateria gravam no cartão, ao lado da ROM e com o nome dela |
| Ainda falta | Salvar estado, subpastas no cartão, outros chips extras do Super Nintendo, outros consoles |

### Os menus

| Tela inicial | Ajustes |
|:---:|:---:|
| <img src="docs/images/menu-home.png" width="410" alt="Tela inicial com NES, Super Nintendo, Favoritos e Recentes"> | <img src="docs/images/menu-settings.png" width="410" alt="Tela de ajustes: cores, fundo, idioma, monitor, pixel perfeito, scanlines e overclock"> |

São 9 esquemas de cores, trocados na hora pelo controle:

<img src="docs/images/menu-colors.png" width="760" alt="A mesma lista de jogos nos nove esquemas de cores">

## Caixa e capas

A caixa ainda está no desenho. É um estudo em 3D feito no SolidCraft, com a placa e os dois conectores de controle do
Super Nintendo.

<img src="docs/images/case-retro.jpg" width="760" alt="Desenho 3D da caixa transparente, com a placa e dois conectores de controle de Super Nintendo">

A placa no mesmo desenho, vista de cima:

<img src="docs/images/case-board.jpg" width="760" alt="Modelo 3D da placa visto de cima, com o header colorido por função, o RP2350, o leitor de cartão, o mini HDMI, as duas portas USB e o header de 40 pinos">

Também há capas para as caixas dos jogos, com frente, lombada e aba. São um trabalho de fã: os jogos, as marcas e as
ilustrações pertencem aos seus donos, e não fazem parte da licença do projeto.

<img src="docs/images/covers.jpg" width="760" alt="Quatro capas, de Metroid, Kirby's Adventure, Probotector e Castlevania, cada uma com a descrição do jogo na aba">

Para fazer as suas, há um [modelo em PSD](docs/modelo-de-capas.psd) com quatro capas por folha A4 a 300 dpi. Ele traz o layout
e os textos em camadas, com espaços em branco no lugar das artes e marcas. A fonte usada é a Noto Sans CJK.

## Requisitos

- Uma Waveshare RP2350-PiZero, que já vem com 16 MB de flash, entrada de micro SD e saída mini HDMI.
- Um chip de memória PSRAM APS6404L-3SQR-SN, de 8 MB, soldado no espaço que a placa reserva para ele.
- Um cartão micro SD e um cabo ou adaptador de mini HDMI para HDMI.
- Um ou dois conectores de controle de Super Nintendo, com 5 fios cada.

A lista completa, com ferramentas e o passo a passo, está no [guia de montagem](docs/build-guide.md).

### Ligação dos controles

| Sinal | Pino do conector SNES | Controle 1 (pino do header) | Controle 2 (pino do header) |
|---|---|---|---|
| 5V | 1 | 2 | 4 |
| clock | 2 | 19 | 29 |
| latch | 3 | 23 | 21 |
| data | 4 | 32 | 31 |
| GND | 7 | 6 | 34 |

![Esquema: os dois conectores de controle e os 40 pinos da placa](hardware/pocketmister-wiring.png)

O header desta placa **não** segue a numeração de GPIO do Raspberry Pi em todos os pinos. A pinagem dos 40 pinos e
dos pinos internos (HDMI, cartão, PSRAM, USB) está em [`hardware/README.md`](hardware/README.md).

## Arquitetura

```mermaid
flowchart LR
    SD["Cartão micro SD<br>jogos, saves e ajustes"]
    PS["PSRAM de 8 MB<br>o jogo aberto"]
    CT["Controles<br>Super Nintendo ou USB"]
    PC["Computador<br>pela porta USB"]
    subgraph RP["Placa RP2350"]
        N0["Núcleo 0<br>menu, emulador e som"]
        N1["Núcleo 1<br>desenho das linhas e vídeo"]
    end
    TV["TV ou monitor<br>imagem e som"]
    SD --> N0
    N0 <--> PS
    CT --> N0
    PC <-->|"cartão como disco, log"| N0
    N0 --> N1
    N1 -->|HDMI| TV
```

Ao abrir um jogo, a placa copia a ROM do cartão para a PSRAM. O chip tem dois processadores: um roda o emulador, e o outro
ajuda a desenhar a imagem e a manda para o HDMI, 60 vezes por segundo.

## Organização do código

Todo o código fica em [`rust/`](rust/), a parte elétrica em [`hardware/`](hardware/) e os textos sobre desempenho,
frontend e próximos consoles em [`docs/`](docs/).

Dentro de `rust/`, cada pasta cuida de uma coisa:

| Pasta | O que tem |
|---|---|
| `nes-core/` | O emulador de NES. O mesmo código roda no computador e na placa |
| `snes-core/` | O emulador de Super Nintendo, do mesmo jeito |
| `interface/` | O menu de jogos, no estilo do menu do MiSTer, com temas e fundos |
| `usb-core/` | A parte do USB que não depende da placa: controles e o cartão como disco |
| `board/` | O firmware da placa, com vídeo, som, menu, cartão e controles |
| `app/` | O `nes_run`, que roda um jogo de NES no computador e salva imagem e som |
| `xtask/` | Os comandos de apoio: testes, medição na placa, simulação das telas, esquemas e o pacote de jogos |
| `m33-bench/` e `bench-m33-fw/` | A bancada que mede quanto os emuladores custam no processador da placa |

O que já foi feito e o que falta está em `rust/MAP.md`. As decisões de projeto, com o motivo de cada uma, estão em
`rust/DECISIONS.md`.

## Como o emulador é testado

O processador do NES bate instrução por instrução com o `nestest`, o teste de referência mais usado. Das ROMs de teste
da comunidade que dizem sozinhas se passaram, o emulador passa nas 130.

O vídeo do NES tem duas versões, uma exata e outra rápida para a placa. As duas geram a mesma imagem, pixel por pixel, e o
mesmo som.

A imagem de cada jogo de NES também é comparada com a do Mesen, por 90 segundos de jogo. Dos 215 jogos, 130 saem iguais em
todos os quadros e 77 têm diferenças mínimas. Os 8 que sobram, e o motivo de cada diferença, estão na ADR-018 de
`rust/DECISIONS.md`.

O emulador de Super Nintendo desenha linha por linha, e a imagem dele também é comparada com a do Mesen.

Na placa, os 215 jogos de NES rodam com todo quadro dentro do prazo, sem overclock. O quadro tem 16,7 ms, e o jogo mediano
gasta 5,81 ms. As medidas estão em [`docs/optimization-plan.md`](docs/optimization-plan.md).

## Execução no computador

Você precisa do Rust instalado (pelo `rustup`). Os comandos rodam de dentro da pasta `rust/`:

```sh
cargo xtask nestest                      # processador contra o teste de referência
cargo xtask identity                     # versão rápida contra a exata, quadro a quadro
cargo xtask blargg                       # ROMs de teste da comunidade (em referencias/nes-test-roms)
cargo xtask mesen Mesen.exe              # os jogos de NES contra o Mesen, linha a linha da imagem
cargo xtask snes --frames 1200 jogo.sfc  # o mesmo para o Super Nintendo
cargo test --workspace --release         # todos os testes
cargo run --release -p nes_run -- jogo.nes 600 tela.ppm --wav som.wav
cargo xtask simulate                     # telas do menu em PNG
```

## Gravação na placa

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
cartão dela, e como porta serial. O log é mostrado desde o começo a cada vez que a porta é aberta (no Windows, `COM`
seguido de um número):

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

Os emuladores existentes para esse tipo de placa costumam trocar precisão por velocidade.

O núcleo de NES começou exato e foi otimizado depois, com testes que comparam cada etapa com a versão de referência. O
de Super Nintendo, mais pesado, desenha linha por linha desde o início, com a imagem conferida contra uma referência.

Os dois núcleos são escritos em Rust para este projeto e não usam nenhuma biblioteca. O mesmo código roda no computador,
onde é testado, e na placa. As referências de comportamento são a NESdev Wiki e o Mesen.

## Contribuições

São úteis relatos de montagem, testes em outras placas, preços de peças e projetos de caixa.

Mudanças de comportamento no emulador precisam vir com um teste que compare o resultado com uma referência.

## Licença

O código é GPL-3.0-or-later, e a documentação e os esquemas são CC BY-SA 4.0. Os detalhes estão em
[`LICENSE.md`](LICENSE.md).
