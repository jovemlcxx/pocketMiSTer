# Plano de otimização (01/12/2026)

Objetivo: todo jogo suportado a 60 quadros por segundo estáveis na placa, com folga, e com o menor atraso possível
entre o botão e a imagem. Este plano junta o que já foi medido, o que já foi feito e a ordem do que falta.

O que é medida está marcado como medida. O resto é estimativa, e só vira número depois de passar pela bancada.

## Onde estamos

Bancada (`m33-bench`: o núcleo compilado para o Cortex-M33, instruções por quadro) e placa (Waveshare
RP2350-PiZero a 252 MHz, tempo de emulação por quadro pelo log da serial):

| Jogo | Bancada em 30/11 | Bancada em 01/12 | Placa em 30/11 | Placa em 01/12 |
|---|---|---|---|---|
| 8 Eyes | 5,50 M | 2,49 M | 23 a 30 ms | 11,2 a 13,3 ms |
| Kirby's Adventure | 4,74 M | 2,25 M | não medido | não medido |
| Probotector II | 4,52 M | 2,31 M | não medido | não medido |
| 1943 | 4,29 M | 2,08 M | 36,7 ms (código ainda na flash) | 9,9 a 11,5 ms |
| Akumajou Densetsu | 4,23 M | 1,93 M | não medido | 11,5 a 13,0 ms (antes da 2ª rodada) |

Na placa, em 01/12, também a 59-60 quadros por segundo: Abadox (10,1 a 11,4 ms), DragonStrike (12,4 a 14,2),
Adventures of Lolo 3, Battle City e Circus Charlie (11 a 12 ms).

Em 03/12, com os itens 1 e 2 da frente 1 feitos (abaixo), a bancada caiu mais 9% no total de 35 jogos, e a placa
mede de 6,7 a 9,1 ms no 1943 e 7,9 ms no 8 Eyes, a 59-60 quadros por segundo.

**Orçamento.** Um quadro tem 16,67 ms. Fora da emulação o laço do firmware gasta cerca de 0,4 ms (controles e
cópia da tela). Pela relação medida no 8 Eyes, 1 milhão de instruções da bancada dá de 5,3 a 5,6 ms na placa. Cabem
então cerca de 2,9 M instruções por quadro. Com 20% de folga, a meta é ficar abaixo de 2,4 M no pior caso.

## Como se mede e como se prova

- **Bancada:** `m33-bench rom.nes <quadro> 3 --lines` reparte as instruções pela função embutida e pela linha do
  fonte. É onde se acha o que cortar.
- **Placa:** o log da serial dá, a cada 300 quadros, os quadros por segundo, o tempo de emulação por quadro e as
  faltas no cache da flash.
- **Nada muda de comportamento.** Toda otimização passa por: teste diferencial da PPU rápida contra a de
  referência (inclui leituras de $2002 com pontos adiados), nestest (8991), identidade (10/10), blargg (51/56),
  replay (65/65) e comparação de áudio e tela com a versão anterior do núcleo em 13 jogos por 1.500 quadros.
- **Prova inversa.** A cada rodada, dois erros são postos de propósito para confirmar que os testes os pegam.
  Em 01/12: com o evento da PPU conferido um ciclo depois, 0 de 65 casos passam; com a leitura de status sem a
  proteção do sprite 0, o teste diferencial falha e o áudio do 8 Eyes e do Castlevania sai diferente.
- **A trazer para o repositório** (hoje são scripts soltos da bancada): a varredura da coleção, a comparação de
  áudio e tela entre duas versões do núcleo e o passeio pelos jogos na placa pela serial. Viram `cargo xtask`.

## Frente 1: custo do núcleo

Feito em 30/11 e 01/12 (commits `eddcea1`, `1cbdf01` e `e86a641`):

- Emulação e vídeo rodando da RAM (a flash tem 16 KB de cache e o laço do console tinha 124 KB).
- Barramento: o ciclo que lê ou escreve RAM ou ROM faz só o acesso enquanto nada pode acontecer.
- PPU: fundo com 4 pixels por consulta a uma tabela de cores; sprites por cima do fundo pronto; pontos avulsos
  com caminho próprio; leitura de $2002 sem tirar a PPU dos blocos; sprites indexados por linha.
