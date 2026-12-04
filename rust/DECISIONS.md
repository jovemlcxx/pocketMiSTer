# Decisões da migração para Rust

## ADR-001: Tudo em Rust
Status: aceita (21/11/2026)
Contexto: o usuário decidiu que o projeto inteiro passa a ser Rust.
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
Decisão original: parar para o ok do usuário depois de cada unidade.
Revisão: depois dos mappers o usuário pediu para seguir todas as unidades sem parar; só um bloqueio real
(decisão dele, hardware) interrompe.

## ADR-007: ROMs fora do repositório
Status: aceita (21/11/2026)
Contexto: os casos gravados usam ROMs comerciais (`roms/`) e de teste (`referencias/`), que não vão para o git.
Decisão: os casos guardam os caminhos absolutos desta máquina e só a saída gravada é versionada.
Consequências: o replay só roda numa máquina com as mesmas ROMs nos mesmos caminhos.

## ADR-008: Firmware com rp235x-hal, sem runtime assíncrono
Status: aceita (21/11/2026)
Contexto: a pergunta embassy-rp ou rp235x-hal ficou aberta; o usuário pediu para seguir sem parar.
Decisão: rp235x-hal. O vídeo DVI precisa de PIO e DMA com tempo exato e do registrador GPIOBASE do PIO (a placa
liga o HDMI nos GPIO 32-39, que só o PIO alcança); isso é programado direto nos registradores, e um executor
assíncrono não ajudaria. Núcleo 1 só para o vídeo, núcleo 0 para menu e emulação.
Consequências: o `unsafe` do firmware fica em `video.rs` (registradores, buffers compartilhados entre os núcleos) e
em `main.rs` (a flash mapeada do pacote e o console em `static`), cada um com `SAFETY`.

## ADR-009: Jogos da flash nesta versão
Status: aceita (21/11/2026)
Contexto: gravar ROM na flash durante a execução exige rodar da RAM com o XIP desligado e religá-lo pela rotina
salva pela ROM de boot da RP2350; carregar do cartão para a SRAM não cabe junto com o console, a tela e os buffers
de vídeo (512 KB).
Decisão: os jogos vão num pacote (`cargo xtask pack`) gravado pelo picotool a 8 MB da flash, junto com o
firmware; o emulador lê a ROM direto da flash mapeada. Cartão SD e PSRAM ficam para a próxima etapa.
Consequências: trocar a lista de jogos é gravar o pacote de novo pelo USB.

## ADR-010: Mesen2 como referência de todo console novo
Status: aceita (22/11/2026)
Contexto: o NES seguiu o Mesen. Os projetos de SNES que já existem na RP2350 usam o snes9x em C; o usuário confia
no Mesen2, que emula SNES, Game Boy/Color, GBA, PC Engine, Master System/Game Gear e WonderSwan.
Decisão: cada console novo é escrito em Rust seguindo o Mesen2 (GPL-3, compatível com a licença do projeto), com o
mesmo método do NES: referência fiel no PC, medição no M33, versão rápida comparada com a referência. Primeiro o
SNES, quando a placa chegar. Plano em `docs/consoles-roadmap.md`.
Consequências: nada de snes9x ou outro núcleo pronto; o SNES é o maior trabalho da lista e roda na placa como modo
experimental (pulo de quadros, sem SA-1 e SuperFX).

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
Contexto: o usuário quer testar com os jogos do cartão antes de soldar a PSRAM.
Decisão: `embedded-sdmmc` sobre o SPI1 programado direto nos registradores (a rp235x-hal 0.3 não tem os GPIO
30-47), a 400 kHz para iniciar e 21 MHz depois. O jogo escolhido é copiado para um buffer de 256 KB mais o
cabeçalho, na SRAM. Cabe porque o menu passou a desenhar na imagem do próprio console, sem uma tela só dele. Jogo
maior mostra "jogo grande demais sem PSRAM". O pacote da flash continua valendo quando não há cartão.
Consequências: sobram cerca de 25 KB de pilha (22 KB livres medidos com um jogo rodando). A lista tem os 64
primeiros `.nes` da pasta `nes/` e da raiz, na ordem do cartão; a árvore de `docs/frontend-and-sd.md` fica para
depois. Com a PSRAM o buffer sai da SRAM.

## ADR-013: Controle USB pelo PIO, porte do Pico-PIO-USB
Status: aceita (30/11/2026)
Contexto: o usuário precisa de um controle ligado direto na placa para testar, e ela tem uma segunda USB-C nos GPIO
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
Status: aceita (30/11/2026); substitui a ADR-012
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
