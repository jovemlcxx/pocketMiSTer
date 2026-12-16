# Decisões do projeto

Cada decisão fica como foi tomada, com a data. Quando algo muda, entra uma revisão ou uma decisão nova, e o status avisa.

## ADR-001: Tudo em Rust
Status: aceita (21/11/2026)
Contexto: o projeto inteiro passa a ser Rust.
Decisão: núcleo NES, ferramentas do PC (`nes_run`, `nestest_check`), testes, ferramentas que hoje são Python
(`make_clip.py`, `m33_bench.py`, `hardware/gerar_esquema.py`) e o firmware da RP2350 serão Rust. O C fica só como
referência até a troca, em `firmware/`.
Consequências: nenhum código novo em C ou Python; os scripts `.sh` viram comandos Rust (`cargo xtask` ou binários).

## ADR-002: Núcleo `no_std`, sem `unsafe`
Status: aceita (21/11/2026)
Contexto: o mesmo núcleo roda no PC (testes) e no Cortex-M33 da RP2350.
Decisão: crate do núcleo com `#![no_std]`, sem alocação na emulação, sem ponto flutuante e sem `unsafe`. Na camada de
hardware da placa, `unsafe` só onde for inevitável, isolado e com comentário `// SAFETY:`.
Consequências: a `rust-anything analyze` marcou `src/nes/` como "manter em C" por causa dos `__attribute__` de
otimização; é falso positivo, o código é portável e é portado.

## ADR-003: Critério de igualdade é bit a bit com o C
Status: aceita (21/11/2026)
Contexto: o C passa no nestest, em 35 testes do blargg e no teste de identidade da PPU.
Decisão: o Rust tem que reproduzir exatamente a saída do `nes_run` em C gravada em `rust/app-cases/` (66 casos: 8 jogos
com hash de imagem, RAM e ciclos de cada um de 1500 quadros, e 57 ROMs de teste com o texto e o resultado em $6000).
Consequências: `rust-anything app replay` tem que dar 66/66 depois de cada unidade. Uma diferença é bug do porte.
Revisão (21/11): com o núcleo todo em Rust e a APU nova (que muda a saída de propósito: blargg de 35 para 50
aprovados, IRQ de quadro e DMC nos jogos), os 66 casos foram regravados a partir do `nes_run` em Rust. Daqui
para frente a referência é essa; o C só serviu para provar o porte antes da APU.
Revisão (14/12): a referência passou a ser o Mesen, na coleção inteira (ADR-018). Os casos gravados saíram de uso: eles
mudam a cada acerto de tempo, e só diziam que algo mudou, não quem estava certo.

## ADR-004: APU direto em Rust
Status: aceita (21/11/2026)
Contexto: a APU em C estava pela metade quando o projeto passou para Rust.
Decisão: o trabalho foi guardado em `git stash` ("APU em C pela metade"), só como referência; a APU é escrita em Rust
depois que o núcleo atual estiver portado.
Consequências: os 21 testes de APU continuam falhando até lá; eles já estão gravados como falha na referência.

## ADR-005: Desempenho no Cortex-M33 não pode piorar
Status: aceita (21/11/2026)
Contexto: o C faz 3,98 M instruções por quadro (Probotector II) e 4,74 M (Castlevania III) no Cortex-M33.
Decisão: o núcleo Rust compilado para `thumbv8m.main-none-eabihf` é medido pela mesma bancada de emulador ARM e não pode
passar desses números.
Consequências: a bancada também é portada para Rust (ADR-001).
Resultado (21/11): Probotector II 3,95 M, Castlevania III 4,41 M; os dois abaixo do C.

## ADR-006: Paradas
Status: revista (21/11/2026)
Decisão original: parar para revisão depois de cada unidade.
Revisão: depois dos mappers ficou decidido seguir todas as unidades sem parar; só um bloqueio real
(decisão dele, hardware) interrompe.

## ADR-007: ROMs fora do repositório
Status: aceita (21/11/2026); os casos gravados saíram de uso em 14/12 (ADR-003) e também ficam fora do repositório
Contexto: os casos gravados usam ROMs comerciais (`roms/`) e de teste (`referencias/`), que não vão para o git.
Decisão: os casos guardam os caminhos absolutos desta máquina e só a saída gravada é versionada.
Consequências: o replay só roda numa máquina com as mesmas ROMs nos mesmos caminhos.

## ADR-008: Firmware com rp235x-hal, sem runtime assíncrono
Status: aceita (21/11/2026)
Contexto: a pergunta embassy-rp ou rp235x-hal ficou aberta.
Decisão: rp235x-hal. O vídeo DVI precisa de PIO e DMA com tempo exato e do registrador GPIOBASE do PIO (a placa
liga o HDMI nos GPIO 32-39, que só o PIO alcança); isso é programado direto nos registradores, e um executor
assíncrono não ajudaria. Núcleo 1 só para o vídeo, núcleo 0 para menu e emulação.
Consequências: o `unsafe` do firmware fica em `video.rs` (registradores, buffers compartilhados entre os núcleos) e
em `main.rs` (a flash mapeada do pacote e o console em `static`), cada um com `SAFETY`.

