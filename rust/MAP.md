# Mapa da migração para Rust

Objetivo: o projeto inteiro em Rust (ver ADR-001). A migração terminou em 21/11/2026, com o mesmo comportamento do C
bit a bit (ADR-003), e o C saiu do repositório. Desde 14/12/2026 a referência é o Mesen, na coleção inteira (ADR-018).
Decisões: [DECISIONS.md](DECISIONS.md). Termos: [GLOSSARY.md](GLOSSARY.md).

As linhas da tabela contam como cada unidade foi feita e provada na época. O estado de hoje vem logo abaixo dela.

## Unidades

| # | Unidade | Origem em C | Estado |
|---|---|---|---|
| 1 | `nes_run` (`rust/app`) | `firmware/host/nes_run.c` | feita (21/11): começou como porta de entrada com fallback para o C; agora é só Rust, sem fallback. Replay do binário Rust: 66/66 |
| 2 | CPU 6502 (`rust/nes-core/src/cpu.rs`) | `firmware/src/nes/cpu6502*.h` | feita (21/11): nestest 8991/8991; diferencial contra o C igual acesso por acesso (8 sementes x 200 mil instruções, 256 opcodes, IRQ/NMI); `no_std` compila para o M33. ligado ao `nes_run` na unidade 5 |
| 3 | PPU, referência e rápida (`rust/nes-core/src/ppu.rs`) | `firmware/src/nes/ppu.*` | feita (21/11): diferencial contra o C igual operação por operação (8 sementes x 30 mil operações: registradores, bancos, espelhamento, `step` e `run` misturados, previsão de eventos; CHR-ROM e CHR-RAM, com e sem A12) e hash de imagem/VRAM/CHR; 3 mutações pegas. Ponteiros viraram deslocamentos e o callback do A12 virou contador (`take_a12_rises`) |
| 4 | Mappers 0, 1, 2, 3, 4, 24, 26, 69 (`rust/nes-core/src/mapper.rs`) | `firmware/src/nes/mapper.*` | feita (21/11): diferencial contra o C igual operação por operação (192 combinações de mapper, CHR-ROM/RAM 8 e 32 KB, PRG 128/256 KB, espelhamento e quatro telas; 20 mil escritas, subidas de A12 e ciclos cada); 4 mutações pegas. As páginas de $6000-$FFFF ficam no mapper (`prg`, `wram`); a linha de IRQ do CPU é `irq_flag` |
| 5 | Sistema (`rust/nes-core/src/nes.rs`: barramento, relógio-mestre, DMA, controles) | `firmware/src/nes/nes.*` | feita (21/11): `rust-anything app replay --build rust/target/release/nes_run.exe .` dá 66/66 (8 jogos x 1500 quadros com hash de imagem, RAM e ciclos; 57 ROMs de teste). Modo referência é `Nes<true>` |
| 6 | `nestest_check` (`cargo xtask nestest`) | `firmware/host/nestest_check.c` | feita (21/11): 8991/8991 com o sistema inteiro |
| 7 | Testes (`cargo xtask blargg`, `cargo xtask identity`, `cargo test`) | `firmware/*.sh`, `firmware/tests/` | feita (21/11): blargg 35 passam / 21 falham (as 21 são de APU), igual ao C; identidade 10/10, em paralelo no mesmo processo. ROMs de teste do repo em `rust/nes-core/tests/roms` |
| 8 | Ferramentas: `cargo xtask clip`, `m33-bench` + `bench-m33-fw` | `firmware/tools/`, `firmware/bench/` | feita (21/11): a bancada em Rust reproduz o Python no ELF do C (3,98 M, 40,8 mil leituras de PSRAM). Núcleo Rust no M33: Probotector II 3,95 M (C 3,98 M), Castlevania III 4,41 M (C 4,74 M); ADR-005 cumprido. `.text` 118 KB |
| 9 | Gerador dos esquemas (`cargo xtask schematic`) | `hardware/gerar_esquema.py` | feita (21/11): SVG de ligação byte a byte igual ao do Python; o da placa igual fora os bytes da foto embutida (outro codificador JPEG) |
| 10 | APU (`rust/nes-core/src/apu.rs`, base Mesen) | stash "APU em C pela metade" | feita (21/11): blargg 51/56 (apu_test 8/8, apu_reset 6/6, ppu_open_bus); os 5 que faltavam (dmc_dma_during_read4) passaram em 13/12: eles escrevem o veredito na tela, e o placar não a lia. Som em `--wav` e nos clipes; VRC6 e 5B (sem envelope/ruído); IRQ do VRC6/FME-7 prevista; open bus da PPU com decaimento; save de bateria (`--sav`). APU preguiçosa igual à execução ciclo a ciclo em 21 ROMs. M33 com APU: Probotector II 4,51 M, Castlevania III 4,23 M |
| 11 | Firmware da RP2350 (`rust/board`, rp235x-hal) | não existe ainda | **testada na placa em 30/11** (Waveshare RP2350-PiZero; a PSRAM foi soldada e reconhecida no mesmo dia): DVI 640x480 pelo PIO0 nos GPIO 32-39 (núcleo 1, símbolos TMDS balanceados, DMA em revezamento); o frontend do `interface` (ADR-016, desde 03/12) com os jogos do cartão SD (`sd.rs`, ADR-012: pasta `nes/` e raiz, os 256 primeiros) ou, sem cartão, do pacote na flash (`cargo xtask pack`, gravado a 8 MB); um controle USB na porta PIO-USB (`usbh.rs` e `rust/usb-core`, ADR-013), testado com um 8BitDo SN30 no modo Xbox 360; porta serial pela USB com log, botões de teste e reinício em BOOTSEL (`serial.rs`); Select+Start abre o menu do jogo (continuar, reset, voltar ao menu). Os dois controles SNES (`pads.rs`) seguem sem teste: a placa ainda não tem os conectores. Jogos do cartão abertos na PSRAM de 8 MB (`psram.rs`, CS no GPIO 47; teste dos 8 MB com 0 erros) e emulação e vídeo rodando da RAM (ADR-014). Gravação sem picotool: `cargo xtask uf2`. Núcleo mais barato em 01/12 (ADR-015): 59-60 quadros/s medidos na placa em 8 Eyes, 1943, Akumajou Densetsu, Abadox, DragonStrike, Lolo 3, Battle City e Circus Charlie, com 10 a 14 ms de emulação por quadro (em 30/11 o 8 Eyes levava 23 a 30). O que mudou depois está na seção "Estado em 14/12/2026" |

