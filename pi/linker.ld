/* BeeCodersOs on the Raspberry Pi 3: the firmware (start.elf) loads
   kernel8.img at 0x80000 and jumps to its first byte, so `_start`
   (.text.boot) must come first. */
ENTRY(_start)

SECTIONS
{
    . = 0x80000;
    __start = .;

    .text : {
        KEEP(*(.text.boot))
        *(.text .text.*)
    }

    .rodata : ALIGN(16) {
        *(.rodata .rodata.*)
    }

    .data : ALIGN(16) {
        *(.data .data.*)
    }

    /* Not in the image file: boot.s fills it with zeros, 8 bytes at a time. */
    .bss (NOLOAD) : ALIGN(16) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(16);
        __bss_end = .;
    }

    /* The boot stack (64 KiB), outside .bss so that zeroing .bss with a
       running stack is never a question. */
    .stack (NOLOAD) : ALIGN(16) {
        __stack_bottom = .;
        . += 0x10000;
        __stack_top = .;
    }

    __end = .;

    /DISCARD/ : {
        *(.comment)
        *(.eh_frame*)
        *(.note*)
    }
}
