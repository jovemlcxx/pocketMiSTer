# Guia de montagem

Este guia leva você de uma placa nova até o primeiro jogo na tela. Ele foi escrito também para quem nunca montou nada:
os passos dizem o que fazer e como saber se deu certo.

Duas partes pedem mais paciência. A primeira é soldar o chip de memória (passo 2), que é pequeno. A segunda é preparar
o computador para gerar o firmware (passo 3), que usa o terminal. Não tenha pressa, e se puder faça com mais alguém.

Se faltar ferramenta ou computador, dá para pedir emprestado: o ferro de solda só é usado na montagem, e o computador
só para gravar a placa e copiar os jogos. Num grupo, basta uma pessoa gerar o firmware, porque o mesmo arquivo serve
para todas as placas.

## 1. O que você precisa

### Peças

| Peça | Para que serve | Observação |
|---|---|---|
| Waveshare RP2350-PiZero | É o videogame inteiro: processador, saída de vídeo, entrada de cartão | Já vem com 16 MB de flash |
| Chip PSRAM APS6404L-3SQR-SN (8 MB) | Memória onde o jogo aberto fica | Sem ele só abrem jogos de NES gravados na flash |
| Cartão micro SD | Guarda os jogos, os ajustes e os saves | Formatado em FAT32 |
| Adaptador ou cabo mini HDMI para HDMI | Liga a placa na TV ou no monitor | A placa tem saída **mini** HDMI |
| Cabo USB-C | Alimentação e gravação do firmware | Precisa ser cabo de dados, não só de carga |
| 2 conectores fêmea de controle de Super Nintendo | Onde os controles encaixam | Um só já basta para jogar |
| Fios finos ou jumpers | Ligam os conectores na placa | 5 fios por conector |
| Controle de Super Nintendo | Para jogar | Original, clone ou receptor sem fio com plugue de SNES |

Opcional: um controle USB com adaptador OTG no lugar dos conectores (veja o [guia de uso](user-guide.md)).

### Conheça a placa

![A placa RP2350-PiZero com as partes numeradas](images/board.jpg)

| Nº | Parte | Para que serve |
|---|---|---|
| 1 | Micro SD | o cartão com os jogos |
| 2 | Mini HDMI | imagem e som |
| 3 | RP2350B | o processador |
| 4 | Flash | onde fica o firmware |
| 5 | **PSRAM** | o chip que você solda (passo 2); na foto ele já está no lugar |
| 6 | Botão RUN | reinicia a placa |
| 7 | Botão BOOT | segure ao ligar para gravar o firmware (passo 3) |
| 8 | Porta PIO-USB | controle USB, opcional |
| 9 | Porta USB | energia, gravação e o cartão no computador |
| 10 | Header de 40 pinos | onde entram os fios dos controles (passo 5) |
| 11 | BAT | conector de bateria; o projeto não usa |

### Ferramentas

- Ferro de solda de ponta fina, estanho e fluxo.
- Pinça, para segurar o chip de memória.
- Multímetro, para conferir as ligações (recomendado).
- Um computador com Windows, Linux ou macOS, para gravar o firmware.

## 2. Soldar a memória PSRAM

A placa tem um espaço vazio para a **PSRAM**: é o número 5 da foto acima. É ali que vai o chip de 8 pinos.

Nunca soldou? Treine antes em alguma placa velha que não sirva mais, ou peça ajuda a quem já tem prática. Errar aqui
pode estragar o chip ou a placa.

1. Com a placa **desligada**, ache o espaço da PSRAM: são 8 ilhas de solda sem nome, ao lado do conector BAT.
2. Ache o pino 1 do chip: é o canto com um pontinho ou chanfro. Ele vai no canto marcado do espaço na placa.
3. Passe fluxo nas ilhas, alinhe o chip e solde um pino de um canto para prender.
4. Confira o alinhamento e solde os outros sete pinos.
5. Olhe com uma lupa ou a câmera do celular: não pode haver solda unindo dois pinos vizinhos.

Como saber se deu certo: depois de gravar o firmware (passo 3), jogos do cartão abrem. Se a solda falhou, a tela
mostra "Sem PSRAM: so jogos da flash" ao tentar abrir um jogo.

## 3. Gravar o firmware

O firmware é o programa que roda na placa. Por enquanto não existe um arquivo pronto para baixar: ele é gerado no
computador, com os comandos abaixo. Se alguém já gerou o `firmware.uf2` para você, pule para o passo 3.3.

### 3.1 Preparar o computador (só na primeira vez)

