# Plano de otimização do NES

Objetivo: todo jogo de NES suportado a 60 quadros por segundo estáveis na placa, com folga, e com o menor atraso possível
entre o botão e a imagem.

Este texto junta o que foi medido, como se mede, o que foi feito e o que falta. Ele começou em 01/12/2026 e foi refeito
em 14/12/2026, quando a coleção inteira passou a caber no prazo. As medidas do Super Nintendo estão em
[`performance-and-snes.md`](performance-and-snes.md). O que é medida está marcado como medida. O resto é
estimativa, e só vira número depois de passar pela placa.

## Situação em 14/12/2026

Os 215 jogos da coleção de teste abrem, e todos rodam na placa com todo quadro dentro do prazo, sem overclock. De cada
jogo são 1.800 quadros (30 segundos) com botões apertados, e a imagem tem que sair igual à do mesmo jogo no computador.

| Medido na placa (`cargo xtask board`), a 252 MHz | 13/12 | 14/12 |
|---|---|---|
| Jogos que abrem | 206 | 215 |
| Jogos com todo quadro dentro de 16,67 ms | 158 | **215** |
| Quadros acima do prazo, na soma dos jogos | 6.927 | **0** |
| Tempo médio por quadro, no jogo mediano | 10,35 ms | 5,81 ms |
| Tempo médio por quadro, no jogo mais pesado | 23,53 ms | 9,63 ms |
| Pior quadro: 90% dos jogos ficam até | 18,94 ms | 10,13 ms |
| Pior quadro de todos | 30,20 ms | 15,34 ms |
| Imagem diferente da do computador | 0 | 0 |
| Linhas de vídeo atrasadas | não era contado | 0 |

O tempo é o quadro inteiro do firmware: controles, emulação e cópia da tela. A coluna de 13/12 é o núcleo que já abria
206 jogos, antes desta rodada.

O roteiro de 30 segundos vê quase só o começo de cada jogo. Uma cena mais pesada lá na frente pode passar do prazo, e é
para isso que serve a folga da tabela. Nesse caso, a medição é feita da mesma forma.

### No overclock de 336 MHz

Três jogos pesados, dois deles recentes, jogaram 2 minutos e meio cada um. Os 2 últimos minutos são de um jogador
sorteado, que anda, pula e atira. Nenhum dos 27.000 quadros passou do prazo, a imagem saiu igual à do computador e
nenhuma linha de vídeo atrasou. Em ms:

| Jogo | Média | Pior quadro |
|---|---|---|
| Super Mario Kart Rider | 7,94 | 8,78 |
| The Trial of Kharzoid (2025) | 5,10 | 7,33 |
| Full Quiet | 5,32 | 6,84 |

Depois da imagem em 4:3 e das scanlines (ADR-024), os 18 jogos mais pesados voltaram a jogar os 30 segundos do roteiro a
336 MHz, com monitor 4:3 e scanlines ligadas: todos no prazo, 11,48 ms no pior quadro (Toki), imagem igual à do
computador e nenhuma linha atrasada. A 252 MHz os oito mais pesados também passaram assim, com 15,20 ms no pior quadro.
A tabela do começo, com os 215 jogos, é de antes dessas duas mudanças, da correção da leitura do controle e do som pelo HDMI.

A coleção inteira passou por 336 MHz em 13/12, antes dos últimos cortes no núcleo e só com os 30 segundos do
roteiro: 215 de 215 jogos no prazo, 4,33 ms no jogo mediano e 16,24 ms no pior quadro de todos.

### Jogos mais pesados

Em ms, a 252 MHz. Os dez primeiros eram os de maior média, e os outros seis, os de pior quadro isolado:

| Jogo | Média antes | Média agora | Pior quadro antes | Pior quadro agora | Quadros acima do prazo, antes |
|---|---|---|---|---|---|
| Super Mario Kart Rider | 23,53 | 9,63 | 30,20 | 11,86 | 1.771 |
| Mappy-Land | 18,61 | 6,65 | 20,65 | 8,42 | 1.360 |
| Armadillo | 16,48 | 5,36 | 19,88 | 9,78 | 1.174 |
| The Immortal | 15,39 | 7,42 | 27,29 | 10,51 | 255 |
| Captain Planet | 14,57 | 4,62 | 15,43 | 8,23 | 0 |
| Teenage Mutant Ninja Turtles III | 13,33 | 8,34 | 16,70 | 10,38 | 1 |
| Yo! Noid | 13,33 | 5,56 | 15,59 | 7,24 | 0 |
| Clash at Demonhead | 13,19 | 5,51 | 16,62 | 7,98 | 0 |
| Moon Crystal | 13,11 | 7,73 | 15,44 | 8,67 | 0 |
| Probotector II | 13,03 | 8,35 | 15,60 | 10,43 | 0 |
| Final Mission | 8,36 | 5,15 | 22,16 | 10,54 | 1 |
| S.C.A.T. | 9,54 | 5,59 | 22,09 | 9,65 | 1 |
| Gun Nac | 10,74 | 5,42 | 20,91 | 8,31 | 3 |
| Teenage Mutant Ninja Turtles II | 12,27 | 7,62 | 20,29 | 9,88 | 2 |
| Ninja Crusaders | 9,83 | 4,88 | 19,66 | 8,64 | 2 |
| Star Voyager | 8,15 | 4,96 | 19,61 | 8,49 | 11 |

Nove jogos da coleção não abriam em 13/12, então não têm um antes:

| Jogo que não abria | Média | Pior quadro |
|---|---|---|
| Castlevania III - Dracula's Curse | 7,49 | 11,12 |
| Dragon Ninja | 7,30 | 8,20 |
| Mike Tyson's Punch-Out!! | 6,01 | 8,15 |
| Fire Emblem - Ankoku Ryuu to Hikari no T | 5,86 | 9,13 |
| Splatter House - Wanpaku Graffiti | 5,51 | 8,01 |
| Rolling Thunder | 4,83 | 8,58 |
| Star Wars | 4,79 | 8,64 |
| Shinobi | 4,75 | 7,57 |
| Project Blue | 4,27 | 7,87 |

Os piores quadros de agora são os de Toki (15,34), Shadow of the Ninja (13,22), Mach Rider (12,87), Dragon Ball Z - Kyoushuu! Saiya Jin (12,76) e Super Mario Kart Rider (11,86).

### Origem do ganho

Em milhões de instruções do Cortex-M33 por quadro, medidas na bancada. Um milhão delas dá de 5,3 a 5,9 ms na placa a
252 MHz.

| O que mudou | Exemplos, antes e depois |
|---|---|
| A linha que o jogo não mexe no meio sai de uma vez, e o desenho dela vai para uma fila (ADR-020) | Castlevania: 2,34 para 1,77, e 0,39 disso quem faz é o outro núcleo |
| A interrupção do MMC3 e do MMC5 é prevista, em vez de contada linha a linha | Mappy-Land: 3,73 para 2,30. The Immortal: 3,69 para 2,23 |
| Laço que espera uma flag de $2002 é contado de uma vez | Final Fantasy II: 2,70 para 0,82. Mario Runner: 2,76 para 0,85 |
| Troca de banco de programa não para a PPU | The Immortal, no quadro mais pesado: 3,57 para 1,65 |
| CLI e SEI só refazem a conta com uma interrupção esperando | Captain Planet: 2,11 para 0,89 |
| Escritas seguidas em $2007, com a tela desligada, não põem a PPU em dia | Final Fantasy II montando a tela: 2,80 para 1,39 |
| Os outros registradores da PPU também não, fora do desenho (ADR-021) | Hudson Hawk: 3,81 para 1,39. Nightshade: 3,00 para 1,21 |
| Sprite escrito byte a byte atualiza só as linhas dele | Final Mission e S.C.A.T.: 3,35 para 1,61 |
| Laço que espera um som acabar, em $4015, é contado de uma vez | Star Voyager: 2,87 para 0,81 |

## Como se mede e como se prova

- **Placa:** `cargo xtask board` pede pela serial que ela jogue os jogos do cartão e compara cada um com o computador.
  `--games 3,17-20` escolhe os jogos, `--clock 1` mede no overclock e `--minutes 2` joga cada um por mais 2 minutos. O
  resultado diz qual foi o pior quadro de cada um.
- **Bancada:** `m33-bench rom.nes <quadro> 3 --lines` reparte as instruções pela função embutida e pela linha do fonte.
  Aberta no pior quadro que a placa apontou, é onde se acha o que cortar.
