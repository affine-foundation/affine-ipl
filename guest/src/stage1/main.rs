// SPDX-License-Identifier: Apache-2.0

#![no_std]
#![no_main]

#[path = "../channel.rs"]
mod channel;
#[path = "../machine_ipl.rs"]
mod machine_ipl;

use affine_ipl::loader::{
    ReadAt,
    ckd::Volume,
    elf::{NUCLEUS_FLOOR, STAGE2_BASE},
};
use core::{
    arch::{asm, global_asm},
    panic::PanicInfo,
};

use machine_ipl::stop;

global_asm!(include_str!("entry.S"));

const STOP_BASE: u64 = 0xaff1_0000;

#[unsafe(no_mangle)]
extern "C" fn stage1_main(subchannel: u32) -> ! {
    machine_ipl::install_wait_psws(STOP_BASE);
    let mut volume = Volume::open(channel::Channel::new(subchannel, STOP_BASE))
        .unwrap_or_else(|_| stop(STOP_BASE + 0x10));
    let mut stage2 = volume
        .dataset("CORE.ZXFL01.SYS")
        .unwrap_or_else(|_| stop(STOP_BASE + 0x11));
    let size = stage2.len() as usize;
    if !(2..=NUCLEUS_FLOOR - STAGE2_BASE).contains(&size) {
        stop(STOP_BASE + 0x12);
    }

    // The linker bounds Stage 1 code and stack below this destination. The
    // packager checks the linked footprint and excludes trailing Stage 2 BSS.
    let target = unsafe {
        let address = core::ptr::with_exposed_provenance_mut(STAGE2_BASE);
        core::ptr::write_bytes(address, 0, size);
        core::slice::from_raw_parts_mut(address, size)
    };
    stage2
        .read_exact_at(0, target)
        .unwrap_or_else(|_| stop(STOP_BASE + 0x13));
    unsafe {
        asm!("bcr 15, 0", "br {entry}", entry = in(reg_addr) STAGE2_BASE,
            in("r2") u64::from(subchannel), options(noreturn, nostack));
    }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    stop(STOP_BASE + 0xff)
}