## ADR-009: Jogos da flash nesta versão
Status: revista pela ADR-014 (30/11/2026); o pacote da flash continua valendo para jogos de NES, sem cartão
Contexto: gravar ROM na flash durante a execução exige rodar da RAM com o XIP desligado e religá-lo pela rotina
salva pela ROM de boot da RP2350; carregar do cartão para a SRAM não cabe junto com o console, a tela e os buffers
de vídeo (512 KB).
Decisão: os jogos vão num pacote (`cargo xtask pack`) gravado pelo picotool a 8 MB da flash, junto com o
firmware; o emulador lê a ROM direto da flash mapeada. Cartão SD e PSRAM ficam para a próxima etapa.
Consequências: trocar a lista de jogos é gravar o pacote de novo pelo USB.

## ADR-010: Mesen2 como referência de todo console novo
Status: aceita (22/11/2026)
Contexto: o NES seguiu o Mesen. Os projetos de SNES que já existem na RP2350 usam o snes9x em C. O
Mesen2 emula também SNES, Game Boy/Color, GBA, PC Engine, Master System/Game Gear e WonderSwan.
Decisão: cada console novo é escrito em Rust seguindo o Mesen2 (GPL-3, compatível com a licença do projeto), com o
mesmo método do NES: referência fiel no PC, medição no M33, versão rápida comparada com a referência. Primeiro o
SNES, quando a placa chegar. Plano em `docs/consoles-roadmap.md`.
Consequências: nada de snes9x ou outro núcleo pronto; o SNES é o maior trabalho da lista e roda na placa como modo
experimental (pulo de quadros, sem SA-1 e SuperFX).
Revisão (16/12): "seguindo" quer dizer usar como referência de comportamento; o código dos núcleos é escrito para este
projeto. O SNES não teve a versão ponto a ponto: nasceu por linha, e a imagem é comparada direto com o Mesen2 (ADR-025). O
SA-1 saiu da lista do que fica de fora e já funciona.

## ADR-011: Console em `static`, religado no lugar
Status: aceita (30/11/2026)
Contexto: o `main` do firmware montava o console com `Nes::new` e o movia para o `static`. O compilador reservava
313 KB de pilha para isso, e depois dos `static` a placa tinha 236 KB livres: abrir qualquer jogo escreveria por cima
dos buffers de vídeo. O firmware nunca tinha rodado na placa, então ninguém viu.
Decisão: o `nes-core` ganha `Nes::blank()` (constante: o console desligado), `Nes::restart(rom)` (liga no lugar,
campo a campo) e `Nes::eject()` (solta a ROM). `Nes::new` passa a ser `blank` mais `restart`, então o PC e a placa
andam pelo mesmo caminho. O firmware pinta a pilha livre no boot, põe a folga medida no log e usa o limite de pilha
do M33 (`MSPLIM`) no fim dos `static`: estourar a pilha vira falha na hora.
Consequências: `main` usa 2 KB de pilha. Quem acrescentar um campo ao console tem que zerá-lo em `restart` (a
desestruturação exaustiva faz o compilador cobrar); `nes-core/tests/restart.rs` compara um console religado com um
recém-criado.

## ADR-012: Jogos do cartão SD na SRAM enquanto não há PSRAM
Status: substituída pela ADR-014 no mesmo dia, quando a PSRAM foi soldada (30/11/2026); mudava a ADR-009
Contexto: é preciso testar com os jogos do cartão antes de soldar a PSRAM.
Decisão: `embedded-sdmmc` sobre o SPI1 programado direto nos registradores (a rp235x-hal 0.3 não tem os GPIO
30-47), a 400 kHz para iniciar e 21 MHz depois. O jogo escolhido é copiado para um buffer de 256 KB mais o
cabeçalho, na SRAM. Cabe porque o menu passou a desenhar na imagem do próprio console, sem uma tela só dele. Jogo
maior mostra "jogo grande demais sem PSRAM". O pacote da flash continua valendo quando não há cartão.
Consequências: sobram cerca de 25 KB de pilha (22 KB livres medidos com um jogo rodando). A lista tem os 64
primeiros `.nes` da pasta `nes/` e da raiz, na ordem do cartão; a árvore de `docs/frontend-and-sd.md` fica para
depois. Com a PSRAM o buffer sai da SRAM.

## ADR-013: Controle USB pelo PIO, porte do Pico-PIO-USB
Status: aceita (30/11/2026)
Contexto: os testes pedem um controle ligado direto na placa, e ela tem uma segunda USB-C nos GPIO
28 e 29. O controlador USB do chip fica com a porta serial (log e gravação).
Decisão: host USB de baixa e plena velocidade no PIO1, portando os três programas e a sequência das transações do
Pico-PIO-USB (licença MIT, registrada em `LICENSE.md`). O que não depende de hardware (CRC, codificação dos pacotes,
descritores, relatórios HID e XInput) fica em `rust/usb-core`, com testes; o resto em `board/src/usbh.rs`, com 5 KB
de código na RAM para o que tem prazo de microssegundos. Um aparelho, sem hub.
Consequências, todas vistas na placa:
- O resistor R22 da Waveshare (2,2 k do D+ ao 3V3) deixa a porta vazia igual a um aparelho de plena velocidade
  parado. Por isso ninguém conta como ligado pelo estado dos fios: a porta é sondada a cada 0,5 s (reset e um pedido),
  e o controle é dado como tirado depois de 250 ms sem resposta. Pelo mesmo resistor, aparelho de baixa velocidade
  não funciona nessa porta sem tirar o R22 (o firmware avisa no log).
