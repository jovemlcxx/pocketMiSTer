# Desempenho na RP2350 e viabilidade por console

## Hoje: a coleção inteira no prazo (14/12/2026)

Os 215 jogos da coleção de teste rodam na placa com todo quadro dentro dos 16,67 ms, a 252 MHz e sem overclock. É
medida, jogo por jogo, com `cargo xtask board`: 1.800 quadros de cada um, com botões apertados, e a imagem conferida com
a do mesmo jogo no computador.

| Tempo do quadro inteiro, em ms | 13/12 | 14/12 |
|---|---|---|
| Jogos com todo quadro no prazo | 158 de 206 | 215 de 215 |
| Média do jogo mediano | 10,35 | 5,81 |
| Média do jogo mais pesado | 23,53 | 9,63 |
| 8 Eyes, média e pior quadro | 10,71 e 15,45 | 4,78 e 8,05 |
| 1943, média e pior quadro | 7,86 e 15,43 | 4,68 e 7,83 |

Os jogos mais pesados, as medidas no overclock de 336 MHz, o que mudou no núcleo e o limite de cada relógio estão em
[`optimization-plan.md`](optimization-plan.md). Dali também sai a relação entre a bancada e a placa: um milhão de
instruções leva de 5,3 a 5,9 ms a 252 MHz, ou seja, de 1,3 a 1,5 ciclo por instrução.

As seções seguintes contam como foi antes. Os números da placa nelas vêm do log, em cenas escolhidas na hora, e não se
comparam um a um com os de cima, que são a média de 30 segundos de cada jogo.

## Super Nintendo na placa (16/12/2026)

Medido em 336 MHz, com 37 jogos. Trinta e dois abrem, cinco deles com o chip SA-1. Os outros cinco usam chips que ainda
não são emulados (SuperFX, S-DD1, DSP e o RP2040 do Xeno Crisis). Nos 32 a imagem da placa é igual à do mesmo núcleo no
computador, em 1.800 quadros com botões apertados. Esta tabela é de alguns dos 27 sem chip extra.

| Jogo | Média (ms) | Pior quadro (ms) | Quadros acima de 16,67 ms |
|---|---|---|---|
| Tetris & Dr. Mario | 14,08 | 37,27 | 206 |
| Super Bomberman 2 | 12,04 | 40,25 | 156 |
| Super Bomberman | 13,17 | 39,60 | 17 |
| Ultimate Mortal Kombat 3 | 11,07 | 21,74 | 14 |
| Chrono Trigger | 11,29 | 34,49 | 2 |
| Super Mario World (sem SA-1) | 10,03 | 14,87 | 0 |
| A Link to the Past | 9,90 | 14,72 | 0 |
| Super Castlevania IV | 8,82 | 13,65 | 0 |

Oito dos 27 passam com todo quadro no prazo, e mais quinze ficam com no máximo cinco acima. Na maioria deles o quadro
demorado é um só, numa troca de tela. Essa medida roda sem esperar a tela.

Em uso normal, com imagem, som e sincronismo de tela, cinco jogos foram medidos em trechos de 5 segundos (Super
Mario World, Super Bomberman 2, Killer Instinct, A Link to the Past e Chrono Trigger): todos ficaram em 59 ou 60 quadros
por segundo, com no máximo um quadro pulado por trecho. O som falha por um instante ao abrir o jogo e, em alguns, numa
troca de tela pesada. O Tetris & Dr. Mario, o mais pesado da tabela, não foi medido assim, mas funcionou bem em uso na
placa. Os quadros acima do prazo da tabela são da medida sem espera e não querem dizer que o jogo trava.

Os cinco com SA-1, com a mesma medida:

| Jogo | Média (ms) | Pior quadro (ms) | Quadros acima de 16,67 ms |
|---|---|---|---|
| Kirby Super Star | 11,37 | 16,51 | 0 |
| Super Mario RPG | 10,39 | 42,35 | 4 |
| Super Mario World (versão SA-1) | 9,46 | 21,42 | 2 |
| Super Mario Kart (versão SA-1) | 9,32 | 26,39 | 2 |
| Mega Man X (versão SA-1) | 8,84 | 25,30 | 3 |