- **Sinal de vídeo:** `cargo xtask signal` lê os pinos do HDMI na própria placa, decodifica a imagem e confere as 525
  linhas e os sincronismos, sem monitor.
- **Nada muda de comportamento.** Toda otimização passa por `cargo test` (programas sorteados no console rápido e no de
  referência, que não tem atalho nenhum), `cargo xtask nestest` (8991 instruções), `cargo xtask identity` (os 215 jogos
  e 2 ROMs de teste, com imagem, RAM, som e ciclos iguais aos da referência; em 14/12 foram 9.000 quadros de cada um),
  `cargo xtask blargg` (130 de 130) e `cargo xtask mesen` (a coleção contra o Mesen, linha a linha, ADR-018).
- **Prova inversa.** Cada atalho novo é estragado de propósito, para ver se algum teste pega. Nos de 14/12 foram 29
  defeitos. Os que passaram na primeira rodada mostraram o que faltava testar: MMC5, as travas do MMC2, uma escrita em
  $2005 pela metade e dois pontos raros. Hoje só passam os 4 que mudam a velocidade e não o resultado.

## Frente 1: custo do núcleo

Feito em 30/11 e 01/12 (commits `452ed82`, `de6be54` e `d1b4a6f`):

- Emulação e vídeo rodando da RAM (a flash tem 16 KB de cache e o laço do console tinha 124 KB).
- Barramento: o ciclo que lê ou escreve RAM ou ROM faz só o acesso enquanto nada pode acontecer.
- PPU: fundo com 4 pixels por consulta a uma tabela de cores; sprites por cima do fundo pronto; pontos avulsos
  com caminho próprio; leitura de $2002 sem tirar a PPU dos blocos; sprites indexados por linha.
- APU: os divisores dos canais andam de uma vez até cada instante de amostra.
- Firmware: os dois controles lidos juntos e tolerância ao quadro que chega até 0,9 ms atrasado.

Feito em 03/12 (commits `e510834` e `0cce523`):

- Cópia de sprites (DMA) em lote quando nada pode acontecer no meio, e em lotes parciais até o próximo evento.
- Laços de espera na RAM contados de uma vez.

Feito em 13 e 14/12: a tabela acima. A linha de pré-render também passou para o caminho rápido.

Nenhum jogo da coleção precisa de mais desempenho. Caso algum precise, restam estas otimizações menores:

| O quê | Quanto custa hoje |
|---|---|
| Ler os controles de Super Nintendo sem esperar parado | 0,2 ms por quadro (medido) |
| Copiar a tela por DMA | 0,25 ms por quadro (medido) |
| Toki: A12 muda a cada escrita em $2006 quando o jogo monta a tela, e o MMC3 conta essas subidas, então a PPU é posta em dia | o pior quadro dele, e o pior da coleção |
| Flag de "sprites demais" calculada só para quem a lê | 1,5% do quadro no Shadow of the Ninja (bancada) |

## Frente 2: jogos pesados e com chip

**Chips.** Os 24 jogos que não abriam em 03/12 abrem. Entraram MMC2, MMC4, MMC5, AxROM, Color Dreams, Bandai FCG, Namco
163, VRC2 e VRC4, Taito TC0190, BNROM e NINA-001, RAMBO-1, JY830623C, GTROM e TxSROM, e o MMC1 de 512 KB. Cada um faz o
que os jogos da coleção usam. O que ficou de fora está no código com um comentário `shortcut:`:

- MMC5: só o que o Castlevania III usa.
- Namco 163: sem os 8 canais de som dele, e sem a proteção da RAM.
- Bandai FCG: sem a EEPROM, então o Dragon Ball Z não salva.
- RAMBO-1 sem a interrupção, que o Shinobi nunca liga, e GTROM sem gravar na própria flash.

**Cabeçalhos velhos.** Frankenstein, Solstice e Willow têm o nome do programa que gerou o arquivo escrito por cima do
cabeçalho, e o número do chip saía errado. Agora ele sai só da metade que sobra inteira, como no Mesen.

**PSRAM.** O jogo é lido da PSRAM pelo cache de 16 KB, e os padrões de imagem também. São de 1 a 389
faltas de cache por quadro, e nenhum jogo da coleção precisou sair dela.