- A enumeração pede os nomes do aparelho (idiomas, fabricante, produto, série) e, no modo Xbox 360, acende a luz do
  jogador, como um computador faz. Sem os nomes, o 8BitDo sai do modo Xbox meio segundo depois de configurado e
  volta como controle de Switch, que só fala depois de uma conversa que o firmware não faz.
- O autoteste do boot manda um pacote e o lê de volta; o resultado vai para o log.

## ADR-014: Jogos do cartão na PSRAM; emulação e vídeo rodando da RAM
Status: aceita (30/11/2026); substitui a ADR-012. Desde a ADR-025 o código do núcleo só vai para a RAM quando um jogo abre
Contexto: com a PSRAM soldada, o firmware a reconheceu (id `0d 5d`, 8 MB) e o teste dos 8 MB deu 0 erros. Na mesma
bancada apareceu a causa da lentidão: o laço do console (`Nes::run_frame`, com tudo embutido) tem 124 KB e rodava da
flash, que tem 16 KB de cache. No 8 Eyes eram de 21 mil a 151 mil faltas de cache por quadro, a 0,39 us cada. O vídeo
(núcleo 1) disputava o mesmo cache, e a imagem falhava.
Decisão:
- O jogo aberto do cartão vai para a PSRAM (`psram.rs`), pela janela com cache. O buffer de 256 KB sai da SRAM. Sem
  PSRAM, só abrem os jogos do pacote gravado na flash.
- O código que não pode esperar pela flash roda da RAM: tudo do `nes-core`, o módulo `video`, os tratadores de
  interrupção do vídeo e do controle USB e as cópias de memória. A escolha é feita no `memory.x`, pelo nome dos
  símbolos (seção `.ramtext`), porque o `nes-core` não aceita `unsafe` e não pode levar o atributo de seção. O
  `__pre_init` do `main.rs` copia essa seção da flash para a RAM no boot.
- O atraso de leitura da PSRAM é medido a cada boot, e não fixo: nesta placa passaram 2 a 6, e o firmware usa 4.
Consequências: a RAM fica com 177 KB de código, 117 KB de dados iniciados e 114 KB zerados; sobram 100 KB de pilha
(eram 20). No 8 Eyes a emulação caiu de 32-82 ms para 23-30 ms por quadro, e a tela passou de 10-29 para 30 quadros
por segundo, sem oscilar. Quem acrescentar um módulo com prazo curto precisa pôr o nome dele no `memory.x`.

## ADR-015: O caminho rápido do núcleo só pula o que não mudaria nada
Status: aceita (01/12/2026)
Contexto: com o código na RAM a placa fazia 30 quadros por segundo (23 a 30 ms por quadro no 8 Eyes). O perfil por
linha (`m33-bench --lines`) mostrou três gastos: 38 instruções de conferência em cada ciclo do processador, 250
instruções por bloco de 8 pixels de fundo e a PPU saindo dos blocos a cada leitura de $2002 de um laço de espera.
Decisão: o modelo continua o mesmo (um ciclo do processador é um acesso ao barramento, e a PPU rápida dá o mesmo
resultado da ponto a ponto). O caminho rápido só deixa de fazer o que, naquele ciclo ou ponto, não mudaria nada:
- `Cpu::due` é o primeiro ciclo em que o barramento precisa conferir algo (DMA, APU, evento da PPU, IRQ do mapper,
  amostragem das interrupções). `Board::plan` o calcula no fim de cada ciclo completo, e o CPU o traz para agora
  quando mexe no I. Antes dele, um acesso à RAM ou à ROM é só o acesso. Qualquer outro endereço é ciclo completo.
- O relógio-mestre vale `tick0 + 12 x ciclos` e só é posto em dia nos ciclos completos e no fim do quadro.
- Na PPU, a leitura de $2002 pode deixar pontos por fazer quando eles não mudam o que ela devolve: a parte visível
  da linha sem sprite 0 no caminho e o que não fecha um bloco das buscas do fim da linha. O ponto 257 nunca espera.
- Na APU, o som só é lido nos instantes de amostra; entre um e outro os divisores andam de uma vez.
Consequências: quem acrescentar ao barramento algo que possa mudar num ciclo qualquer tem que entrar em
`Board::plan`, senão os ciclos rápidos passam por cima. Quem acrescentar à PPU algo que mude o status no meio da
linha tem que entrar em `Ppu::run_for_status`. As provas de cada mudança, e a prova inversa (erro posto de
propósito), estão em `docs/optimization-plan.md`.

## ADR-016: Frontend na placa em 640x480, com a largura da imagem acertada para o monitor
Status: aceita (03/12/2026)
Contexto: o frontend do `interface` foi ligado ao firmware. O monitor do teste é ultrawide e estica o sinal de
640x480 para a tela toda, e a imagem 4:3 chegava larga, sem faixas pretas. Os modos de vídeo maiores do `interface`
(800x480, 848x480) dariam colunas iguais, mas pedem o relógio a 309 ou 337 MHz, ainda não testado na placa.
Decisão:
- As telas são desenhadas numa tela de 320x240 com 256 cores (0-63 do NES, 64-95 do tema, 96-255 do fundo), e o jogo
  ocupa x 32 a 288. O código do `interface` roda da flash; o vídeo e o núcleo continuam na RAM (ADR-014).