São 30 segundos de cada jogo, desde a abertura. Fases longas e batalhas ainda não foram medidas. Como o chip cabe no quadro
está na ADR-028 de [`rust/DECISIONS.md`](../rust/DECISIONS.md).

## Núcleo em Rust (21/11/2026)

Medido com `rust/m33-bench` (o núcleo compilado de verdade para Cortex-M33 num emulador de CPU ARM que conta cada
instrução; a ROM na janela da PSRAM). A bancada em Rust dá os mesmos números do script antigo no ELF do C.

| Jogo (quadros medidos) | C, sem som | Rust, sem som | Rust, com APU e som |
|---|---|---|---|
| Probotector II (860-862, jogando) | 3,98 M | **3,95 M** | 4,51 M |
| Castlevania III / Akumajou Densetsu (1230-1232) | 4,74 M | **4,41 M** | 4,23 M (IRQ do VRC6 prevista) |

Instruções por quadro. O Rust ficou abaixo do C (ADR-005). Com a APU, o Castlevania III ficou até mais leve que
antes porque a IRQ do VRC6 passou a ser prevista em vez de contada a cada ciclo.

Na placa: com 1,0 a 1,5 ciclo por instrução, esses números pediam de **270 a 400 MHz** para 60 quadros por
segundo, acima dos 252 MHz do firmware. Em 01/12 o núcleo ficou mais barato e passou a caber (seção seguinte).

## Núcleo mais barato (01/12/2026)

Mesmo comportamento, menos instruções (ADR-015). Bancada, instruções M33 por quadro:

| Jogo (quadros medidos) | 30/11 | 01/12 |
|---|---|---|
| 8 Eyes (2000-2002, tela de espera) | 5,50 M | **2,49 M** |
| Kirby's Adventure (1100-1102) | 4,74 M | **2,25 M** |
| Probotector II (860-862) | 4,52 M | **2,31 M** |
| 1943 (1400-1402) | 4,29 M | **2,08 M** |
| Castlevania III / Akumajou Densetsu (1230-1232) | 4,23 M | **1,93 M** |

Na placa, a 252 MHz, com o jogo lido da PSRAM: de 10 a 14 ms de emulação por quadro e 59-60 quadros por segundo em
8 Eyes, 1943, Akumajou Densetsu, Abadox, DragonStrike, Adventures of Lolo 3, Battle City e Circus Charlie. No 8 Eyes
eram de 23 a 30 ms em 30/11. Com o núcleo de 03/12, a placa mede de 6,7 a 9,1 ms no 1943 e 7,9 ms no 8 Eyes.

Onde as instruções iam, pelo perfil por linha do Probotector II em 30/11 (4,52 M): 1,9 M no fundo (250 por bloco
de 8 pixels), 1,1 M no acesso e nas conferências de cada ciclo do processador (38 instruções por ciclo) e o resto
em sprites, som e previsão de eventos. O que foi feito e o que falta está em [`optimization-plan.md`](optimization-plan.md).

## Medido na placa (30/11/2026)

Primeira medição com o firmware rodando de verdade: Waveshare RP2350-PiZero a 252 MHz, jogo lido do cartão para a
SRAM, vídeo no núcleo 1, APU emulada e as amostras jogadas fora (ainda não há saída de som). O firmware cronometra
só a emulação de cada quadro (`run_frame`), sem a espera pelo vídeo, e põe a média de 300 quadros no log da porta
serial.

| Jogo | Emulação por quadro | Quadros por segundo na tela |
|---|---|---|
| 1943 (jogando) | 36,7 ms | 20 |
| 8 Eyes (abertura e começo do jogo) | 52 a 63 ms | 15 a 13 |