## Frente 3: latência

Pela conta do laço, ainda não medida com instrumento: o controle é lido logo depois do apagamento vertical, o quadro é
emulado, espera o próximo apagamento, é copiado e só então começa a sair. Do botão até o topo da imagem são cerca de 18
ms, e até o fim dela 35 ms. Num NES de verdade são de 0 a 17 ms. Ou seja, há um quadro inteiro a mais, fora o atraso
próprio da TV.

A emulação ficou mais rápida, mas isso ainda não virou latência menor: o tempo que sobra é gasto esperando o apagamento.
É nele que os itens abaixo mexem.

| # | O quê | Ganho estimado | Risco |
|---|---|---|---|
| 1 | Ler o controle o mais tarde possível: começar a emular só quando faltar o tempo de emulação mais uma folga | 4 a 8 ms | médio: um quadro que pesa de repente muito mais que os anteriores passaria do prazo, e hoje não passa |
| 2 | Controle USB consultado a cada 1 ms (hoje a cada 4), com o host USB no núcleo 1 | 1,5 ms em média | médio |
| 3 | Tela acompanhando a emulação linha a linha: o núcleo 1 manda a linha que o console acabou de desenhar, sem esperar o quadro | 16,7 ms (o atraso passa a ser o de um console de verdade) | alto: imagem rasgada se a emulação atrasar numa linha |
| 4 | Rodar um quadro adiantado: emular dois por quadro de tela e mostrar o segundo | 16,7 ms | médio: em 336 MHz, já em 13/12, o dobro do pior quadro cabia no prazo em 192 dos 215 jogos, sem contar guardar e voltar o estado do console |
| 5 | Som, que já sai pelo HDMI: medir quanto ele atrasa e encurtar a fila se der | a medir | baixo |

Antes de mexer, medir: o PC manda um botão pela serial e o firmware registra em que linha da tela a imagem muda.
Com isso cada item acima tem número de antes e depois.

## Frente 4: relógios

**Sistema.** O chip é vendido para 150 MHz a 1,10 V. A placa liga em 252 MHz, e o menu oferece um overclock de 336 MHz a
1,30 V (Ajustes > Overclock, ADR-022).

O plano antigo era trocar de modo de vídeo para subir o relógio, porque o vídeo solta um bit por ciclo. Não foi preciso:
as 525 linhas e os 60 Hz continuam os mesmos, e no overclock cada linha leva mais pontos, 960 em vez de 640 (ADR-023 e
ADR-024).

O limite foi medido nesta placa, um degrau por vez. Cada degrau jogou 4 jogos por 1.800 quadros, com a imagem conferida.
Os tempos são em ms, média e pior quadro, com o núcleo de 13/12:

| Relógio | Tensão | Resultado | Punch-Out!! | Super Mario Kart Rider | Castlevania III | Castlevania |
|---|---|---|---|---|---|---|
| 252 MHz | 1,10 V | passa | 6,00 e 17,04 | 9,52 e 11,62 | 7,51 e 10,84 | 8,47 e 9,28 |
| 302,4 MHz | 1,15 V | falha: travou, errou uma imagem e caiu no menu | | | | |
| 302,4 MHz | 1,20 V | passa | 5,03 e 14,27 | 7,97 e 9,70 | 6,29 e 9,10 | 7,09 e 7,76 |
| 336 MHz | 1,20 V | falha | | | | |
| 336 MHz | 1,25 V | passa | 4,56 e 12,89 | 7,22 e 8,85 | 5,69 e 8,20 | 6,41 e 7,01 |
| **336 MHz** | **1,30 V** | **passa** (o do menu) | 4,56 e 12,89 | 7,22 e 8,83 | 5,69 e 8,24 | 6,41 e 7,00 |
| 351 MHz | 1,30 V | passa | 4,37 e 12,35 | 6,92 e 8,43 | 5,45 e 7,90 | 6,15 e 6,72 |
| 360 MHz | 1,30 V | passa | 4,27 e 12,05 | 6,76 e 8,22 | 5,32 e 7,68 | 6,00 e 6,56 |
| 366 MHz | 1,30 V | passa | 4,21 e 11,88 | 6,65 e 8,08 | 5,24 e 7,58 | 5,91 e 6,45 |
| 372 MHz | 1,30 V | falha: cai no menu | | | | |
| 378 MHz | 1,30 V | falha: lê dados errados ao abrir o cartão | | | | |