- O ajuste Monitor (4:3, 16:9 ou 21:9) estreita a imagem dentro dos 640 pixels da linha (640, 480 ou 360 de largura),
  com faixas pretas dos lados, para o monitor que estica o sinal devolver 4:3. Cada coluna da tela de 320 sai com 1
  ou 2 pixels, por uma tabela que o núcleo 1 refaz entre um quadro e outro quando o ajuste muda.
Consequências: em 21:9 uma coluna em cada 8 sai com o dobro da largura, e em 16:9 as colunas alternam 1 e 2 pixels;
colunas iguais, só com os modos maiores. Os ajustes ainda não ficam gravados no cartão, então a placa liga em 21:9, o
formato do monitor do teste. A pilha tem cerca de 49 KB livres no boot e 30 KB durante o jogo.
Revisão (14/12): o relógio subiu sem trocar de modo de vídeo (ADR-023), e a pilha tem 32 KB livres no boot. Uma foto do
que sai nos pinos do HDMI (`cargo xtask signal`) mostrou dois erros na imagem dos jogos, e os dois saíram:
- **Corte das bordas.** Ele tira 8 pontos de cada lado, para esconder a coluna que muitos jogos deixam suja. Ligava já com
  a tela preta do começo e nunca mais desligava: 209 dos 215 jogos saíam cortados, e 142 perdiam desenho (no Castlevania,
  a primeira letra do placar). Agora só corta enquanto o próprio jogo esconde a coluna da esquerda, pelos bits de $2001.
- **Proporção.** Os jogos saíam com pontos quadrados dentro da moldura 4:3. A primeira correção usou o ponto de 8:7 de
  uma TV, com barras dentro da moldura, e a ADR-024 a trocou.

## ADR-017: Em que ponto cada coisa acontece, quem diz é o Mesen2
Status: aceita (14/12/2026); detalha a ADR-010
Contexto: a NESdev Wiki diz o que cada registrador faz, mas nem sempre em que ponto da linha a mudança passa a
valer. Com a coleção comparada quadro a quadro (ADR-018), dezenas de jogos tinham linhas diferentes por isso.
Decisão: o ponto exato vem do código do Mesen 2.2.1 (commit `20ba206`), a mesma versão que roda na comparação. Os
que mudam a imagem têm um caso em `nes-core/tests/ppu_timing.rs`, na PPU de referência e na rápida, e os do
processador estão nas ROMs do blargg:
- a segunda escrita em $2006 chega a `v` 3 pontos depois; a de $2001 liga as buscas um ponto depois e a rolagem
  mais um; a tabela de padrões do fundo é a da hora em que o nome do tile foi buscado;
- um acesso a $2007 leva 6 pontos: o dado chega no 5º e o endereço anda no 6º. Com a tela sendo desenhada, a escrita
  cai no endereço que a PPU está buscando. A leitura no ciclo seguinte a outra é ignorada;
- as duas flags de sprite de $2002 apagam um ponto antes da de vblank (a wiki põe as três juntas). Rollergames e
  Saint Seiya leem bem entre os dois pontos;
- a flag de sprites demais liga no ponto certo e com o defeito do chip, e o Flintstones decide por ela a ordem dos
  sprites;
- o controle guarda os botões do instante em que o sinal de $4016 desce, e não de quando ele sobe
  (`nes-core/tests/pad.rs`);
- com $2003 em 8 ou mais quando o desenho começa, 8 bytes da lista de sprites vão para cima dos dois primeiros (Toki);
- o contador do cartucho anda antes do acesso do processador. Um desvio tomado não vê a interrupção que só chegou no
  último ciclo, e a primeira instrução de uma interrupção sempre roda antes da próxima.
Exceção: os registradores do fundo recarregam também no ponto 257, como no diagrama da wiki. O Mesen não recarrega ali,
e isso só aparece na linha em que o jogo liga a tela no meio do quadro.
Consequências: quem mexer no tempo da PPU roda `cargo xtask mesen` e `cargo xtask blargg`. Ler o código da versão que
está rodando, e não o da última: a primeira leitura, feita numa versão mais nova, não explicava as diferenças.

## ADR-018: A coleção inteira comparada com o Mesen, quadro a quadro
Status: aceita (14/12/2026); muda a referência da ADR-003
Contexto: os casos gravados provam que nada mudou, mas não que estava certo. Faltava uma referência de fora.
Decisão: `cargo xtask mesen` roda cada jogo de `roms/` no Mesen e no `nes-core` por 1.800 quadros (30 segundos) ou mais,
com os mesmos botões (`nes_core::trial`), e compara cada linha de cada quadro.
- O Mesen roda sem janela, de uma cópia em `rust/target/mesen/`: nada é lido nem gravado nas pastas do Mesen de quem
  usa. Os saves da cópia são apagados no começo de cada rodada.
- A comparação só é justa com a mesma máquina dos dois lados: console NTSC fixo (no automático o Mesen escolhe pelo nome
  do arquivo), controle nas duas portas, RAM zerada e tela inteira.