## Pedidos para depois da migração (21/11)

Pedidos anotados; entram depois do firmware da RP2350 (unidade 11).

| # | Pedido | Notas |
|---|---|---|
| 12 | Frontend no estilo do menu do MiSTer FPGA | lista de jogos do cartão SD, navegação pelo controle; visual próprio inspirado no do MiSTer (sem copiar arte ou marca). Na placa desde 03/12 (ADR-016) |
| 13 | Menu dentro do jogo | abrir com uma combinação de botões: voltar ao menu, reset, salvar/carregar estado, regular as scanlines. Na placa desde 03/12 com Select+Start: continuar, reset e voltar ao menu, e desde 14/12 as scanlines; faltam os estados |
| 14 | Scanlines | de 0% a 100%. As máscaras OSSC e PVM saíram em 14/12 |
| 15 | Outros consoles seguindo o Mesen2 (ADR-010), começando pelo SNES quando a placa chegar | o SNES roda na placa desde 16/12 (ADR-025); unidades e ordem dos consoles em [`docs/consoles-roadmap.md`](../docs/consoles-roadmap.md); viabilidade medida em `docs/performance-and-snes.md` |

## Estado em 16/12/2026

| Parte | Como está | Como se confere |
|---|---|---|
| Processador | nestest 8991 de 8991 | `cargo xtask nestest` |
| ROMs de teste | 130 de 130, em 29 pastas do nes-test-roms | `cargo xtask blargg` |
| Rápido contra a referência | 217 de 217 (215 jogos e 2 ROMs de teste, 9.000 quadros: imagem, RAM, som e ciclos) | `cargo xtask identity 9000` |
| Contra o Mesen | em 90 segundos de jogo, 130 iguais em todos os quadros, 77 quase iguais, 8 com a causa da diferença declarada (ADR-018) | `cargo xtask mesen Mesen.exe --frames 5400` |
| Cartuchos | mappers 0 a 5, 7, 9 a 11, 16, 19, 23 a 26, 33, 34, 64, 69, 91, 111, 118 e 159; trainer, quatro telas e cabeçalho antigo com lixo | os limites de cada um estão nos comentários `shortcut:` de `mapper.rs` |
| Velocidade na placa | 215 de 215 jogos com todo quadro dentro de 16,67 ms a 252 MHz; mediana de 5,81 ms por quadro, pior quadro da coleção 15,34 ms | `cargo xtask board` |
| Super Nintendo | 27 de 37 jogos abrem (os outros usam chip extra); na placa, imagem igual à do computador e 8 com todo quadro no prazo (ADR-025) | `cargo xtask board --games 216-252 --roms pasta` |
| Vídeo | 640x480 a 60 Hz em 252 MHz e 960x480 em 336 MHz (ADR-023), com o jogo em 4:3 ou com pixel perfeito e scanlines (ADR-024); o segundo núcleo desenha as linhas do NES (ADR-020) | `cargo xtask signal`, no menu ou no meio de um jogo |
| Relógio | liga em 252 MHz; 336 MHz por escolha no menu (ADR-022), com três jogos pesados no prazo por 2 min 30 s cada | `cargo xtask board --clock 1 --minutes 2` |
| Firmware | `console.rs` (o console que está na memória), `disk.rs` (o cartão como disco no computador), `clock.rs` (relógio e tensão), `video.rs` (DVI e o desenho das linhas no segundo núcleo), `sd.rs`, `psram.rs`, `usbh.rs`, `pads.rs`, `serial.rs`, `selftest.rs` (autoteste), `probe.rs` (lê os pinos do HDMI) e `crash.rs` (onde parou). Se o laço principal fica 8 s sem responder, o watchdog reinicia a placa | o log do boot, pela porta serial |

