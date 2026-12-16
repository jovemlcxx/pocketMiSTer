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

<img src="images/menu-home.png" width="480" alt="Tela inicial com NES, Super Nintendo, Favoritos e Recentes">

- **Sistemas:** os que já rodam. Hoje, NES e Super Nintendo.
- **Favoritos:** os jogos que você marcou com Y.
- **Recentes:** os últimos 10 jogos abertos, o mais novo primeiro.

Os ajustes abrem com o Select, em qualquer tela.

## Botões no jogo

Nos jogos de Super Nintendo cada botão é ele mesmo. Nos de NES, que tinha menos botões, a correspondência é:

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

<img src="images/menu-settings.png" width="480" alt="Tela de ajustes, com o idioma selecionado">

| Ajuste | O que faz |
|---|---|
| Cores | Esquema de cores do menu (9 opções) |
| Fundo | Imagem de fundo do menu |
| Idioma | Português ou inglês |
| Monitor | Formato da sua tela: 4:3, 16:9 ou 21:9. Serve para monitores que esticam a imagem: o jogo volta a 4:3, com faixas pretas dos lados |
| Pixel perfeito | Toda coluna do jogo sai com a mesma largura, sem borrão. A imagem pode ficar um pouco mais estreita ou mais larga que o 4:3 |
| Scanlines | De 0% a 100%: quanto as linhas ímpares escurecem, imitando uma TV de tubo |
| Overclock | Sobe o relógio da placa de 252 para 336 MHz. A placa reinicia para trocar, e o ajuste fica gravado no cartão |

Os 9 esquemas de cores:

<img src="images/menu-colors.png" width="700" alt="A lista de jogos nos nove esquemas de cores">

### Sobre o overclock

Os 252 MHz bastam para os jogos de NES testados. Os de Super Nintendo só abrem com o overclock. Ele dá mais folga e uma
linha de imagem com mais pontos (960x480), mas passa bastante do que o fabricante do chip garante, e cada placa aguenta um pouco diferente. Com o Monitor em 21:9 o
Pixel perfeito só cabe nessa linha larga: ligá-lo ali já liga o overclock e mostra o aviso de reinício.

O ajuste fica gravado no cartão: com ele ligado, a placa liga em 252 MHz, lê o cartão e reinicia sozinha em 336 MHz.
Se a imagem sumir ou a placa travar no overclock, ligue a placa com o Select do controle 1 apertado (ou sem o
cartão): ela fica em 252 MHz, e aí dá para desligar o ajuste.

## Imagem e som

- A imagem sai em 640x480 a 60 Hz (960x480 no overclock), com o jogo em 4:3 no centro.
- O som sai pelo próprio cabo HDMI, a 44,1 kHz. A TV ou o monitor precisa ter alto-falante ou saída de áudio.

## O cartão micro SD

O cartão precisa estar em FAT32. Separe os jogos por console:

| Onde | O que fica |
|---|---|
| `nes/` | Os jogos de NES (`.nes`) e os saves deles |
| `snes/` | Os jogos de Super Nintendo (`.sfc` e `.smc`) e os saves deles |
| `PMISTER/CONFIG.INI` | Ajustes, favoritos e recentes, em texto simples |

Cabem até 256 jogos de cada console na lista. Jogos soltos na raiz do cartão também aparecem, mas em pastas fica mais
fácil de achar. A placa cria a pasta `PMISTER` sozinha.

### Saves

Os jogos que tinham bateria no cartucho gravam o save ao lado da ROM, com o mesmo nome: `Jogo (USA).nes` grava em
`Jogo (USA).sav`. Para levar um save de outro emulador, ponha o arquivo ali com esse nome. Se você mudar a ROM de pasta,
leve o save junto.

Nas versões antigas os saves ficavam na pasta `PMISTER`. Na primeira vez que o jogo abre, a placa leva o save dele para o
lado da ROM.

O save é gravado quando você abre o menu do jogo e também sozinho, alguns segundos depois que o jogo salva. Por
segurança, abra o menu do jogo (Select + Start) antes de desligar a placa. Isso vale mais ainda nos jogos com SA-1, que
usam a memória do save para outras coisas enquanto rodam.

A placa não tem relógio com bateria, então não guarda data nem hora.

### O cartão no computador

Ligue a placa na USB do computador e o cartão aparece como um pendrive: dá para copiar jogos e saves sem tirar o cartão
da placa. A lista de jogos se atualiza sozinha depois da cópia. É mais lento que um leitor de cartão (cerca de 600 KB por
segundo), então para copiar a coleção inteira vale usar um leitor.

- Espere a cópia terminar, ou ejete o disco no computador, antes de desligar a placa.
- Enquanto a placa lê ou grava no cartão, e durante um jogo de Super Nintendo, o disco sai do computador. Ele volta
  depois.
- Se o computador está gravando e você abre um jogo, a placa avisa e espera.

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

Os 215 jogos de NES da coleção de teste do projeto abrem e rodam a 60 quadros por segundo.

### Super Nintendo

Os jogos de Super Nintendo precisam do overclock. Se ele está desligado, ao abrir um jogo a placa oferece ligar e
reinicia.

Rodam os jogos sem chip extra no cartucho, como Super Mario World, A Link to the Past, Chrono Trigger e Super Castlevania
IV, e os que usam o chip SA-1, como Super Mario RPG e Kirby Super Star. As versões de outros jogos convertidas por fãs para
SA-1 também abrem.

Os cartuchos com outros chips (SuperFX, DSP, Cx4, S-DD1) ainda não abrem, e a lista diz qual é o chip. Entram aí Yoshi's
Island e o Super Mario Kart original.

Os jogos medidos jogando ficam em 59 ou 60 quadros por segundo. Pode faltar um quadro, ou o som falhar por um instante, ao
abrir o jogo e em algumas trocas de tela.