- Os botões trocam no mesmo instante dos dois lados, contando o ciclo ou dois que a escrita em $4016 leva para chegar ao
  controle. Cinco hacks do Lode Runner leem o controle sem parar, e com a troca uma instrução fora do lugar eles seguiam
  outro caminho segundos depois.
- O resultado do Mesen fica guardado. A primeira rodada da coleção leva uns 9 minutos (26 com 5.400 quadros), e repetir
  depois de mexer no núcleo, no máximo um.
- Quadro com até 8 linhas diferentes conta como "quase igual" e aparece no resumo. Não é ruído: cada um tem uma causa.
Resultado em 14/12, com `--frames 5400` (90 segundos, dois terços deles com botões sorteados): 130 jogos iguais em todos
os quadros, 77 quase iguais (em quatro deles, um dos quadros chega um antes ou um depois) e 8 diferentes.
Diferenças conhecidas, que ficam como estão:
- **Sprites de sobra na linha 0.** A PPU busca sprites na linha de pré-render com o que restou da memória interna, e o
  Mesen os mostra: um pixel no canto com o sprite 63 parado no alto da tela (Pac-Man, Galaga), ou até 8 pixels no
  primeiro quadro depois de ligar a tela. Numa TV isso fica fora da área visível. Aqui a imagem tem as 240 linhas, e
  seria um ponto piscando no canto.
- **A linha em que o jogo liga ou desliga a tela no meio do quadro** (Addams Family, Terminator 2, Super Pitfall): é a
  exceção da ADR-017.
- **8 bytes da lista de sprites copiados por cima de outros 8** quando a tela é desligada no meio da linha (RoboCop,
  Mega Man 2, Gradius, Felix the Cat, Monster in My Pocket), **ou o endereço de $2003 parado no meio da contagem** (TMNT,
  Full Quiet, Rolling Thunder). São defeitos do chip que o Mesen imita, e um pedaço de sprite sai diferente por um ou dois
  quadros: são 6 dos 8 jogos diferentes, com no máximo 5 quadros em 5.400.
- **Os primeiros quadros depois de ligar** em cinco jogos (The Immortal, Shadowgate, Star Voyager e outros).
  Provavelmente é o que há na memória ao ligar; não foi conferido.
- **Duas ROMs que o Mesen não roda como elas são.** Dragon Ball - Shen Long foi adaptada de outro chip e usa os
  registradores de duas placas do mapper 34 ao mesmo tempo. O Mesen aceita uma de cada vez, e aqui, como no FCEUX,
  valem as duas: foi conferida só no olho. Dragon Ball Z - Kyoushuu diz mapper 16 no cabeçalho e é da placa 159. Numa
  cópia com o cabeçalho corrigido, os 1.800 quadros saem iguais.
Consequências: diferença nova é bug até que se ache a causa no código do Mesen.

## ADR-019: Velocidade se prova na placa, jogo por jogo
Status: aceita (14/12/2026)
Contexto: "60 quadros por segundo nos jogos medidos" não responde se a biblioteca inteira roda. A bancada conta
instruções, e não vê espera de memória nem disputa entre os núcleos.
Decisão: `cargo xtask board` pede pela serial que a placa jogue todos os jogos do cartão com o roteiro de
`nes_core::trial`, sem esperar o vídeo. Um jogo passa se:
- todo quadro, com leitura dos controles, emulação e cópia da tela, cabe em 16,67 ms. A média não serve: um quadro só
  acima já é um tranco;
- a imagem dos 1.800 quadros é igual à do mesmo jogo rodando no PC;
- o segundo núcleo não deixa nenhuma linha de vídeo atrasar.
O roteiro são 30 segundos, e quase só o começo de cada jogo. Com `--minutes 2` cada um segue por mais 2 minutos com um
jogador sorteado, sempre o mesmo: anda, pula e atira, e passa das telas de "aperte Start". O mesmo jogador serve para as
outras provas, com `cargo xtask identity 9000` e `cargo xtask mesen Mesen.exe --frames 5400`.
Consequências: cada mudança de velocidade fecha com a varredura dos 215 jogos, que leva cerca de 45 minutos. Os números
estão em `docs/optimization-plan.md`.

## ADR-020: O segundo núcleo desenha as linhas do NES
Status: aceita (13/12/2026)
Contexto: o desenho dos pixels é mais de um quinto do trabalho de um quadro (no Castlevania, 0,39 de 1,77 milhão de
instruções), e o núcleo 1 passava a maior parte do tempo esperando a próxima linha de vídeo.
Decisão: a PPU separa o que o jogo pode perceber do que só aparece na tela. Numa linha em que o processador não mexe no
meio, ela calcula direto as flags (sprite 0, sprites demais), o endereço e as subidas de A12, anota o que o desenho
precisa (`line::Line`) e põe numa fila. Quem tira da fila é o núcleo 1, entre uma linha de vídeo e outra, ou a própria
PPU quando não há outro núcleo, como no PC.
Consequências:
- antes de escrever nas tabelas de nomes, na CHR-RAM ou na paleta, e antes de ler a imagem, a fila tem que estar vazia
  (`Ppu::settle`). Quem acrescentar algo que o desenho lê precisa respeitar isso;
- a linha em que o processador mexe no meio é desenhada ponto a ponto pelo núcleo 0;
- os dois núcleos só dividem a fila e as memórias que o desenho lê. O vídeo continua com prioridade: em toda a
  coleção, nenhuma linha atrasou;