A tela anda em passos de 1/60 s (o quadro pronto espera o próximo apagamento vertical), por isso 36,7 ms dão 20
quadros por segundo, e não 27.

É de 2,2 a 3,8 vezes o tempo de um quadro (16,7 ms), bem pior que os cerca de 40 quadros por segundo estimados
acima. A 252 MHz, 36,7 ms são 9,2 milhões de ciclos. Se o 1943 custar o mesmo que os jogos medidos na bancada (de 4
a 4,7 milhões de instruções por quadro), isso dá cerca de 2 ciclos por instrução, e não 1,0 a 1,5. A conta é
aproximada: nenhum dos dois jogos passou pela bancada. A suspeita principal, ainda não medida, é o código rodando da
flash: o `.text` do firmware tem 266 KB e o cache de XIP do chip tem 16 KB.

### A causa: o código rodando da flash

Medido no mesmo dia, com os contadores de acesso e de acerto do cache de XIP (`XIP_CTRL.CTR_ACC` e `CTR_HIT`) em
volta de cada `run_frame`. O laço do console, com tudo embutido, é uma função de 124 KB, e o cache tem 16 KB.

| 8 Eyes | Emulação por quadro | Faltas de cache por quadro | Quadros por segundo |
|---|---|---|---|
| código na flash, cena leve | 31,8 ms | 21,7 mil | 29 |
| código na flash, cena média | 42,5 ms | 49,3 mil | 21 |
| código na flash, cena pesada | 81,9 ms | 151,2 mil | 11 |
| código na RAM (ADR-014) | 23,2 a 30,3 ms | 14 a 268 | 30 |

Entre as três medições com o código na flash, cada falta a mais custou 0,39 us (cerca de 98 ciclos a 252 MHz), e a
reta leva a 23,4 ms com zero faltas. Foi o que deu com o código na RAM. É o que a bancada previa para um jogo de
4,2 a 4,7 milhões de instruções por quadro a cerca de 1,3 ciclo por instrução (o 8 Eyes não passou pela bancada).

A flash está em leitura de 4 fios (comando `0xEB` com prefixo a cada acesso, relógio dividido por 3, 84 MHz), como
a ROM de boot a deixa. O jogo passou a ser lido da PSRAM pelo mesmo cache: são cerca de 70 mil acessos por quadro e
menos de 300 faltas.

Para 60 quadros por segundo o quadro tem que custar menos de 16,7 ms. Hoje custa de 23 a 30. Os caminhos, do mais
seguro para o mais arriscado: baratear a emulação (a PPU é 55% do tempo, a 40 instruções por pixel, e a CPU 40%, a
60 instruções por ciclo emulado), usar o tempo ocioso do núcleo 1 (pela conta do código o vídeo ocupa cerca de 30%
dele; não foi medido) e subir o relógio com outro modo de vídeo (800x600 pede 400 MHz, 59% a mais).

### PSRAM

