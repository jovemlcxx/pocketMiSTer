# Outros consoles: plano e estado (16/12/2026)

O NES e o Super Nintendo rodam na placa. O SNES abre os jogos sem chip extra no cartucho e os de SA-1, e pede o overclock. As medidas
estão em [`performance-and-snes.md`](performance-and-snes.md), e o que foi decidido, na ADR-025 de
[`rust/DECISIONS.md`](../rust/DECISIONS.md).

## Referência: Mesen2 para todos

Os núcleos são escritos em Rust para este projeto, e o Mesen é a referência: é nele que se confere como o console se
comporta. Foi assim no NES, e o Mesen2 emula também SNES, Game Boy / Game Boy Color, GBA, PC Engine, Master System / Game Gear e
WonderSwan. Decisão: todo console novo segue o Mesen2 como referência de comportamento (ADR-010 em
`rust/DECISIONS.md`).

| Console (Mesen2) | Nesta placa | Prioridade |
|---|---|---|
| NES | feito | já feito |
| SNES | feito, e dos chips extras só o SA-1; pula um quadro quando se atrasa | já feito |
| Game Boy / Game Boy Color | cabe (~2-3 M instruções por quadro) | 2 |
| Master System / Game Gear | cabe (~2,2-3,3 M) | 2 |
| WonderSwan / Color | cabe: V30MZ a 3,07 MHz, 224x144 a 75 Hz, estimativa ~2-3 M | 3 |
| PC Engine | no limite (~5 M): overclock ou os dois núcleos | 3 |
| GBA | não cabe: memória (EWRAM + VRAM) e ROMs de 16-32 MB | fora |

Fora do Mesen2: Atari 2600 (cabe, sem pressa), Mega Drive (pesado) e PICO-8 (precisa de um interpretador Lua
`no_std` em Rust).

## Método do NES

1. **Versão exata**, ponto a ponto e ciclo a ciclo, conferida contra o Mesen2, em Rust `no_std`, rodando no PC. É ela que passa
   nos testes de precisão.
2. **Medição na bancada do M33** (`m33-bench`), antes de otimizar: número real no lugar da estimativa.
3. **Versão rápida para a placa** (vídeo por linha, eventos previstos), comparada sempre com a referência. No NES
   ficou idêntica pixel a pixel.

O SNES foi por um caminho mais curto, contado abaixo. Os próximos consoles, menores, podem seguir o do NES.

## SNES: unidades

O crate é o `rust/snes-core` (`no_std`), ao lado do `nes-core`. Na execução o caminho encurtou: em vez de uma referência
ponto a ponto e depois uma versão rápida, o núcleo já nasceu por linha, e a referência é o próprio Mesen2, com a imagem
comparada no computador (`cargo xtask snes`). A tabela é o plano original: o `snes_run` e as ROMs de teste citados nela não
foram feitos.

| # | Unidade | Onde consultar no Mesen2 | Prova planejada |
|---|---|---|---|
| S1 | CPU 65816 | `Core/SNES/SnesCpu*` | SingleStepTests do 65816 (cada opcode, ciclo a ciclo, modos 8/16 bits e emulação) |
| S2 | SPC700 e DSP de som | `Core/SNES/Spc*`, `SnesDsp*` | SingleStepTests do SPC700; som comparado com o Mesen2 em arquivos `.spc` |
| S3 | PPU de referência, ponto a ponto | `Core/SNES/SnesPpu*` | ROMs de teste de PPU; quadros comparados com capturas do Mesen2 |
| S4 | Barramento, DMA/HDMA, LoROM/HiROM, controles | `Core/SNES/SnesMemoryManager*`, `SnesDmaController*`, `BaseCartridge*` | os 8 jogos sem chip extra rodando no PC (`snes_run`, como o `nes_run`) |
| S5 | Medição no M33 | nenhuma | `m33-bench` com o núcleo SNES: confirma ou corrige a estimativa de 8-11 M instruções por quadro |
| S6 | PPU rápida por linha e pulo de quadros | nenhuma | comparação com a S3, lista do que difere |
| S7 | Na placa | nenhuma | ROM na PSRAM (cache de 16 KB do XIP), som, menu do frontend lendo `snes/` |

Todas as unidades foram feitas até 16/12/2026, com a S3 e a S6 numa só.

Dos chips extras, o SA-1 já funciona: é um segundo 65816 a 10,7 MHz, que passa a maior parte do tempo esperando. SuperFX,
DSP, Cx4, S-DD1 e SPC7110 ainda não. O SuperFX, um RISC de 10,7 a 21 MHz, não foi medido.

Jogos de teste (cabeçalhos já lidos, ver `performance-and-snes.md`): Desolate, Tetris Attack, Gundam W - Endless
Duel, A Link to the Past, Vampire's Kiss, Final Fight 3, Super Castlevania IV, Chrono Trigger. Para o
SA-1: Super Mario RPG, Kirby Super Star e as versões convertidas de Super Mario World, Mega Man X e Super Mario Kart.

## O que aprendemos com os riscos do plano

- **PSRAM.** Os projetos que já rodam SNES na RP2350 (pico-snesPlus, frank-snes) dizem que a PSRAM, não o relógio, é o
  gargalo. Aqui a ROM fica nela, e o código do núcleo roda da RAM do chip. Assim coube, com o overclock.
- **Núcleo 1 ocupado com o vídeo.** O HDMI da placa está nos GPIO 32-39, fora do HSTX, e o núcleo 1 monta os símbolos
  TMDS. Ainda sobra tempo nele para ajudar a desenhar as linhas do jogo, no NES (ADR-020) e no SNES (ADR-025).
- **Precisão custa caro.** O SNES da placa desenha por linha, e não ponto a ponto. Um efeito que muda a imagem no meio da
  linha pode sair diferente do Mesen2.