- a pilha do núcleo 1 são os bancos SRAM4 e SRAM5, 8 KB fora da RAM principal, que antes ficavam sem uso. Uma tabela
  grande montada nela já impediu a placa de ligar. As duas pilhas têm limite (MSPLIM): passar dele vira falha na hora,
  em vez de memória estragada em silêncio. O log do jogo mostra o que sobra, cerca de 12 KB no núcleo 0 e 4 KB no
  núcleo 1.

## ADR-021: A PPU fica para trás enquanto ninguém percebe
Status: aceita (14/12/2026); estende a ADR-015
Contexto: com a média resolvida, sobraram quadros isolados acima do prazo, quase todos com a tela desligada: um jogo
que monta a tela, ou que espera o console esquentar, acessa os registradores da PPU até milhares de vezes num quadro.
Cada acesso punha a PPU em dia, a cerca de 600 instruções por vez.
Decisão: fora do desenho (no vblank, ou com a renderização desligada) o acesso a $2000-$2007 é feito com a PPU
atrasada, se nada do que ela ainda tem por fazer depende dele. `Board::late_plan` diz até que ciclo isso vale, e
`Ppu::late_write` e `Ppu::late_read` recusam os casos que mudariam algo: a linha de NMI, ligar a tela, os tons de
cinza, `v` entrando na paleta com a tela à mostra, A12 num cartucho que conta as subidas dele, as travas do MMC2. Do
mesmo tipo:
- laço que espera uma flag de $2002 pula direto para o ponto em que ela ainda pode mudar (`Ppu::status_room`), e o que
  espera um som acabar em $4015, para o próximo evento da APU;
- troca de banco de programa não para a PPU (`Mapper::prg_only`);
- a IRQ do MMC3 e do MMC5 é prevista pela linha em que cai, em vez de contada linha a linha;
- sprite escrito byte a byte por $2004 atualiza só as linhas dele no índice, em vez de refazer tudo.
Consequências: o console de referência (`Nes<true>`) não tem atalho nenhum, e `nes-core/tests/vram.rs` roda programas
sorteados nos dois. Registrador ou cartucho novo que mude esses casos tem que entrar na lista do que é recusado. Dos 29
defeitos postos de propósito nesses atalhos, os testes pegam os 25 que mudam o resultado; os outros 4 só mudam a
velocidade.

## ADR-022: A placa liga em 252 MHz, e o overclock de 336 MHz é escolha no menu
Status: aceita (14/12/2026)
Contexto: o chip é vendido para 150 MHz a 1,10 V. A escada medida nesta placa está em `docs/optimization-plan.md`: a
1,30 V ele passou em tudo até 366 MHz e falhou em 372.
Decisão:
- O overclock é de 336 MHz a 1,30 V. Ele também passou a 1,25 V, então sobram 50 mV de um lado e 30 MHz do outro. E
  336 é 7 vezes 48 MHz, o que dá divisor exato para o controle USB feito por PIO.
- 1,30 V é o máximo que o regulador aceita com a trava dele. A trava nunca é tirada.
- A placa sempre liga em 252 MHz. O overclock é pedido em Ajustes, reinicia a placa depois de um aviso e vale até ser
  desligado ou até a placa perder a energia. Se o monitor não aceitar o sinal, tirar da tomada resolve; se a placa
  travar, o watchdog a traz de volta em 252 MHz.
Mudança de 14/12/2026: o overclock passou a ser gravado no `CONFIG.INI`. A placa continua ligando em 252 MHz; depois
de ler o cartão ela reinicia sozinha em 336 MHz se o ajuste pedir. Select apertado ao ligar, ou a placa sem o cartão,
deixa em 252 MHz. Cancelar o aviso de reinício não grava nada.
Consequências: 252 MHz já bastam para os 215 jogos (ADR-019), e o overclock é folga. Ligar direto em 336 MHz é trocar
uma linha (`clock::choose`), depois que o monitor e o controle USB forem conferidos nele. A escada vale para esta
placa: outra pode aguentar menos, e o autoteste (`cargo xtask board --clock 1`) diz.

## ADR-023: O mesmo sinal de 640x480 em qualquer relógio
Status: aceita (14/12/2026), com a linha de 960 pontos no overclock pela ADR-024; substitui os modos de vídeo maiores que a ADR-016 previa para subir o relógio
Contexto: o vídeo solta um bit por ciclo do sistema, então o relógio de pixel é sempre um décimo dele. O plano era
trocar de modo de vídeo para subir o relógio, e cada modo novo é um que o monitor pode recusar.
Decisão: a imagem continua 640x480, com 525 linhas, 31,5 kHz e 60 Hz. O relógio a mais vira apagamento no fim da linha:
800 pontos por linha em 252 MHz e 1066 em 336 MHz (`video::line_words`).
Conferência sem monitor: `cargo xtask signal` amostra os oito pinos do HDMI a cada ciclo, com outra máquina do PIO,
decodifica o DVI no PC e confere as 525 linhas, os sincronismos e a imagem. Os dois relógios passaram.
Consequências: isso prova o que sai dos pinos, e não que um monitor aceite a linha mais longa. Por isso o overclock
começa desligado (ADR-022).