APS6404L-3SQR-SN soldada no lugar reservado, CS1 da QMI no GPIO 47. Identificação `0d 5d` (AP Memory, "known good
die"), 8 MB. Relógio de 84 MHz (sistema / 3; o limite do chip a 3,3 V é 109 MHz). Atrasos de amostragem que leem
certo nesta placa: 2 a 6 de 0 a 7; o firmware usa 4. Teste da memória inteira, palavra por palavra, pelas duas
janelas: 0 erros.

| 8 MB em sequência | Escrita | Leitura |
|---|---|---|
| sem cache (cada acesso vai ao chip) | 246 ms | 310 ms |
| pelo cache de XIP | 884 ms | 298 ms |

## Quais consoles cabem nesta placa (22/11/2026)

Esta seção é a estimativa feita antes de o SNES existir. Ele acabou cabendo, com o overclock, os dois núcleos e o desenho por
linha; o que foi medido está no começo do documento. Para os outros consoles a estimativa continua valendo.

### O que foi medido: o custo do núcleo de NES por parte

`m33-bench` com a divisão por função, três jogos, três quadros cada (Kirby's Adventure: 4,74 M instruções por
quadro). A divisão é quase igual nos três:

| Parte | Probotector II | Castlevania III | Kirby | Média | Custo por unidade |
|---|---|---|---|---|---|
| PPU (`Ppu::run`, sprites, A12) | 54,9% | 54,9% | 54,7% | 2,46 M | **40 instruções por pixel visível** (28 por ponto) |
| CPU 6502 com barramento e DMA | 39,1% | 39,5% | 40,9% | 1,79 M | **60 instruções por ciclo de CPU** |
| APU (5 canais) | 4,9% | 5,3% | 3,4% | 0,20 M | 0,2 M por quadro |

Esses números são a régua: um núcleo deste projeto, escrito do mesmo jeito (ciclo a ciclo na CPU, PPU por trechos),
custa isso por pixel e por ciclo no M33. Um núcleo que emula por instrução, e não por ciclo, gasta menos na CPU;
um vídeo com várias camadas e mistura de cores gasta mais por pixel.

**Orçamento** (um núcleo emulando, o outro com o vídeo, 1,0 a 1,5 ciclo por instrução):

| Relógio | Instruções por quadro a 60 qps |
|---|---|
| 252 MHz (o normal) | 2,8-4,2 M |
| 336 MHz (o overclock do menu, a 1,30 V) | 3,7-5,6 M |
| 366 MHz (o máximo que passou na placa medida) | 4,1-6,1 M |

O núcleo de NES fica do lado menor da faixa: de 1,3 a 1,5 ciclo por instrução (medido em 14/12). E desde 13/12 o segundo
núcleo também desenha, o que tira do primeiro mais de um quinto do trabalho no NES. Para os consoles abaixo, isso ainda
não entrou na conta.

### Estimativa por console

Modelo: ciclos de CPU por quadro x custo por ciclo, mais pixels por quadro x custo por pixel (ajustado ao
número de camadas), mais som. A coluna "já existe" é quem roda o console na RP2040/RP2350 hoje, segundo o
README de cada projeto (números deles, não medidos aqui).

| Console | CPU por quadro | Vídeo por quadro | Estimativa (M instr/quadro) | MHz para 60 qps | Já existe | Veredito |
|---|---|---|---|---|---|---|
| Atari 2600 | 6507, 20 mil ciclos | 160x192, por ciclo de cor | 1,5-2 | 90-180 | sem dado | **cabe** |
| Game Boy | LR35902, 17,6 mil ciclos M | 160x144, 1 camada + janela | ~2 | 120-180 | [pico-peanutGB](https://github.com/fhoedemakers/pico-peanutGB) (até na RP2040) | **cabe** |
| Game Boy Color | o dobro na velocidade dupla | 160x144 | ~3 | 180-270 | pico-peanutGB | **cabe** |
| Master System / Game Gear | Z80, 59,7 mil ciclos | 256x192 (GG 160x144) | 2,2-3,3 | 130-300 | [pico-smsplus](https://github.com/fhoedemakers/pico-smsplus) ("melhor na RP2350") | **cabe** |
| WonderSwan / Color | V30MZ, 41 mil ciclos (75 Hz) | 224x144 | 2-3 | 150-270 (a 75 qps) | sem dado | **cabe** |
| PC Engine | HuC6280, 119 mil ciclos | 256x239 (até 512 de largura) | ~5 (até 7) | 300-450 | [pico-pcePlus](https://github.com/PicoPlus-devel/pico-pcePlus) (só RP2350) | **no limite**: overclock ou os dois núcleos |
| Mega Drive | 68000 128 mil + Z80 60 mil ciclos | 320x224, 2 planos + sprites | 9-10 (FM YM2612 sozinho 2-3) | 550-850 | [frank-genesis](https://github.com/rh1tech/frank-genesis), pico-genesisPlus (sem números) | **pesado**: pulo de quadros e FM simplificado |
| SNES | 65816 ~50 mil + SPC700 17 mil ciclos | 256x224, até 4 camadas + mistura | 8-11 | 480-1000 | [pico-snesPlus](https://github.com/fhoedemakers/pico-snesPlus), [frank-snes](https://github.com/rh1tech/frank-snes) (com pulo de quadros) | **feito** em 16/12, com overclock; dos chips extras, só o SA-1 |
| Game Boy Advance | ARM7, 280 mil ciclos | 240x160, 4 camadas + rotação | 6-8+ | 400+ | nenhum encontrado | **não cabe**: memória, ver abaixo |
| PICO-8 | máquina virtual Lua | 128x128, 16 cores | depende do cartucho | não se aplica | nenhum encontrado | **possível para cartuchos leves**, ver abaixo |

Conferência do modelo: o gwenesis (núcleo de Mega Drive do frank-genesis) diz rodar a 60 qps num Cortex-M7 de
280 MHz. O M7 faz cerca de duas instruções por ciclo, o que equivale a uns 560 MHz de M33, dentro da faixa
estimada acima.

**Por que a estimativa do SNES subiu.** A conta antiga (120-230 M instr/s, seção abaixo) supunha ~20-40
instruções por pixel com até 4 camadas. Medido, uma camada só no NES já custa 40 por pixel. Com 2 a 4 camadas e
mistura de cores, 100 a 160 por pixel é mais realista. Os projetos que existem chegam perto de 60 qps porque
pulam quadros (desenhar metade dos quadros corta o vídeo pela metade) e porque a PSRAM, não o relógio, é o
gargalo que eles relatam.

**Game Boy Advance.** Os 520 KB de SRAM da RP2350 teriam que guardar 256 KB de EWRAM, 32 KB de IWRAM, 96 KB de
VRAM, a linha de vídeo do DVI e o próprio emulador. A EWRAM na PSRAM fica lenta demais, porque os jogos a usam o
tempo todo. E muitas ROMs têm 16 ou 32 MB, mais que os 8 MB da PSRAM.

**PICO-8.** Não há hardware para emular: é uma máquina virtual Lua de 128x128. O vídeo é barato (16 mil pixels),
mas o custo é o interpretador Lua, que varia de cartucho para cartucho. A memória Lua (até 2 MB) cabe na PSRAM.
Falta um interpretador Lua no_std em Rust, o que é um trabalho à parte.

### Amostra de jogos de SNES (cabeçalhos lidos das ROMs, que não entram no repositório)

| Jogo | Tamanho | Mapa | Chip extra |
|---|---|---|---|
| Desolate (homebrew, SNESDEV 2025) | 0,25 MB | LoROM | nenhum |
| Tetris Attack | 1 MB | LoROM | nenhum |
| Shin Kidou Senki Gundam W - Endless Duel | 2 MB | LoROM | nenhum |
| The Legend of Zelda - A Link to the Past | 2 MB | LoROM | nenhum |
| Castlevania - Vampire's Kiss (custom) | 2 MB | LoROM | nenhum |
| Final Fight 3 | 3 MB | HiROM | nenhum |
| Super Castlevania IV | 3 MB | LoROM | nenhum |
| Chrono Trigger (tradução BR) | 4 MB | HiROM | nenhum |
| Super Mario World | 1 MB | SA-1 | SA-1 (versão convertida para SA-1) |
| Mega Man X | 1,5 MB | SA-1 | SA-1 (versão convertida para SA-1) |
| Super Mario Kart ("PSICOPOMPO-FULLSCREEN") | 4 MB | SA-1 | SA-1 (hack) |
| Super Mario RPG (tradução BR) | 4 MB | SA-1 | SA-1 (original) |
| Super Mario World 2 - Yoshi's Island | 2 MB | LoROM | SuperFX |
| The Ultimate Doom (Limited Run) | 4 MB | LoROM | SuperFX |

O Xeno Crisis é um caso à parte. O cartucho traz um RP2040: o `.sfc`, de 128 KB, é só o programa do lado do SNES, e o jogo
mesmo é o `.bin` de 16 MB que roda nesse chip. Ele não abre aqui e não está nos planos de agora.

- **Todos cabem na PSRAM de 8 MB** (o maior tem 4 MB).
- **8 de 14 não usam chip extra** e abrem.
- **4 de 14 usam o SA-1 e abrem.** Ele é um segundo 65816 a 10,7 MHz, três vezes a CPU principal. Com o Kirby Super Star,
  são cinco jogos medidos na placa, com média de 8,8 a 11,4 ms por quadro.
- **2 de 14 usam o SuperFX**, um processador RISC de 10,7-21 MHz, e ainda não abrem (ver
  [`consoles-roadmap.md`](consoles-roadmap.md)).

### Ordem sugerida

1. NES a 60 qps na placa: feito em 14/12/2026, nos 215 jogos da coleção de teste.
2. Game Boy / Game Boy Color e Master System / Game Gear: mesmo tamanho de problema do NES, mesma régua.
3. PC Engine: no limite.
4. PICO-8: precisa do interpretador Lua, é um projeto de software, não de desempenho.
5. SNES: feito em 16/12/2026, antes dos outros. Mega Drive: pesado, só depois de tudo acima.

## Histórico: núcleo em C

As seções abaixo são as medições do núcleo em C, antes da migração (os scripts citados saíram do repositório).

Medido em 17/11/2026 com `firmware/tools/m33_bench.py`: o núcleo compilado de verdade para Cortex-M33
(clang -O2, mapa de memória da RP2350) roda num emulador de CPU ARM que conta cada instrução executada.
A ROM fica na janela da PSRAM, como na placa.

## NES hoje (PPU ponto a ponto, referência de precisão)

| Jogo (quadros medidos) | Instruções M33 por quadro | Para 60 qps | Leituras na PSRAM por quadro |
|---|---|---|---|
| Probotector II (860-862, jogando) | 15,8 M | 945 M instr/s | 40,8 mil |
| Kirby's Adventure (1140-1142, mapa) | 15,4 M | 924 M instr/s | 43,6 mil |
| Castlevania III / Akumajou Densetsu (1230-1232, fase 1-01) | 15,8 M | 947 M instr/s | 40,7 mil |

Ciclos estimados: entre 1,0 e 1,5 ciclo por instrução, ou seja **0,9 a 1,4 GHz para 60 quadros por segundo**.
A RP2350 tem 150 MHz de fábrica e chega a ~300 MHz com overclock, e um dos dois núcleos fica com o vídeo HDMI.
**O núcleo ponto a ponto está de 3 a 5 vezes acima do orçamento.**

## NES com PPU rápida (otimizada para RP2350, 100% idêntica à referência)

Medido com `firmware/tools/m33_bench.py`:

| Jogo (quadros medidos) | Instruções M33 por quadro | Para 60 qps | Frequência estimada (60 qps) | Leituras na PSRAM por quadro |
|---|---|---|---|---|
| Probotector II (860-862, jogando) | **3,98 M** | 239 M instr/s | 239-355 MHz | 40,8 mil |
| Castlevania III / Akumajou Densetsu (1230-1232, fase 1-01) | **4,74 M** | 284 M instr/s | 284-426 MHz | não medido |

Meta de **menos de 4,0 M instruções por quadro** atingida no Probotector II, mantendo identidade exata (imagem, RAM e ciclos) contra a referência ponto a ponto. O Castlevania III ainda passa da meta: o VRC6 conta a IRQ a cada ciclo de CPU (`mapper_cpu_cycle`), o que a previsão de eventos ainda não cobre.

Conferido em 18/11/2026, depois do trabalho do agente Antigravity: `build.sh` (nestest 100%), `tests/identity.sh` (10/10) e `tests/run_blargg.sh` (35/37) passando, e as duas medições acima refeitas de forma independente.

Onde vai o tempo (Probotector II, 3,98 M instruções):

| Função | Parte | O que é |
|---|---|---|
| `ppu_run` (com `fast_chunks` inlinado) | 50,1% | renderização rápida de fundo em blocos de 8 pontos |
| `nes_run_frame` | 27,3% | execução de opcodes 6502 inlinados no laço de quadros |
| `ppu_dots_to_event` | 6,2% | previsão de eventos (vblank, subida analítica de A12 do MMC3) |
| `am_abs` | 4,0% | modo de endereçamento absoluto do 6502 |
| `ppu_step` | 3,6% | linha pré-render e transições de borda |
| `eval_sprites` | 2,6% | avaliação de 64 sprites no ponto 257 |
| outros (`branch`, etc.) | ~6,2% | desvios e controle |

## Plano para caber

O modelo ponto a ponto continua sendo a **referência de precisão**: é ele que passa nos testes de timing
do blargg. A versão da placa troca só a forma de calcular, não o resultado:

1. **PPU por trechos ("catch-up").** Renderizar vários pixels de uma vez, com laços por tile, e só
   sincronizar quando o CPU mexe na PPU, quando um evento previsto acontece (vblank, NMI, sprite 0, IRQ
   do MMC3) ou no fim da linha. Custo esperado: ~2-6 instruções por pixel em vez de ~134 por ponto.
2. **Eventos previstos em vez de avançar a PPU a cada meio ciclo.** O momento do vblank, do sprite 0 e
   da subida de A12 é calculável de antemão.
3. **Teste de identidade.** No PC, as duas PPUs rodam lado a lado e o teste exige quadros idênticos,
   pixel a pixel, em todas as ROMs de teste e jogos.

Meta: **2-4 M instruções por quadro** (120-240 M instr/s), cabendo num núcleo da RP2350 com folga.
É estimativa; a medição volta a ser feita com a mesma ferramenta depois de cada etapa.

## SNES: viabilidade (estimativa de novembro)

Estimativa por componente, com as mesmas premissas da medição acima (núcleo otimizado, 60 qps):

| Parte | Trabalho por segundo | Instruções M33/s (estimado) |
|---|---|---|
| CPU 65816 | ~1,8-3,6 M ciclos | 30-60 M |
| SPC700 (som) | ~1,0 M ciclos | 10-15 M |
| DSP de som (8 vozes, 32 kHz) | 256 mil amostras-voz | 10-15 M |
| PPU por linha (até 4 camadas, 128 sprites, mistura de cores) | 3,4 M pixels | 70-140 M |
| **Total** | | **~120-230 M instr/s** |

O total cabe no papel, mas três coisas tornam o SNES muito mais arriscado que o NES:

- **ROM na PSRAM.** Jogos de SNES têm de 512 KB a 6 MB e leem a ROM de forma espalhada (gráficos,
  tabelas, código). A PSRAM QSPI responde em centenas de nanossegundos quando o dado não está no cache
  de 16 KB, e esse atraso não aparece na contagem de instruções.
- **Precisão.** Nesse orçamento a PPU do SNES tem que ser por linha, não por ponto. Isso já é o que
  fazem os emuladores de SNES em hardware pequeno, com efeitos de raster aproximados.
- **Projetos existentes.** O [frank-snes](https://github.com/rh1tech/frank-snes) (snes9x2010 no
  RP2350 com 8 MB de PSRAM) usa pulo de quadros configurável e, na placa topo de linha, um segundo RP2350
  só para o som.

**Conclusão:** SNES na RP2350-PiZero é possível como modo experimental, com pulo de quadros e
compatibilidade parcial, e só depois que o NES otimizado estiver medido na placa. NES, Game Boy, Game Boy
Color e Master System cabem e são o alvo de qualidade total (revisto em 22/11/2026, ver "Quais consoles cabem").

Situação atual: o SNES roda na placa desde 16/12/2026, com a imagem desenhada por linha e os quadros por segundo do começo
deste documento.
