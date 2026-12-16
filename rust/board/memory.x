/* RP2350: flash de 16 MB (o pacote de jogos fica a partir de 8 MB) e 520 KB de SRAM. SRAM5, de
   4 KB, é a pilha do núcleo 1 (`CORE1_STACK` no main.rs), e SRAM4, também de 4 KB, tem as tabelas
   dele.

   O NES e o SNES não cabem juntos na SRAM, e só um roda de cada vez. Por isso as regiões NES e
   SNES são a mesma memória, e o `console.rs` copia da flash o que o jogo vai usar: do NES, o código
   e o console (`NES`) logo depois; do SNES, o código que vem depois das memórias do console (`SNES`).

   A região IMAGE também tem dois usos: as duas telas do frontend (a do vídeo e o rascunho), que um
   jogo de NES também usa, ou a imagem do SNES, de 256x239 pontos de 16 bits. O que sobra depois dela
   é a região SNES2, com a outra parte do código, que volta da flash quando o menu do jogo fecha. */
MEMORY {
    FLASH : ORIGIN = 0x10000000, LENGTH = 8M
    NES : ORIGIN = 0x20000000, LENGTH = 264K
    SNES : ORIGIN = 0x20000000, LENGTH = 264K
    IMAGE : ORIGIN = 0x20042000, LENGTH = 154368
    SNES2 : ORIGIN = 0x20042000 + 122368, LENGTH = 154368 - 122368
    RAM : ORIGIN = 0x20042000 + 154368, LENGTH = 0x20080000 - 0x20042000 - 154368
    SRAM4 : ORIGIN = 0x20080000, LENGTH = 4K
    SRAM5 : ORIGIN = 0x20081000, LENGTH = 4K
}

SECTIONS {
    /* bloco IMAGE_DEF no começo da flash, que a ROM de boot procura */
    .start_block : ALIGN(4)
    {
        __start_block_addr = .;
        KEEP(*(.start_block));
        KEEP(*(.boot_info));
    } > FLASH
} INSERT AFTER .vector_table;

/* Código que roda da RAM. A flash tem só 16 KB de cache e cada falta custa 0,4 us; o laço da
   emulação do NES tem mais de 120 KB, e o vídeo não pode esperar pela flash. Os nomes são os dos
   símbolos do Rust. As imagens ficam na flash, uma depois da outra, antes do `.text`. */
SECTIONS {
    /* o que fica sempre na RAM: o módulo video do firmware, os tratadores de interrupção do vídeo
       e do controle USB e as cópias de memória. O `__pre_init` do main.rs o copia no boot. */
    .ramtext : ALIGN(4)
    {
        __sramtext = .;
        *(.text.*18pocketmister_board5video*);
        /* os pacotes de som, montados a cada linha pela interrupção do vídeo */
        *(.text.*9interface4hdmi*);
        *(.rodata.*9interface4hdmi*);
        *(.text.DMA_IRQ_0);
        *(.text.PendSV);
        *(.text.TIMER0_IRQ_0);
        *(.text.*8usb_core6packet*);
        *(.text.*17compiler_builtins3mem*);
        *(.text.__aeabi_mem* .text.memcmp);
        . = ALIGN(4);
        __eramtext = .;
    } > RAM AT>FLASH

    /* o que o firmware usa do nes-core com qualquer console: fica na flash */
    .shared : ALIGN(4)
    {
        *(.text.*8nes_core4pack*);
        *(.text.*8nes_core5trial*);
        *(.text.*9snes_core4cart*);
        *(.text.*9snes_core*4Snes3new*);
        *(.text.*9snes_core*4Snes5reset*);
        /* o que o SNES usa pouco: do SA-1, só o laço principal (`run_chip`) roda da RAM */
        *(.text.*9snes_core3sa1*chip_*);
        *(.text.*9snes_core3sa1*set_r*);
        *(.text.*9snes_core3sa1*convert*);
        *(.text.*9snes_core3cpu5waits*);
        *(.text.*9snes_core*12set_fast_rom*);
        . = ALIGN(4);
    } > FLASH

    .nes : ALIGN(8)
    {
        __nes = .;
        *(.text.*8nes_core*);
        . = ALIGN(8);
        *(.nes_data);
        . = ALIGN(4);
        __enes = .;
    } > NES AT>FLASH

    .snes_ram (NOLOAD) : { KEEP(*(.snes_ram)); . = ALIGN(8); } > SNES

    .snes_text : ALIGN(8)
    {
        __snes = .;
        *(.text.*9snes_core3cpu*);
        *(.text.*9snes_core3bus*);
        *(.text.*9snes_core3sa1*);
        *(.text.*9snes_core3dsp*);
        *(.text.*9snes_core3spc*);
        *(.text.*9snes_core3ppu*);
        . = ALIGN(4);
        __esnes = .;
    } > SNES AT>FLASH

    .snes_text2 : ALIGN(4)
    {
        __snes_text2 = .;
        *(.text.*9snes_core4line*);
        *(.text.*9snes_core5queue*);
        *(.text.*9snes_core*);
        *(.rodata.*9snes_core*);
        . = ALIGN(4);
        __esnes_text2 = .;
    } > SNES2 AT>FLASH

    .image (NOLOAD) : { KEEP(*(.image)); } > IMAGE

    .sram4 (NOLOAD) : { KEEP(*(.sram4)); } > SRAM4
} INSERT AFTER .start_block;

__siramtext = LOADADDR(.ramtext);
__nes_load = LOADADDR(.nes);
__snes_load = LOADADDR(.snes_text);
__snes_text2_load = LOADADDR(.snes_text2);
_stext = ALIGN(LOADADDR(.snes_text2) + SIZEOF(.snes_text2), ALIGNOF(.text));

ASSERT(SIZEOF(.image) == LENGTH(IMAGE), "as telas do frontend nao tem o tamanho da regiao IMAGE");

SECTIONS {
    .bi_entries : ALIGN(4)
    {
        __bi_entries_start = .;
        KEEP(*(.bi_entries));
        . = ALIGN(4);
        __bi_entries_end = .;
    } > FLASH
} INSERT AFTER .text;

SECTIONS {
    .end_block : ALIGN(4)
    {
        __end_block_addr = .;
        KEEP(*(.end_block));
    } > FLASH
} INSERT AFTER .uninit;

PROVIDE(start_to_end = __end_block_addr - __start_block_addr);
PROVIDE(end_to_start = __start_block_addr - __end_block_addr);

/* O que sobra depois do código e dos `static` é a pilha do núcleo 0. O menu usa quase 20 KB dela:
   com menos, a placa trava ao desenhar, sem chegar a aparecer na USB. */
ASSERT(_stack_start - __euninit >= 24K, "pilha do nucleo 0 menor que 24 KB: o codigo na RAM ou os static cresceram")
