# Glossário

| Termo | Significado | Nome em Rust |
|---|---|---|
| Ciclo (de CPU) | um acesso ao barramento do 6502; 12 ticks do relógio-mestre | `Cpu::cycles` |
| Relógio-mestre | 12 ticks por ciclo de CPU, 4 por ponto da PPU (NTSC) | `Nes::master` |
| Ponto (dot) | uma unidade de tempo da PPU; 341 por linha, 262 linhas | `Ppu::dot` |
| Linha (scanline) | 0-239 visíveis, 240 pós, 241-260 vblank, 261 pré-render | `Ppu::scanline` |
| Página | 2 KB do barramento do CPU com ponteiro direto (RAM, PRG) | `Nes::rd_page` |
| Mapper | chip do cartucho que troca bancos de PRG/CHR | `mapper` |
| A12 | bit 12 do endereço da PPU; o MMC3 conta linhas pelas subidas dele | `Ppu::a12` |
| Sincronização preguiçosa | a PPU só anda quando algo depende dela | `ppu_sync` |
| Referência | a PPU ponto a ponto do NES, que diz se a rápida está certa | `Ppu::step` (o rápido é `Ppu::run`) |
| Barramento | o que o CPU enxerga; cada leitura ou escrita é um ciclo | trait `Bus` |
| Fila de linhas | linhas já calculadas e ainda não desenhadas; quem desenha é o segundo núcleo, ou a PPU no PC | `line::Line`, `Ppu::queue` |
| Acesso atrasado | registrador da PPU acessado sem pô-la em dia, porque nada do que falta depende dele | `Ppu::late_write`, `Board::late_plan` |
| Espera contada | laço que só lê e espera; as voltas iguais são somadas de uma vez | `Cpu::idle`, `Cpu::polled` |
| Roteiro | os botões apertados em cada quadro, iguais na placa, no PC e no Mesen; depois de 30 segundos são sorteados, sempre do mesmo jeito | `nes_core::trial` |
| Degrau | um relógio do sistema com a tensão que ele pede | `clock::Mode` |
| Pixel perfeito | toda coluna do jogo com a mesma largura na saída: 2 pontos, ou 3 na linha mais larga do overclock | `video::game_width` |
| Scanlines | uma linha a cada duas escurecida, de 0% a 100%, como numa TV de tubo | `Menu::scanlines` |
