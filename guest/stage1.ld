/* SPDX-License-Identifier: Apache-2.0 */

ENTRY(ipl_psw)

PHDRS
{
    text PT_LOAD FLAGS(5);
    rodata PT_LOAD FLAGS(4);
    data PT_LOAD FLAGS(6);
}

SECTIONS
{
    . = 0;
    .text.ipl : { KEEP(*(.text.ipl)) } :text
    . = 0x2000;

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

    /* The legacy encoder pads the final card to 56 bytes. */
    ASSERT(. <= (0x7fff / 56) * 56, "Stage 1 exceeds the padded CKD IPL limit")

    .bss (NOLOAD) : ALIGN(16) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(16);
        __bss_end = .;
    } :data

    ASSERT(stage1_entry == 0x2000, "Stage 1 overlaps lowcore")
    ASSERT(__bss_end <= 0x20000, "Stage 1 overlaps Stage 2")

    /DISCARD/ : { *(.eh_frame .eh_frame.* .eh_frame_hdr) }
}
