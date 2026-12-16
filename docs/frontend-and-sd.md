# Cartão SD, backend e frontend

Escopo traçado em 22/11/2026. Onde há uma decisão, ela vem com o porquê. O que ainda é plano está marcado como plano.

O que já está na placa em 16/12/2026:

- o cartão: os jogos das pastas `nes/` e `snes/` e da raiz (ADR-012), abertos na PSRAM (ADR-014). Sem cartão, vale o pacote
  de jogos de NES gravado na flash (ADR-009);
- o frontend: sistemas, lista em ordem alfabética, favoritos, recentes, ajustes e o menu dentro do jogo (ADR-016);
- os ajustes de cores, fundo, idioma, monitor, pixel perfeito, scanlines e overclock (ADR-022);
- o cartão como disco no computador, pela USB (ADR-026);
- o som pelo HDMI e os dois conectores de controle de Super Nintendo.

Para usar e montar, veja o [guia de uso](user-guide.md) e o [guia de montagem](build-guide.md). Este texto é o
projeto: a árvore do cartão da seção 1 é o plano completo, e a placa hoje usa só `nes/`, `snes/` e `PMISTER/`.

Na pasta `PMISTER` do cartão fica o `CONFIG.INI` (ajustes, favoritos e recentes, um por linha, `chave = valor`). O save de
um jogo com bateria fica ao lado da ROM, com o nome dela (ADR-027). Ele é gravado ao abrir o menu do jogo e, enquanto se
joga, quando a RAM do cartucho muda e fica um segundo parada. O overclock também é gravado: a placa liga em 252 MHz, lê o
arquivo e, se ele pedir, reinicia sozinha em 336 MHz (Select apertado ao ligar pula isso). Faltam os saves por EEPROM
(Bandai), os estados, as subpastas, o índice em cache e os fundos lidos do cartão.

## 1. Árvore do cartão SD (plano)

O cartão é formatado em **FAT32** (a biblioteca `embedded-sdmmc` não lê exFAT; cartões acima de 32 GB vêm em exFAT
de fábrica e precisam ser formatados).

```
/
├── nes/
│   ├── bios/            disksys.rom (só para jogos .fds)
│   ├── states/         <jogo>.e1 ... <jogo>.e4  (save states)
│   ├── Plataforma/      subpastas livres, do jeito que a pessoa quiser organizar
│   │   └── jogo.nes
│   ├── jogo.nes
│   └── jogo.sav         RAM com bateria, ao lado da ROM
├── snes/
│   ├── bios/            dsp1.rom, dsp2.rom, dsp3.rom, dsp4.rom, st010.rom, st011.rom
│   ├── states/
│   └── jogo.sfc
├── pico8/
│   ├── bios/            (vazia por enquanto; reservada)
│   ├── saves/           dados persistentes dos cartuchos (cartdata)
│   └── jogo.p8.png
└── PMISTER/
    ├── CONFIG.INI       ajustes, favoritos e os 10 últimos jogos abertos (já existe)
    ├── backgrounds/     fundos do menu (.fnd): os gerados (cargo xtask backgrounds) e os seus
    │                    (cargo xtask background imagem.png nome.fnd); o firmware já traz 6, gerados por ele
    └── cache/           índice de cada pasta de jogos (ver 2.3); pode ser apagado à vontade
```

Regras:

- **Uma pasta por sistema na raiz**, com nome em minúsculas: `nes`, `snes`, `pico8`. Sistemas novos (Game Boy
  Color, por exemplo) ganham a pasta deles quando o núcleo existir.
- **Cada sistema tem `bios/` e `states/`.** Essas duas pastas são do firmware e não aparecem na lista
  de jogos; qualquer outra subpasta é da pessoa e aparece como pasta navegável.
- **O save fica ao lado da ROM, com o nome dela**: `Kirby's Adventure (USA).nes` salva em `Kirby's Adventure (USA).sav`, na
  mesma pasta, como nos outros emuladores. Quem muda a ROM de pasta leva o save junto (ADR-027).
- **`PMISTER/` guarda o que é do console**, não de um sistema.
- **O firmware cria o que faltar** (hoje só a pasta `PMISTER`; no plano, também as outras e um `LEIA-ME.txt` em cada `bios/`
  dizendo quais arquivos entram ali). Nunca apaga nada da pessoa, e só move o save de uma versão antiga para o lado da ROM.

Extensões por sistema. Hoje abrem `.nes`, `.sfc` e `.smc`; o resto é plano:

