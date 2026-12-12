OUTPUT_ARCH(arm)
ENTRY(_start)

MEMORY {
    rom (rx)  : ORIGIN = 0x08000000, LENGTH = 32M
    iwram (rwx) : ORIGIN = 0x03000000, LENGTH = 32K
    ewram (rwx) : ORIGIN = 0x02000000, LENGTH = 256K
}

SECTIONS {
    .text : {
        KEEP(*(.text.prologue))
        *(.text*)
        *(.rodata*)
        . = ALIGN(4);   /* pad so .data and .iwram.text LMAs are word-aligned */
    } > rom

    .data : {
        *(.data*)
    } > iwram AT > rom

    .bss : {
        __bss_start = .;
        *(.bss*)
        *(COMMON)
        __bss_end = .;
    } > iwram

    /* Large, never-zeroed buffers (the frame back buffer) live in EWRAM.
       NOLOAD: not in the ROM image and skipped by the crt0 BSS clear — the
       back buffer is fully overwritten by clear_screen every frame anyway. */
    .ewram (NOLOAD) : {
        *(.ewram*)
    } > ewram

    /* Hot physics code placed in IWRAM (0 wait states) after BSS.
       LMA in ROM (after .data); copied to IWRAM at boot by crt0.s. */
    .iwram.text : {
        __iwram_code_start = .;
        *(.iwram.text*)
        __iwram_code_end = .;
    } > iwram AT > rom

    __data_load = LOADADDR(.data);
    __data_start = ADDR(.data);
    __data_end = ADDR(.data) + SIZEOF(.data);

    __iwram_code_load = LOADADDR(.iwram.text);
    __iwram_code_start_sym = ADDR(.iwram.text);
    __iwram_code_end_sym = ADDR(.iwram.text) + SIZEOF(.iwram.text);

    /* End of the ROM image (.iwram.text is the last thing loaded from ROM). The
       batteryless build keeps its save in the flash sector after this. */
    __rom_end = LOADADDR(.iwram.text) + SIZEOF(.iwram.text);

    /* .data + .bss + .iwram.text share IWRAM with the stacks, which grow down
       from 0x03007F00 (System) / 0x03007FA0 (IRQ). Fail the link instead of
       letting the hot code silently overlap the stack: keep >= 4 KB for it. */
    ASSERT(__iwram_code_end_sym <= 0x03006F00,
           "IWRAM overflow: .data + .bss + .iwram.text leave less than 4 KB of stack")
}
