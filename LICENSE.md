# Licença

O pocketMiSTer é software e hardware livres: qualquer pessoa pode usar, estudar, modificar e compartilhar, e ele
**continua livre para sempre**. Quem distribuir o projeto ou uma versão modificada, de graça ou vendendo, é
obrigado a entregar também o código-fonte e os arquivos, sob a mesma licença.

| O quê | Licença | Texto completo |
|---|---|---|
| Código (`rust/`) | GPL-3.0-or-later | [`COPYING`](COPYING) |
| Documentação, manual e esquemas (`hardware/`, READMEs) | Creative Commons BY-SA 4.0 | [`LICENSES/CC-BY-SA-4.0.txt`](LICENSES/CC-BY-SA-4.0.txt) |

Copyright (C) 2026 os colaboradores do pocketMiSTer

## Em português simples

**Pode:**
- montar, usar, estudar e modificar, inclusive em escolas, ONGs, projetos de bairro e oficinas;
- compartilhar cópias e versões modificadas;
- usar código de outros projetos GPL-3.0 (como o Mesen) dentro do firmware.

**É obrigatório, para quem distribuir:**
- dar crédito ao projeto;
- manter a mesma licença;
- entregar o código-fonte e os arquivos de qualquer versão distribuída, inclusive de um console vendido com o pocketMiSTer gravado.

Ninguém pode fechar o projeto nem impedir outras pessoas de usá-lo de graça.

Este resumo não substitui os textos completos, que são os que valem.

## Por que esta licença

O firmware pode usar código do [Mesen](https://github.com/SourMesen/Mesen2) (GPL-3.0-or-later), e a GPL exige que
quem usa o código dela mantenha a mesma licença, sem proibições extras como "não pode vender".
A GPL garante o que importa para um projeto comunitário: ele nunca deixa de ser livre e aberto.

## Material de terceiros incluído

- `hardware/_fonts.svgfrag`: fontes IBM Plex Sans e Barlow Semi Condensed, SIL Open Font License 1.1.
- `rust/nes-core/tests/roms/nestest.nes` e `nestest.log`: ROM de teste de CPU de kevtris, distribuída livremente para testar emuladores.
- `rust/board/src/usbh.rs`: os programas do PIO e a sequência das transações USB são um porte do [Pico-PIO-USB](https://github.com/sekigon-gonnoc/Pico-PIO-USB), de sekigon-gonnoc, licença MIT ([`LICENSES/MIT-Pico-PIO-USB.txt`](LICENSES/MIT-Pico-PIO-USB.txt)).
- `rust/interface/src/shader.rs`: as máscaras de sombra são as tabelas do firmware do [OSSC](https://github.com/marqs85/ossc), de marqs85, GPL-3.
