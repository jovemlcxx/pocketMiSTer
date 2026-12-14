/* RP2350: flash de 16 MB (o pacote de jogos fica a partir de 8 MB) e 520 KB de SRAM. SRAM4 e
   SRAM5, de 4 KB cada, são a pilha do núcleo 1 (`CORE1_STACK` no main.rs). */
MEMORY {
    FLASH : ORIGIN = 0x10000000, LENGTH = 8M
    RAM : ORIGIN = 0x20000000, LENGTH = 512K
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
   emulação tem mais de 120 KB, e o vídeo não pode esperar pela flash. Os nomes são os dos
   símbolos do Rust: tudo do crate nes_core, o módulo video do firmware, os tratadores de
   interrupção do vídeo e do controle USB e as cópias de memória. A imagem fica na flash, e o
   `__pre_init` do main.rs a copia para cá no boot. */
SECTIONS {
    .ramtext : ALIGN(4)
    {
        __sramtext = .;
        *(.text.*8nes_core*);
        *(.text.*18pocketmister_board5video*);
        /* os pacotes de som, montados a cada linha pela interrupção do vídeo */
        *(.text.*9interface4hdmi*);
        *(.rodata.*9interface4hdmi*);
        *(.text.DMA_IRQ_0);
        *(.text.TIMER0_IRQ_0);
        *(.text.*8usb_core6packet*);
        *(.text.*17compiler_builtins3mem*);
        *(.text.__aeabi_mem* .text.memcmp);
        . = ALIGN(4);
        __eramtext = .;
    } > RAM AT>FLASH
} INSERT AFTER .start_block;

__siramtext = LOADADDR(.ramtext);
_stext = ALIGN(LOADADDR(.ramtext) + SIZEOF(.ramtext), ALIGNOF(.text));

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