- APU: os divisores dos canais andam de uma vez até cada instante de amostra.
- Firmware: os dois controles lidos juntos e tolerância ao quadro que chega até 0,9 ms atrasado.

Feito em 03/12 (commits `cacdb50` e `6ca11f9`), itens 1 e 2 da tabela:

- Cópia de sprites (DMA) em lote quando nada pode acontecer no meio, e em lotes parciais até o próximo evento.
- Laços de espera: um desvio para trás que volta ao mesmo ponto com os mesmos registradores, sem escrita e sem
  ciclo completo no meio, tem as voltas até o próximo evento contadas de uma vez. A referência nunca pula nada, e
  `tests/idle.rs` roda dez tipos de espera contra ela.

A fazer, na ordem do retorno estimado:

| # | O quê | Onde pesa | Estimativa |
|---|---|---|---|
| 1 | Cópia de sprites (DMA) em lote: são 513 ciclos por quadro pelo caminho completo | todo jogo | feito: 90 a 100 mil instruções a menos por quadro (Probotector II, Kirby, 8 Eyes, 1943) |
| 2 | Laços de espera: detectar o jogo parado esperando o vblank e saltar para o próximo evento | jogos que esperam em laço (o 8 Eyes passa a tela de título inteira assim) | feito: -9% no total de 35 jogos, até -37%; Final Fantasy II e Pipe Dream ficaram 1% a 2% mais caros (a conferência em todo desvio para trás custa e eles não ganham) |
| 3 | Linha de pré-render e fim de linha pelo caminho rápido (hoje ponto a ponto) | todo jogo | 40 a 70 mil |
| 4 | Laço do fundo: atributo uma vez por par de tiles, contas em 32 bits | todo jogo (é 20% do quadro) | 30 a 60 mil |
| 5 | Processador: uma conferência só no começo de cada instrução, em vez de três | todo jogo | 50 a 100 mil |
| 6 | Som: serra do VRC6 em lote e mistura das amostras | jogos com VRC6 | 10 a 30 mil |

Meta da frente: 2,0 M no jogo mediano e 2,4 M no mais pesado.

## Frente 2: jogos pesados e com chip

**MMC3.** São 77 dos 215 jogos da coleção. A interrupção dele depende de prever quando a linha A12 sobe, e essa
previsão era refeita a cada byte da cópia de sprites e varria os 64 sprites por linha. As duas coisas saíram em
01/12 (Kirby: de 2,64 M para 2,25 M). Falta um caminho direto para sprites de 16 linhas e medir os 77 jogos.

**Som de expansão.** Sunsoft 5B e pulsos do VRC6 já andam em lote. O Namco 163 (4 jogos, ainda sem suporte) tem 8
canais e é o mais caro: entra já em lote.

**Chips que faltam.** Dos 215 jogos da coleção, 191 (88%) usam chips já suportados. Os 24 restantes:

| Dificuldade | Chips (jogos na coleção) |
|---|---|
| Fácil (troca de bancos simples) | AxROM (3, entre eles Battletoads), Color Dreams (1), BNROM (1), Camerica (1) |
| Média (bancos e interrupção própria) | VRC2 e VRC4 (3, entre eles Gradius II), MMC2 (1, Punch-Out), MMC4 (1), Irem H3001 (2), Taito TC0190 (1), TxSROM (1), RAMBO-1 (1), Bandai FCG (1) |
| Difícil | Namco 163 (4), MMC5 (1, Castlevania III americano) |
| A identificar | mappers 91 e 111 (1 cada) |

**PSRAM.** O jogo é lido pelo cache de 16 KB. No 8 Eyes são 46 mil acessos e menos de 300 faltas por quadro
(medido). Em jogo grande com gráficos espalhados pode pesar mais; se pesar, os padrões de imagem vão para a SRAM.

**Varredura da coleção.** Os 191 jogos suportados rodando na bancada, sem apertar nada, até o quadro 1500, com o
núcleo de 03/12 (`6ca11f9`). Os 10 mais pesados, com as três funções que mais gastam:

| Jogo | Chip | Instruções por quadro | Onde vai |
|---|---|---|---|
| Mappy-Land | MMC3 | 3,69 M | `Ppu::run` 29%, `Board::ppu_sync` 26%, `Nes::run_frame` 20% |
| Final Fantasy II | MMC1 | 3,22 M | `Ppu::run` 24%, `Nes::run_frame` 23%, `Board::io_read` 21% |
| Pipe Dream | NROM | 3,13 M | `Nes::run_frame` 24%, `Ppu::run` 24%, `Board::io_read` 22% |
| Shadow of the Ninja | MMC3 | 3,03 M | `Ppu::run` 28%, `Nes::run_frame` 21%, `Board::io_read` 17% |
| The Immortal | MMC3 | 2,93 M | `Ppu::run` 51%, `Nes::run_frame` 16%, `Ppu::step` 6% |
| Ninja Gaiden | MMC1 | 2,84 M | `Ppu::run` 28%, `Nes::run_frame` 22%, `Board::io_read` 18% |
| Super Mario Bros. 2 (e o Super Mario USA) | MMC3 | 2,57 M | `Ppu::run` 39%, `Board::ppu_sync` 37%, `Ppu::step` 9% |
| Zelda II | MMC1 | 2,52 M | `Ppu::run` 33%, `Nes::run_frame` 19%, `Board::io_read` 13% |
| Mach Rider | NROM | 2,44 M | `Ppu::run` 42%, `Nes::run_frame` 29%, `Ppu::step` 7% |
| Teenage Mutant Ninja Turtles II | MMC3 | 2,43 M | `Ppu::run` 44%, `Nes::run_frame` 27%, `Board::ppu_sync` 5% |

Mediana de 1,77 M; 90% dos jogos abaixo de 2,21 M. Acima da meta de 2,4 M ficam esses 10 jogos, e acima dos 2,9 M
que cabem no quadro, os 5 primeiros: são os candidatos a ficar abaixo de 60 quadros por segundo na placa (a conferir
nela, jogando). Dois padrões se repetem: `Board::io_read` alto (leitura de registradores em laço que o item 2 não
pega) e `Board::ppu_sync` alto (a PPU posta em dia a cada escrita, no Mappy-Land e no Super Mario Bros. 2).

## Frente 3: latência

Hoje, pela conta do laço (ainda não medido com instrumento): o controle é lido logo depois do apagamento
vertical, o quadro é emulado (10 a 14 ms), espera o próximo apagamento, é copiado e só então começa a sair. Do
botão até o topo da imagem são cerca de 18 ms, e até o fim dela 35 ms. Num NES de verdade são de 0 a 17 ms. Ou
seja, há um quadro inteiro a mais, fora o atraso próprio da TV.

| # | O quê | Ganho estimado | Risco |
|---|---|---|---|
| 1 | Ler o controle o mais tarde possível: começar a emular só quando faltar o tempo de emulação mais uma folga | 3 a 6 ms | baixo |
| 2 | Controle USB consultado a cada 1 ms (hoje a cada 4), com o host USB no núcleo 1 | 1,5 ms em média | médio |
| 3 | Tela acompanhando a emulação linha a linha: o núcleo 1 manda a linha que o console acabou de desenhar, sem esperar o quadro | 16,7 ms (o atraso passa a ser o de um console de verdade) | alto: imagem rasgada se a emulação atrasar numa linha |
| 4 | Som, quando existir: buffer de 1 a 2 quadros | evita atraso novo | baixo |

Antes de mexer, medir: o PC manda um botão pela serial e o firmware registra em que linha da tela a imagem muda.
Com isso cada item acima tem número de antes e depois.

## Frente 4: relógios

**Sistema.** O sinal de vídeo sai um bit por ciclo do processador, então o relógio do sistema é sempre 10 vezes o
relógio de pixel. Subir o relógio é trocar de modo de vídeo:

| Modo | Pixel | Sistema | Ganho sobre hoje | Observação |
|---|---|---|---|---|
| 640x480 a 60 Hz | 25,2 MHz | 252 MHz | base | o de hoje |
| 720x480 a 60 Hz | 27,0 MHz | 270 MHz | 7% | o 480p das TVs |
| 800x480 a 60 Hz | 30,9 MHz | 309 MHz | 23% | |
| 848x480 a 60 Hz | 33,75 MHz | 337,5 MHz | 34% | 16:9, imagem 4:3 no centro |
| 1120x480 a 60 Hz | 36,0 MHz | 360 MHz | 43% | 21:9 para monitor ultrawide; modo fora do padrão, a testar no monitor |
| 800x600 a 60 Hz | 40,0 MHz | 400 MHz | 59% | |

Todos ficam acima dos 150 MHz oficiais do chip, e os de cima pedem mais tensão no núcleo (o regulador interno
sai de fábrica em 1,10 V). O limite varia de placa para placa, então ele é medido, não suposto:

1. Para cada degrau: a PSRAM inteira testada, depois um jogo rodando 10 minutos com a soma de verificação de cada
   quadro comparada com a do PC, lendo a temperatura do chip.
2. Fica valendo o maior degrau que passa, usado um degrau abaixo. O 252 MHz continua como modo seguro.

Esses modos são os mesmos que resolvem a imagem esticada em TV 16:9 e em monitor ultrawide.

**Flash.** Está como a ROM de boot a deixa: leitura em 4 fios com um comando a cada acesso, a 84 MHz. Passa para
leitura contínua, sem o comando, com o relógio do sistema dividido por 2. Durante o jogo quase não há leitura da
flash; o ganho é no menu e no cartão. O limite do chip (identificação `20 40 18`) vem da folha de dados.

**PSRAM.** Hoje 84 MHz. O limite do chip a 3,3 V é 109 MHz pela folha de dados (a conferir). Com o sistema entre
309 e 327 MHz o divisor 3 dá de 103 a 109 MHz. O atraso de leitura já é medido a cada boot.

**Cartão SD.** SPI a 21 MHz. Há o modo de alta velocidade (50 MHz) e, se os pinos da placa permitirem, o de 4
fios. Só pesa na hora de abrir o jogo.

**Controles SNES.** A leitura leva 0,2 ms por quadro. Dá para encurtar os pulsos ou ler durante a espera pelo
apagamento, que hoje é tempo parado.

## Frente 5: o segundo núcleo

O núcleo 1 só cuida do vídeo. Pela conta do código ele fica ocioso cerca de 70% do tempo (medir antes).

| O quê | Alívio no núcleo 0 (estimado) | Dificuldade |
|---|---|---|
| Host USB no núcleo 1 | o tempo das consultas ao controle | média |
| Som inteiro no núcleo 1 | 5% a 8% | média |
| Desenho dos pixels no núcleo 1, com o núcleo 0 só no processador e no estado da PPU | 25% a 30% | alta: sprite 0 e "sprites demais" têm que ser calculados sem desenhar |

## Ordem proposta

1. **Núcleo, do item 3 em diante** da frente 1 (1 e 2 feitos em 03/12), com a varredura da coleção como régua e os
   5 jogos acima de 2,9 M primeiro.
2. **Relógios junto com os modos de vídeo:** teste de estresse, degraus de 270 e 309 MHz, modos 16:9 e ultrawide.
3. **Latência, itens 1 e 2:** leitura tardia do controle e USB a 1 ms. Antes, a medição pela serial.
4. **Chips fáceis**, depois os médios.
5. **Tela linha a linha** e o que couber no núcleo 1.

Cada etapa só fecha com as provas iguais, o número de antes e depois na bancada e a medida na placa.

## Riscos

- **Relógio acima do oficial.** A estabilidade muda de chip para chip e com a temperatura. Por isso o teste por
  degrau, a folga de um degrau e o modo seguro. Se a placa travar, ela já reinicia em modo de gravação.
- **Tela linha a linha.** Se a emulação atrasar numa linha, a imagem rasga. Só entra depois de a frente 1 dar
  folga em toda linha, e com volta automática para o modo de quadro inteiro.
- **Otimização que muda o comportamento.** É o risco que as provas e a prova inversa cobrem. Os 65 casos de
  replay não exercitam jogos que esperam o sprite 0; a comparação em 13 jogos cobre (8 Eyes e Castlevania).