## ADR-024: O jogo em 4:3 ou com pixel perfeito, e scanlines sem trabalho a mais
Status: aceita (14/12/2026); substitui a proporção da ADR-016
Contexto: a placa só manda 640x480 (ADR-023), porque 720p não cabe nos pinos do HDMI: ampliação além disso é do
monitor. O pedido foi ter os jogos sempre em 4:3, com faixas pretas nas telas mais largas, pixel perfeito e scanlines.
Decisão:
- Por padrão a imagem do NES (256x240) enche o 4:3: cada ponto vale 2,5 na horizontal (larguras de 3 e 2 alternadas) e
  2 na vertical. O ajuste Monitor continua estreitando a imagem para os monitores que a esticam.
- Pixel perfeito: a largura do jogo é um múltiplo de 256, e toda coluna sai igual (`interface::video::pixel_width`):
  512 pontos com o Monitor em 4:3 ou 16:9. Em 21:9 só cabe com o overclock, que manda 960 pontos por linha em vez de
  640 (medido na placa: 960x480, ponto a 33,6 MHz, 31,5 kHz); sem ele o menu avisa ("pede overclock").
- Scanlines: as linhas ímpares da saída vêm de uma linha preta pronta, e o núcleo 1 não faz nada a mais. Valem para os
  menus também, e dá para trocar no menu de dentro do jogo.
Consequências:
- a proporção de 8:7 de uma TV saiu;
- as scanlines tiram metade do brilho, e num monitor que amplia as 480 linhas por um número quebrado elas saem com
  espessuras diferentes. Uma scanline mais clara pediria mais memória e mais trabalho do núcleo 1;
- as máscaras OSSC e PVM (MAP, item 14) saíram em 14/12; ficaram só as scanlines, reguláveis.
Conferência: `cargo xtask signal` grava o que sai nos pinos, e a largura, as colunas e as linhas pretas foram medidas
nele.
Mudança de 14/12/2026: com pixel perfeito e o Monitor em 4:3, a linha passa a levar 512 pontos de imagem (768 no
overclock) em vez de 640 (960), todos do jogo: cada coluna sai com 2 (3) pontos iguais, e o AVI InfoFrame declara 4:3
para o monitor esticar a linha. Assim o pixel perfeito e o 4:3 valem juntos. A borda e o pulso horizontal ficam onde
estavam, e o que sobra da linha vai para depois do pulso. A troca é feita com o vídeo ligado, no apagamento vertical
(`build_lines`). O menu do jogo sai na largura do jogo.
No mesmo dia a linha de 960 pontos do overclock saiu de uso: o monitor de teste mostra a imagem conforme os pontos
que conta, e a proporção mudava de um relógio para o outro. Agora são 640 pontos (512 com pixel perfeito) nos dois, e
no overclock o resto da linha de 1066 pontos é apagamento. Medido nos pinos com `cargo xtask signal`: 512x480 nos
dois relógios, e as linhas de vídeo atrasadas num jogo no overclock foram de 20201 (com 768 pontos) para 0. O
overclock passou a ser gravado no cartão: a placa liga no normal, lê os ajustes e reinicia nele (Select apertado ao
ligar pula isso).
Ainda no mesmo dia a linha de 512 pontos saiu: o monitor de teste ficou sem vídeo com ela. O sinal voltou a ser
sempre o 640x480 (VIC 1), com o pixel perfeito em 512 pontos dentro dele. A tentativa está no commit 1168633.
A linha de 960 pontos do overclock voltou logo depois: sem ela o pixel perfeito não cabe com o Monitor em 21:9.
Ligar o pixel perfeito onde ele só cabe nessa linha liga o overclock junto.

## ADR-025: O Super Nintendo divide a memória do chip com o NES, e só roda no overclock
Status: aceita (16/12/2026)
Contexto: o chip tem 520 KB de RAM. O núcleo de SNES precisa de uns 224 KB de dados e de 70 KB de código na RAM, porque
da flash ele não chega aos 60 quadros; o do NES usa 237 KB. Os dois juntos não cabem.
Decisão:
- Os dois núcleos usam a mesma área da RAM, um de cada vez. O código de cada um fica na flash e é copiado para lá quando um
  jogo do console abre (`board/memory.x`, `board/src/console.rs`). O que os dois chamam fora da área fica na flash.
- O SNES desenha por linha, com o segundo núcleo do chip ajudando, e o som é gerado em blocos.
- Quando o jogo se atrasa, um quadro roda sem ser desenhado, e nunca dois seguidos.
- O SNES só abre em 336 MHz. Em 252 MHz a placa oferece ligar o overclock.
- A ROM e os dados que não cabem no chip ficam na PSRAM. Sem ela o SNES não abre.
Consequências: cartuchos com chip extra (menos o SA-1, ADR-028) ficam de fora, com um aviso que diz o nome do chip. Uma
função nova que um console chame por engano no código do outro trava a placa, então o endereço de cada chamada é conferido no binário.
Conferência: a imagem dos quadros contra o Mesen2 no computador, e a da placa contra a do computador (`cargo xtask board`).

