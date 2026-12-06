/* SPDX-License-Identifier: Apache-2.0 */

ENTRY(stage2_entry)

PHDRS
{
    text PT_LOAD FLAGS(5);
    rodata PT_LOAD FLAGS(4);
    data PT_LOAD FLAGS(6);
}

SECTIONS
{
    . = 0x20000;
    .text : {
        KEEP(*(.text.entry))
        *(.text .text.*)
    } :text

    .rodata : ALIGN(8) {
        *(.rodata .rodata.*)
    } :rodata

    .data : ALIGN(8) {
        *(.data .data.* .got .got.*)
    } :data

    .bss (NOLOAD) : ALIGN(16) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(16);
        __bss_end = .;
    } :data

    ASSERT(stage2_entry == 0x20000, "Stage 2 entry moved")
    ASSERT(__bss_end <= 0x100000, "Stage 2 overlaps the nucleus")

    /DISCARD/ : { *(.eh_frame .eh_frame.* .eh_frame_hdr) }
}
