# Guia de uso

Como navegar nos menus, o que faz cada ajuste e onde ficam os seus dados. Para montar o aparelho, veja o
[guia de montagem](build-guide.md).

## Botões nos menus

| Botão | Na tela inicial | Na lista de jogos | Em Ajustes |
|---|---|---|---|
| Cima / Baixo | muda de item | muda de jogo | muda de item |
| Esquerda / Direita | | volta ou avança uma página | troca o valor, com efeito na hora |
| A ou Start | entra | abre o jogo | |
| B | | volta | volta |
| Y | | marca ou desmarca favorito | |
| L / R | | pula para a letra anterior ou seguinte | |
| Select | abre Ajustes | abre Ajustes | volta |

Segurar uma seta repete o movimento. Cada ação toca um som curto: um para mover, um para confirmar e um para voltar.

## Tela inicial

- **Sistemas:** hoje só o NES abre. Os outros aparecem como "em breve".
- **Favoritos:** os jogos que você marcou com Y.
- **Recentes:** os últimos 10 jogos abertos, o mais novo primeiro.
- **Ajustes.**

## Botões no jogo

O controle de Super Nintendo tem mais botões que o do NES. A correspondência é:

| Controle SNES | Botão do NES |
|---|---|
| A ou X | A |
| B ou Y | B |
| Select, Start e direcional | os mesmos |

O controle 1 é o jogador 1 e o controle 2 é o jogador 2.

## Menu do jogo

Durante o jogo, aperte **Select + Start** juntos.

| Opção | O que faz |
|---|---|
| Continuar | Volta ao jogo (B e Start também) |
| Reset | Reinicia o jogo, como o botão do console |
| Scanlines | A abre a regulagem sobre a imagem do jogo; esquerda e direita mudam o nível; A ou B fecham |
| Voltar ao menu | Fecha o jogo e volta para a lista |

Salvar e carregar estado ainda não existem.

## Ajustes

| Ajuste | O que faz |
|---|---|
| Cores | Esquema de cores do menu (9 opções) |
| Fundo | Imagem de fundo do menu |
| Idioma | Português ou inglês |
| Monitor | Formato da sua tela: 4:3, 16:9 ou 21:9. Serve para monitores que esticam a imagem: o jogo volta a 4:3, com faixas pretas dos lados |
| Pixel perfeito | Toda coluna do jogo sai com a mesma largura, sem borrão. Com o Monitor em 4:3, a placa manda uma linha de 512 pontos só com o jogo, e o monitor a estica até o 4:3. É um sinal fora do padrão: se o seu monitor não o aceitar ou não esticar, desligue o ajuste |
| Scanlines | De 0% a 100%: quanto as linhas ímpares escurecem, imitando uma TV de tubo |
| Overclock | Sobe o relógio da placa de 252 para 336 MHz. A placa reinicia para trocar, e o ajuste fica gravado no cartão |

### Sobre o overclock

Os 252 MHz bastam para os jogos testados. O overclock dá mais folga, mas passa bastante do que o fabricante do chip
garante, e cada placa aguenta um pouco diferente. A imagem tem a mesma largura e a mesma proporção nos dois relógios.

O ajuste fica gravado no cartão: com ele ligado, a placa liga em 252 MHz, lê o cartão e reinicia sozinha em 336 MHz.
Se a imagem sumir ou a placa travar no overclock, ligue a placa com o Select do controle 1 apertado (ou sem o
cartão): ela fica em 252 MHz, e aí dá para desligar o ajuste.

## Imagem e som

- A imagem sai em 640x480 a 60 Hz, com o jogo em 4:3 no centro.
- O som sai pelo próprio cabo HDMI, a 44,1 kHz. A TV ou o monitor precisa ter alto-falante ou saída de áudio.

## O cartão micro SD

O cartão precisa estar em FAT32.

| Onde | O que fica |
|---|---|
| `nes/` (ou a raiz) | Os seus jogos `.nes`. A placa lista os primeiros 256, em ordem alfabética |
| `PMISTER/CONFIG.INI` | Ajustes, favoritos e recentes, em texto simples |
| `PMISTER/*.SAV` | O save de cada jogo que tinha bateria no cartucho |

A placa cria a pasta `PMISTER` sozinha. Para fazer backup dos seus saves e ajustes, copie essa pasta.

O save é gravado quando você abre o menu do jogo e também sozinho, um instante depois que o jogo salva. Por
segurança, abra o menu do jogo (Select + Start) antes de desligar a placa.

A placa não tem relógio com bateria, então não guarda data nem hora.

## Controle USB (opcional)

Um controle USB pode ser ligado na porta **PIO-USB** com um adaptador OTG. Ele vale como controle 1.

- Testado: 8BitDo SN30 no modo de Xbox 360 (XInput).
- Controles USB comuns (HID) têm código pronto, mas ainda não foram testados.
- Aparelhos de baixa velocidade, como alguns teclados e controles antigos, não funcionam nessa porta.

### Faixas pretas dentro do jogo

Alguns jogos, como o Castlevania III, desenham eles mesmos uma faixa preta de 8 pontos em cada lado da imagem. Na
TV de tubo ela ficava escondida. Aqui a imagem sai inteira, então a faixa aparece e o jogo parece um pouco mais
estreito.

## Jogos compatíveis

Funcionam os cartuchos mais comuns do NES: NROM, MMC1 a MMC5, UxROM, CNROM, AxROM, VRC2, VRC4, VRC6, Namco 163,
FME-7 e alguns outros. Quando um jogo usa um cartucho ainda não suportado, a lista avisa em vez de abrir.

Os 215 jogos da coleção de teste do projeto abrem e rodam a 60 quadros por segundo.