## ADR-026: O cartão da placa aparece como disco no computador
Status: aceita (16/12/2026)
Contexto: tirar o cartão da placa para cada jogo novo cansa, e a placa já está ligada na USB para gravar o firmware.
Decisão:
- A mesma USB leva a porta serial e um disco (`usb-core/src/disk.rs`, `board/src/disk.rs`).
- O cartão tem um dono por vez. A placa o toma para abrir um jogo, gravar um save ou os ajustes, e o disco some do
  computador até ela devolver. Ela não o toma no meio de uma gravação nem nos 2 segundos depois dela.
- Depois que o computador grava, a placa só relê a lista. Ejetar e voltar, como foi feito no começo, perdia o que o
  Windows ainda tinha para gravar.
- A memória do disco é a da PSRAM que os jogos de SNES usam, então durante um deles o disco fica fora.
Consequências: uns 600 KB por segundo, do SPI do cartão e da USB de 12 Mbit/s.

## ADR-027: O save fica ao lado da ROM, com o nome dela
Status: aceita (16/12/2026); substitui a pasta `saves/` do plano do cartão e os `.SAV` da pasta `PMISTER`
Contexto: os saves tinham o nome da soma da ROM, numa pasta à parte. Ninguém sabia qual era de qual jogo, nem conseguia
levar um save de outro emulador.
Decisão:
- `Jogo.nes` salva em `Jogo.sav`, na mesma pasta. A biblioteca do cartão não cria nomes longos, então a placa escreve as
  entradas da pasta ela mesma (`interface/src/longname.rs`, com o exemplo da especificação do FAT como teste).
- O nome curto do arquivo continua a soma da ROM. Assim a placa acha o save que ela criou mesmo se alguém trocar o nome
  da ROM na mesma pasta.
- O save antigo muda de lugar quando o jogo abre, sem copiar os dados: só a entrada dele troca de pasta.
- Gravar por cima não muda o tamanho do arquivo, e desligar no meio não o deixa vazio.
- A RAM do cartucho é conferida em pedaços de 4 KB, um por quadro (`interface/src/battery.rs`). Sozinha, a placa só grava o
  pedaço que mudou e está parado há 3 segundos, porque os jogos com SA-1 usam o resto dessa RAM como memória de trabalho.
  Num pedaço que não para de mudar a espera dobra a cada gravação, até 24 segundos: gravar no meio do jogo atrasa linhas
  de vídeo. Abrir o menu do jogo grava tudo o que mudou. Um save novo com mais de 32 KB é criado inteiro ao abrir o jogo.
- Um save que não dá para ler, ou de outro tamanho, nunca é sobrescrito.

## ADR-028: O SA-1 usa a mesma CPU do SNES e dorme enquanto espera
Status: aceita (16/12/2026)
Contexto: o SA-1 é um segundo 65816, a 10,7 MHz, dentro do cartucho. Emular cada instrução dele não cabe no quadro: o Super
Mario Kart levava 29 ms. Medido no Mesen em cinco jogos, quase tudo o que ele executa é um laço à espera de uma mensagem do
SNES.
Decisão:
- O chip roda com o mesmo código da CPU do SNES, trocando o mapa de memória e o relógio (`snes-core/src/sa1.rs`). Uma
  segunda cópia desse código não caberia na RAM da placa.
- O SNES roda na frente, e o chip o alcança uma vez por linha e quando os dois se falam. Depois de escrever na RAM rápida
  do chip, a próxima leitura do SNES espera o chip chegar até ali: o Super Mario RPG manda um pedido e lê em seguida se o
  chip está ocupado, e sem isso copiava um mapa antes de ele ficar pronto (lixo no topo da tela). Fora desse caso, uma
  leitura aceita o chip até 600 pulsos atrás, o que corta dois terços das trocas entre os dois nas cenas pesadas.
- Num laço que só lê a RAM rápida do chip (2 KB), ele dorme até alguém escrever ali.
- O mapa do chip (8 KB) e a RAM do cartucho ficam na PSRAM, e a RAM rápida fica no chip da placa. Do código, só o laço
  principal do SA-1 roda da RAM; os registradores dele rodam da flash.
Consequências: a área dos consoles cresceu 4 KB, tirados da pilha do núcleo 0. A disputa de memória entre os dois
processadores não é imitada, então alguns trechos andam uns quadros à frente do Mesen. Faltam as proteções de escrita e o
contador linear do chip.
Conferência: sem apertar nada, Mega Man X e Super Mario Kart saem iguais ao Mesen em 1.800 quadros. As cenas de abertura
do Super Mario RPG, depois de criar o jogo, saem sem o lixo que o Mesen também não mostra. Na placa, a imagem dos
cinco jogos é igual à do computador (tempos em [`docs/performance-and-snes.md`](../docs/performance-and-snes.md)).

## ADR-029: O menu do jogo é desenhado sobre o próprio quadro do console
Status: aceita (16/12/2026)
Contexto: o menu dentro do jogo mostrava uma cópia do quadro reduzida à paleta das telas do frontend, e o SNES perdia cores.
Decisão:
- O quadro parado sai como o jogo o fez, com as mesmas cores e os mesmos pontos, pelo caminho de vídeo do console. O menu
  vai por cima (`Canvas::overlay`). No SNES ele é desenhado na PSRAM, porque a memória das telas está com o jogo.
- Vale para todo console, também os que vierem. Só as scanlines escolhidas mudam a imagem, na tela toda.
Consequências: o painel do menu do jogo cabe nas 256 colunas, mais estreito que o das outras telas.