Feito em 14/12/2026: som pelo HDMI nos dois relógios (ilhas de dados, 44,1 kHz), sons de navegação no menu, ajustes,
favoritos, recentes e saves de bateria no cartão, e os conectores de controle de Super Nintendo. O controle 1 foi
testado com um receptor 8BitDo SN30 2.4G; os pinos estão em [`hardware/README.md`](../hardware/README.md), tirados do
esquema da Waveshare (o header não segue a numeração do Raspberry Pi em todos os pinos).

Feito em 16/12/2026: o Super Nintendo, o cartão como disco no computador (ADR-026) e os saves ao lado das ROMs (ADR-027).

Falta na placa: os chips extras do SNES, subpastas, estados (save states), testar o controle 2 com um controle de verdade, e conferir com gente
o monitor e o controle USB em 336 MHz.

Escopo do cartão SD, do backend e do caminho até a tela: [`docs/frontend-and-sd.md`](../docs/frontend-and-sd.md)
(pastas `nes/`, `snes/`, `pico8/` na raiz, com o save ao lado de cada ROM).

Opções do frontend (22/11): 9 esquemas de cores (`interface::theme::SCHEMES`: mister, light, famicom, super, gameboy,
amber, phosphor, ocean, mono), todos com contraste de 4,5:1 ou mais conferido em teste; fundos como arquivos `.fnd`
no cartão (`pocketmister/backgrounds/`; `cargo xtask backgrounds` grava os 6 gerados, `cargo xtask background` converte
uma imagem); tela de Ajustes. Nomes do código, arquivos, pastas do cartão, chaves do `config.ini` e subcomandos em
inglês; comentários e documentação em português.

