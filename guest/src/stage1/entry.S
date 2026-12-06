// SPDX-License-Identifier: Apache-2.0

    .section .text.ipl,"ax"
    .global ipl_psw
ipl_psw:
    .long 0x00080000
    .long 0x80000000 + stage1_entry

    .section .text.entry,"ax"
    .global stage1_entry
    .type stage1_entry,@function
stage1_entry:
    // IPL can enter in ESA/390. Keep this sequence valid in that mode.
    la     %r7, 2
    la     %r6, 0
    sigp   %r7, %r6, 0x12
    jz     .Lzarch
    la     %r7, 1
    sigp   %r7, %r6, 0x12
    jz     .Lzarch
    basr   %r1, 0
.Lfailure_base:
    lpsw   .Larchitecture_failure-.Lfailure_base(%r1)
.Lzarch:
    sam64
    larl   %r1, .Linterrupt_mask
    ssm    0(%r1)

    larl   %r2, __bss_start
    larl   %r3, __bss_end
    sgr    %r3, %r2
    jz     .Lstack
    lgr    %r4, %r2
    lghi   %r5, 0
.Lclear:
    mvcl   %r2, %r4
    jo     .Lclear
.Lstack:
    larl   %r15, .Lstack_top
    aghi   %r15, -160
    llgf   %r2, 0xb8
    brasl  %r14, stage1_main

    .size stage1_entry, .-stage1_entry
    .balign 8
.Larchitecture_failure:
    .long 0x000a0000
    .long 0x80af1001
.Linterrupt_mask:
    .byte 0

    .pushsection .bss.stack,"aw",@nobits
    .balign 16
    .skip 24576
.Lstack_top:
    .popsection