| Sistema | Jogos | BIOS opcional |
|---|---|---|
| NES | `.nes` (iNES e NES 2.0), `.fds` | `disksys.rom` para `.fds` |
| SNES | `.sfc`, `.smc` (com ou sem o cabeçalho de 512 bytes) | firmware dos chips DSP/ST para os jogos que usam |
| PICO-8 | `.p8.png`, `.p8` | nenhuma |

## 2. Backend (firmware)

O que o firmware faz por baixo do frontend. Cada parte é um módulo com uma responsabilidade.

### 2.1 Armazenamento

- **Cartão SD** por SPI1 (SCK 30, MOSI 31, MISO 40, CS 43), começando a 400 kHz e subindo para 24 MHz depois de
  iniciar. O SPI vem do PLL da USB (48 MHz), então não muda quando o relógio do sistema muda. Nomes longos lidos pela
  tabela de LFN (`iterate_dir_lfn`).
- **PSRAM de 8 MB** (CS no GPIO 47) é onde a ROM aberta mora (feito em 30/11/2026, ADR-014). Sem PSRAM, só abrem
  os jogos do pacote gravado na flash.
- **Escrita no cartão só fora do quadro de emulação** (no menu, ao sair do jogo, ou num intervalo programado), para
  não atrasar um quadro.

### 2.2 Sistemas (núcleos)

Os dois núcleos seguem a mesma interface, o trait `Console` de `board/src/console.rs`, para o laço do jogo não precisar
saber qual é qual. Ela cobre os controles, o quadro, o reset, a RAM com bateria e o que aparece atrás do menu do jogo. Só um
console fica na memória de cada vez (ADR-025).

Quando um jogo não abre, o menu diz o motivo, como o mapper ou o chip que falta.

### 2.3 Catálogo

Subpastas e índice em cache são plano. Hoje a placa lê a pasta do sistema e a raiz, até 256 jogos de cada console.

- **Varre a pasta do sistema** (recursivo nas subpastas da pessoa, ignorando `bios/`, `saves/` e `states/`),
  filtrando pelas extensões aceitas.
- **Índice em cache** (`PMISTER/cache/<sistema>.idx`): nome, caminho curto 8.3, tamanho e um pequeno resumo por
  jogo (mapper, se é suportado). Pastas com centenas de jogos abrem na hora; o índice é refeito quando a
  quantidade de arquivos ou o tamanho da pasta mudam, ou pelo menu de ajustes.
- **Ordem**: pastas primeiro, depois jogos, os dois em ordem alfabética ignorando maiúsculas, acentos e artigos
  ("The Legend of Zelda" fica em L).
- **Nome exibido** = nome do arquivo sem a extensão. As etiquetas entre parênteses do padrão No-Intro (`(USA)`,
  `(Europe)`) aparecem menores ou somem, conforme o ajuste.
- **Favoritos e recentes** saem do `CONFIG.INI`.

### 2.4 Saves e estados

- **Bateria**: carregada ao abrir o jogo, gravada ao abrir o menu do jogo e quando a RAM muda e fica alguns segundos parada.
- **Estados** (plano, 4 por jogo): salvar e carregar pelo menu do jogo. Exige que o núcleo guarde o próprio estado, o que
  nenhum dos dois faz ainda.

### 2.5 Ajustes

Os ajustes são gravados em `PMISTER/CONFIG.INI` a cada mudança, junto com os favoritos e os recentes. Dá para editar no
PC; o que o firmware não entende ele ignora.

```ini
language = pt-br        ; pt-br ou en
colors = MiSTer         ; o nome em inglês do esquema, como aparece no menu
background = Landscape
monitor = 21:9          ; 4:3, 16:9 ou 21:9
pixel_perfect = no
scanlines = 50%         ; 0% a 100%, de 1 em 1
overclock = no          ; yes: a placa reinicia em 336 MHz depois de ler o arquivo
favorite = nes/Kirby's Adventure (USA).nes
recent = nes/Kirby's Adventure (USA).nes
```

Não escreva comentários nas linhas do arquivo de verdade: o valor vai até o fim da linha. Em `favorite` e
`recent` vai a pasta do console e o nome do arquivo.

A placa sempre liga em 252 MHz e só depois lê o overclock do arquivo. Assim, se ela não aguentar os 336 MHz, ligar com o
Select apertado, ou sem o cartão, a traz de volta.

## 3. Frontend