Frontend (22/11): crate `rust/interface` (sem hardware: catálogo do SD, navegação, telas no estilo do OSD do MiSTer
em 320x240, modos de vídeo) e `cargo xtask simulate`, que desenha as telas em PNG em cada modo (`demo/simulation/`).
Modos do simulador: 640x480 (4:3, 252 MHz), 800x480 (5:3, 309 MHz), 848x480 (16:9, 337 MHz), 800x600 (4:3, 400 MHz); o
aplicativo 4:3 sempre no centro com escala inteira e bordas pretas. Na placa (03/12, ADR-016) o frontend roda só em
640x480, e o ajuste Monitor estreita a imagem para monitores que esticam o sinal. Desde 14/12 o relógio sobe sem trocar
de modo (ADR-023); os outros modos só voltam à conta se alguém quiser colunas iguais em 16:9 ou 21:9.

## Notas

- Otimizações de 13 e 14/12 (ADR-020 e ADR-021): a linha que o jogo não mexe no meio sai de uma vez e o desenho dela vai
  para uma fila (`line.rs`), que o segundo núcleo esvazia; a interrupção do MMC3 e do MMC5 é prevista (`irq_need`);
  esperas em $2002 e $4015 contadas de uma vez; troca de banco de programa sem parar a PPU (`prg_only`); registradores
  da PPU fora do desenho sem pô-la em dia (`late_plan`). A tabela do ganho de cada uma está em
  `docs/optimization-plan.md`.
- Otimizações de 01/12 (ADR-015), que levaram os jogos da bancada de 4,2-5,5 M para 1,9-2,5 M instruções por
  quadro com as mesmas provas (e mais a comparação de áudio e tela com o núcleo anterior em 13 jogos): ciclo do
  barramento só com o acesso enquanto nada pode acontecer (`Cpu::due`, `Board::plan`), relógio-mestre refeito só
  nos ciclos completos, fundo por tabela de cores (`bg_run`), sprites por cima do fundo pronto, pontos avulsos
  (`fast_dots`), leitura de $2002 com pontos adiados (`run_for_status`), sprites por linha (`spr_rows`), canais
  de som em lote. `m33-bench --lines` mostra onde as instruções vão, por função embutida e por linha.
- Otimizações que levaram o núcleo de 5,88 M para 3,95 M instruções por quadro sem mudar nada do comportamento
  (replay, identidade e diferenciais iguais): `repr(C)` com o CPU e os campos de todo ciclo primeiro; tabelas de
  páginas `&[u8; 0x800]`/`&[u8; 0x400]` para PRG e CHR-ROM (sem checagem de limite, como os ponteiros do C);
  caminho quente do barramento só com RAM e PRG; linha de IRQ copiada só quando o mapper muda; registradores de
  deslocamento da PPU em variáveis no laço de blocos; limpeza só dos blocos usados da linha de sprites.
- `m33-bench` compila o Unicorn (C) pelo crate `unicorn-engine`: precisa do CMake e do Ninja do Visual Studio
  Build Tools no PATH (`.../Common7/IDE/CommonExtensions/Microsoft/CMake/{CMake/bin,Ninja}`). Por isso ele não
  está nos `default-members`: `cargo build -p m33-bench --release`.

## Perguntas em aberto

- A placa pode ligar direto em 336 MHz? Depende de o monitor e o controle USB passarem nele (ADR-022).
- Os comandos dentro dos jogos: em 30/11 eles não respondiam, e o log mostrava os botões chegando. Em
  14/12 os botões mandados pela serial abriram, jogaram e pausaram o Castlevania e o Full Quiet na placa. Falta repetir
  com o controle USB.
