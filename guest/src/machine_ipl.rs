// SPDX-License-Identifier: Apache-2.0

use core::arch::asm;

pub(super) const MODE64: u64 = 0x0000_0001_8000_0000;
pub(super) const WAIT: u64 = 0x0002_0000_0000_0000;
pub(super) const TOD_SECOND: u64 = 4_096_000_000;

pub(super) fn clock() -> Option<u64> {
    let mut ticks = 0u64;
    let cc: u32;
    unsafe {
        asm!(
            "stck 0({ticks})",
            "ipm {cc}",
            "srl {cc}, 28",
            ticks = in(reg_addr) &mut ticks,
            cc = out(reg) cc,
            options(nostack)
        );
    }
    (cc <= 1).then_some(ticks)
}

pub(super) fn stop(reason: u64) -> ! {
    let psw = [MODE64 | WAIT, reason];
    unsafe { asm!("lpswe 0({psw})", psw = in(reg_addr) &psw, options(noreturn, nostack)) };
}

pub(super) fn install_wait_psws(stage: u64) {
    let code = stage + 0x300;
    // IPL runs at prefix zero with interrupts disabled. Each new PSW records
    // its interruption class in a disabled wait until an owner installs a handler.
    unsafe {
        asm!(
            "lghi {slot}, 0x1a0",
            "2: stg {mask}, 0({slot})",
            "stg {code}, 8({slot})",
            "aghi {code}, 1",
            "aghi {slot}, 16",
            "chi {slot}, 0x200",
            "jl 2b",
            code = inout(reg) code => _,
            mask = in(reg) MODE64 | WAIT,
            slot = out(reg_addr) _,
            options(nostack)
        );
    }
}