Nos degraus que passam, nenhuma linha de vídeo atrasou e o chip esquentou no máximo 6 graus a mais do que tinha ao ligar.
O degrau do menu fica com folga dos dois lados: 50 mV acima da menor tensão em que ele passa, e 30 MHz abaixo do maior
relógio que passa nessa tensão. Acima de 1,30 V o regulador só vai sem a trava de segurança dele, e ela não é tirada.

**Esta tabela vale para uma placa.** O limite muda de chip para chip e com a temperatura. Para medir outra:

```sh
cargo xtask board --clock 1                      # todos os jogos no overclock
cargo xtask board --clock 1 --millivolts 1250    # a mesma coisa com a tensão mais baixa, para ver a folga
```

Se a placa travar no meio, ela reinicia sozinha em 252 MHz, e a falha fica anotada no log.

**Flash e PSRAM.** Ficam as duas em 84 MHz nos dois relógios (o sistema dividido por 3 e por 4). O ponto em que a leitura
é amostrada é medido de novo a cada boot, porque muda com o relógio e com a tensão. Durante o jogo quase não há leitura
da flash. A PSRAM vai até 109 MHz pela folha de dados, e só vale mexer se um jogo mostrar falta de cache demais.

**Cartão SD.** SPI a 24 MHz em qualquer relógio, porque ele sai do PLL da USB. Há o modo de alta velocidade (50 MHz) e,
se os pinos da placa permitirem, o de 4 fios. Só pesa na hora de abrir o jogo: 0,3 s no jogo mediano e 1 s nos
maiores. Em 881 aberturas nas varreduras, 4 demoraram de 2 a 4 s, aos pares, em jogos seguidos e
diferentes de uma varredura para outra. A causa não foi procurada, e nenhuma falhou. O jogo é lido em pedaços de 64 KB,
para uma leitura lenta assim não chegar aos 8 s em que o watchdog reinicia a placa.

**O que falta conferir em 336 MHz:** outros monitores (o dos testes aceita a linha mais longa), o controle USB (o divisor do relógio dele é
exato, mas nenhum controle foi ligado assim ainda) e a coleção inteira pelos 2 minutos e meio.

## Frente 5: o segundo núcleo

O núcleo 1 cuida do vídeo e, desde 13/12, desenha também as linhas do NES (ADR-020). Uma linha leva menos de 10 us, e
ele tem 31,7 us entre uma linha de vídeo e a seguinte.

| O quê | Alívio no núcleo 0 | Estado |
|---|---|---|
| Desenho dos pixels no núcleo 1, com o núcleo 0 só no processador e no estado da PPU | 22% no Castlevania (bancada) | feito |
| Host USB no núcleo 1 | o tempo das consultas ao controle (a medir) | a fazer, junto com a latência |
| Som inteiro no núcleo 1 | 5% a 8% (estimado) | a fazer; hoje o núcleo 0 gera o som |

## Ordem proposta

1. **Conferir o overclock em mais lugares:** o controle USB em 336 MHz, outros monitores e outras placas. O ajuste já fica
   gravado no cartão, e a placa volta nele sozinha.
2. **Latência, itens 1 e 2:** leitura tardia do controle e USB a 1 ms. Antes, a medição pela serial.
3. **Repetir a varredura dos 215 jogos** com o firmware de hoje, e medir à parte o custo do som.
4. **Tela linha a linha ou quadro adiantado,** o que a medição mostrar que vale mais.

Cada etapa só fecha com as provas iguais e a varredura dos 215 jogos na placa.

## Riscos

- **Relógio acima do oficial.** A estabilidade muda de chip para chip e com a temperatura, e a escada foi medida numa
  placa só. Por isso ela liga em 252 MHz, o degrau do menu tem folga e o watchdog traz a placa de volta.
- **Tela linha a linha.** Se a emulação atrasar numa linha, a imagem rasga. Só entra com volta automática para o modo de
  quadro inteiro.
- **Otimização que muda o comportamento.** É o risco que as provas e a prova inversa cobrem.
- **Cena mais pesada que as do roteiro.** A folga da tabela do começo é a primeira resposta, e o overclock a segunda.