1. Instale o Rust pelo [rustup](https://rustup.rs).
2. Baixe este repositório.
3. Num terminal, dentro da pasta `rust/`, instale o alvo do processador da placa:

```sh
rustup target add thumbv8m.main-none-eabihf
```

### 3.2 Gerar o arquivo do firmware

Ainda dentro de `rust/`:

```sh
cd board
cargo build --release
cd ..
cargo xtask uf2 board/target/thumbv8m.main-none-eabihf/release/pocketmister-board firmware.uf2
```

O resultado é o arquivo `firmware.uf2`.

### 3.3 Copiar para a placa

1. Segure o botão **BOOT** da placa.
2. Com ele apertado, ligue o cabo USB na porta marcada **USB** (não na "PIO-USB").
3. Solte o botão. A placa aparece no computador como um pendrive chamado `RP2350`.
4. Copie o `firmware.uf2` para esse pendrive.

A placa reinicia sozinha quando a cópia termina. Para atualizar o firmware depois, repita os mesmos passos.

## 4. Preparar o cartão micro SD

1. Formate o cartão em **FAT32**. Cartões acima de 32 GB costumam vir em exFAT, que a placa não lê.
2. Crie duas pastas: `nes`, para os jogos de NES (arquivos `.nes`), e `snes`, para os de Super Nintendo (`.sfc` e
   `.smc`). Copie os seus jogos para elas.
3. Coloque o cartão na placa.

Depois de montada, a placa também mostra o cartão no computador, como um pendrive, quando está ligada na USB.

A placa lista até 256 jogos de cada console, em ordem alfabética. Nenhum jogo vem com o projeto: use só os que você tem
direito de usar.

## 5. Ligar os conectores de controle

São 5 fios por conector. A tabela resumida do **controle 1**:

| Pino do conector | Sinal | Pino do header da placa |
|---|---|---|
| 1 | 5V | 2 |
| 2 | clock | 19 |
| 3 | latch | 23 |
| 4 | data | 32 |
| 7 | GND | 6 |

No conector, visto pelo lado da solda, os fios ficam assim:

<img src="images/connector-wires.jpg" width="600" alt="Conector de controle visto por trás, com os fios soldados: GND no pino 7, data no 4, latch no 3, clock no 2 e 5V no 1">

E no header da placa, assim. Na foto o GND está no pino 39 em vez do 6: todos os pinos de GND servem.

<img src="images/header-wires.jpg" width="700" alt="Os cinco fios do controle 1 no header: 5V no pino 2, clock no 19, latch no 23, data no 32 e GND no 39">

As cores dos fios são só as desta montagem. O que vale é o número do pino.

O desenho completo, a tabela do controle 2 e a pinagem dos 40 pinos estão em [`hardware/`](../hardware/README.md).

Cuidados que evitam os erros mais comuns:

- **Conte os pinos do conector pelo lado da solda:** o pino 1 fica no lado reto e o 7 no lado arredondado.
- **Conte os pinos do header a partir do pino 1**, o de dentro no canto do micro SD. Não confie só na cor.
- **Não use tabelas de Raspberry Pi.** O header tem o mesmo formato, mas vários GPIOs ficam em pinos diferentes.
- Faça tudo com a placa desligada e, se tiver multímetro, confira que 5V e GND não estão em curto antes de ligar.

## 6. Primeira ligação

1. Ligue o cabo HDMI na TV ou no monitor.
2. Encaixe o controle.
3. Ligue o cabo USB na porta **USB** da placa (pode ser num carregador de celular).

Em poucos segundos aparece "Lendo o cartao SD..." e depois o menu com a lista de sistemas. Escolha o console, escolha um
jogo e aperte A. Os de Super Nintendo pedem o overclock: na primeira vez a placa oferece ligar e reinicia.

## 7. Se algo der errado

| O que acontece | Causa mais provável | O que fazer |
|---|---|---|
| Tela preta, sem sinal | Cabo ou adaptador HDMI, ou firmware não gravado | Confira o cabo e regrave o firmware (passo 3) |
| O menu aparece, mas sem jogos | Cartão em exFAT ou jogos na pasta errada | Formate em FAT32 e ponha os jogos em `nes/` e `snes/` |
| "Sem PSRAM: so jogos da flash" | Chip de memória ausente ou mal soldado | Revise a solda do passo 2 |
| "Arquivo vazio: copie de novo" | A cópia do jogo para o cartão falhou | Copie o arquivo outra vez |
| O controle não responde | Fio no pino errado | Confira pino por pino com a tabela de [`hardware/`](../hardware/README.md) |
| A imagem fica esticada | O monitor estica o sinal 4:3 | Em Ajustes > Monitor, escolha o formato do seu monitor |
| Sem som | A TV ou o monitor não tem alto-falante, ou está mudo | O som sai pelo HDMI: use uma tela com som |
| A placa travou | | Desligue e ligue. Depois de 8 segundos travada ela reinicia sozinha em modo de gravação |

Com tudo funcionando, siga para o [guia de uso](user-guide.md).