Visual: o "MiSTer Menu" do ES-DE (anthonycaccese/mister-menu-es-de), nas medidas da versão 640x480 do
jovemlcxx/es-theme-misterfpga-fcamod: cabeçalho rosa `FFDFDF` com o título em vinho `1E0000`, coluna lateral rosa
com o nome da tela na vertical, painel vinho com a lista (seleção em barra rosa, centrada na 6ª de 11 linhas),
legenda com os botões do controle desenhados, tudo sobre um papel de parede escurecido a 60%. Só o layout e as
cores seguem os temas (que são CC BY-NC-SA); as imagens são do projeto, e as letras vêm da `font8x8` (MIT). O aplicativo é 4:3 (320x240, 2x) e
nunca estica: em qualquer modo de vídeo fica no centro, com o resto preto (`interface::video`). O jogo enche esse 4:3;
com pixel perfeito, toda coluna sai com a mesma largura: 512x480 no relógio normal (ADR-024). Enquanto o jogo esconde a
coluna da esquerda, 8 pontos de cada lado saem pretos, como o overscan da TV de tubo escondia.
Simulação de todas as telas, nos dois idiomas e em cada modo: `cargo xtask simulate` (PNGs em `demo/simulation/`).

A direção é a já combinada (`rust/MAP.md`, itens 12 a 14): telas no estilo do menu do MiSTer FPGA, com visual
próprio, menu dentro do jogo e scanlines reguláveis. Aqui fica só o caminho que a lista de
jogos faz até a tela.

### 3.1 Fluxo

As pastas e os estados do desenho ainda são plano.

```
liga ─► abertura (logo, versão, cartão encontrado ou não)
          │
          ▼
     sistemas ─► lista do sistema ─► (pasta) ─► lista da pasta
          │            │
          │            └─ A abre o jogo ─► jogo ─► menu do jogo (combinação) ─► volta / reset / estados / ajustes / sair
          │
          ├─ Favoritos
          └─ Recentes

     Select ─► Ajustes (de qualquer tela do menu; o B volta)
```

- **Sistemas**: só aparecem os que já têm núcleo, com a quantidade de jogos.
- **Lista**: o que o catálogo entrega, com uma linha de informação embaixo do item marcado (tamanho e se é
  suportado). Jogo não suportado aparece, marcado, e explica o motivo ao tentar abrir.
- **Sem cartão**: a lista vem do pacote da flash, como hoje.

### 3.2 Controles no menu

| Botão | Ação |
|---|---|
| Cima/baixo | anda um item (segurar repete) |
| L/R | pula para a letra anterior/seguinte |
| A | entra no sistema ou abre o jogo |
| B | volta uma tela |
| Y | marca ou desmarca favorito |
| Esquerda/direita | volta ou avança uma página; em Ajustes, troca o valor |
| Select | abre Ajustes |
| Start | o mesmo que A |

## 4. Código

O que é lógica pura (catálogo, ordenação, ajustes, telas) fica num crate sem hardware, testável no PC e com um
simulador que desenha as telas em PNG; a placa só liga isso ao cartão, ao vídeo e aos controles.

```
rust/
├── interface/            no_std, sem hardware
│   ├── catalog.rs        nomes, extensões e ordem dos jogos
│   ├── menu.rs           navegação, ajustes, favoritos, recentes e menu do jogo
│   ├── screens.rs        as telas
│   ├── theme.rs          esquemas de cores
│   └── video.rs          largura da imagem e scanlines
├── nes-core/, snes-core/ os emuladores
├── usb-core/             controles USB e o disco, sem hardware
├── board/src/
│   ├── main.rs           liga tudo e roda o laço principal
│   ├── console.rs        o console que está na memória
│   ├── sd.rs, psram.rs   cartão e memória dos jogos
│   └── video.rs          HDMI, com imagem e som
└── xtask/                `cargo xtask simulate`: telas do frontend em PNG, a partir de um SD de exemplo
```

## 5. Ordem de trabalho

1. Primeiro teste do firmware atual na placa (vídeo, controles, pacote). Feito em 30/11/2026, com um controle USB;
   os conectores de SNES entraram em 14/12/2026 (pinos em `hardware/README.md`).
2. Cartão SD: leitura, árvore criada no boot, catálogo, lista na tela no lugar do pacote. Feito: leitura e lista em
   ordem; faltam a árvore e o índice.
3. PSRAM: abrir jogos grandes do cartão. Feito em 30/11/2026.
4. Ajustes, favoritos, recentes e saves de bateria gravados no cartão. Feito (pasta `PMISTER`).
5. Crate `interface` e simulador; telas no estilo MiSTer (item 12) e menu do jogo (item 13). Feito em 03/12/2026.
6. Som na placa. Feito em 14/12/2026, pelo HDMI.
7. Scanlines de 0% a 100% (item 14). Feito em 14/12/2026; as máscaras OSSC e PVM saíram.
8. Estados (save states).
9. Núcleo de SNES. Feito em 16/12/2026, e dos chips extras só o SA-1. O de PICO-8 é plano.
