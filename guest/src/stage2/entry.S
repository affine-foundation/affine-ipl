// SPDX-License-Identifier: Apache-2.0

    .section .text.entry,"ax"
    .global stage2_entry
    .type stage2_entry,@function
stage2_entry:
    // Stage 1 enters with DAT off, prefix zero, and the IPL subchannel in R2.
    lgr    %r13, %r2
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
    lgr    %r2, %r13
    brasl  %r14, stage2_main

    .size stage2_entry, .-stage2_entry
.Linterrupt_mask:
    .byte  0

    .pushsection .bss.stack,"aw",@nobits
    .balign 16
    .skip 65536
.Lstack_top:
    .popsection
