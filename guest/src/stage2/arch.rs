// SPDX-License-Identifier: Apache-2.0

use core::arch::asm;

pub(super) const EXTERNAL_MASK: u64 = 0x0100_0000_0000_0000;
pub(super) const EXTERNAL_CODE: usize = 0x86;
pub(super) const EXTERNAL_PARAMETER: usize = 0x80;
pub(super) const EXTERNAL_NEW: usize = 0x1b0;
const PROGRAM_CODE: usize = 0x8e;
const PROGRAM_NEW: usize = 0x1d0;

pub(super) use super::machine_ipl::{MODE64, WAIT, clock};

pub(super) fn control<const REGISTER: u8>() -> u64 {
    let mut value = 0u64;
    unsafe {
        asm!("stctg {cr}, {cr}, 0({ptr})", cr = const REGISTER,
            ptr = in(reg_addr) &mut value, options(nostack));
    }
    value
}

pub(super) unsafe fn set_control<const REGISTER: u8>(value: u64) {
    unsafe {
        asm!("lctlg {cr}, {cr}, 0({ptr})", cr = const REGISTER,
            ptr = in(reg_addr) &value, options(nostack));
    }
}

pub(super) fn read_new_psw<const SLOT: usize>() -> [u64; 2] {
    let mask;
    let address;
    unsafe {
        asm!("lg {mask}, {slot}", "lg {address}, {next}",
            slot = const SLOT, next = const SLOT + 8,
            mask = out(reg) mask, address = out(reg) address, options(nostack));
    }
    [mask, address]
}

pub(super) unsafe fn set_new_psw<const SLOT: usize>([mask, address]: [u64; 2]) {
    unsafe {
        asm!("stg {mask}, {slot}", "stg {address}, {next}",
            slot = const SLOT, next = const SLOT + 8,
            mask = in(reg) mask, address = in(reg) address, options(nostack));
    }
}

/// Probe a candidate page while the lowcore still belongs to Stage 2.
pub(super) fn writable(address: u64) -> bool {
    let saved = read_new_psw::<PROGRAM_NEW>();
    let result: u32;
    // The program-new PSW points into this instruction sequence only while
    // TPROT may interrupt. Only an addressing exception is a missing page.
    unsafe {
        asm!(
            "larl {result}, 2f",
            "stg {result}, {pgm_entry}",
            "stg {mask}, {pgm_new}",
            "tprot 0({address}), 0",
            "ipm {result}",
            "srl {result}, 28",
            "j 3f",
            "2: llgh {result}, {pgm_code}",
            "chi {result}, 5",
            "je 4f",
            "lpswe 0({saved})",
            "4: lghi {result}, 3",
            "3:",
            pgm_entry = const PROGRAM_NEW + 8,
            pgm_new = const PROGRAM_NEW,
            pgm_code = const PROGRAM_CODE,
            address = in(reg_addr) address,
            saved = in(reg_addr) &saved,
            mask = in(reg) MODE64,
            result = out(reg) result,
            options(nostack)
        );
        set_new_psw::<PROGRAM_NEW>(saved);
    }
    result == 0
}

pub(super) fn cpu_address() -> u16 {
    let mut address = 0;
    unsafe { asm!("stap 0({address})", address = in(reg_addr) &mut address, options(nostack)) };
    address
}

pub(super) fn issue_service(command: u32, address: u64) -> u32 {
    let saved = read_new_psw::<PROGRAM_NEW>();
    let result: u32;
    // Older environments can signal an operation exception for SERVC.
    unsafe {
        asm!(
            "larl {result}, 2f",
            "stg {result}, {pgm_entry}",
            "stg {mask}, {pgm_new}",
            ".insn rre,0xb2200000,{command},{address}",
            "ipm {result}",
            "srl {result}, 28",
            "j 3f",
            "2: llgh {result}, {pgm_code}",
            "chi {result}, 1",
            "je 4f",
            "lpswe 0({saved})",
            "4: lghi {result}, 3",
            "3:",
            pgm_entry = const PROGRAM_NEW + 8,
            pgm_new = const PROGRAM_NEW,
            pgm_code = const PROGRAM_CODE,
            address = in(reg_addr) address,
            saved = in(reg_addr) &saved,
            mask = in(reg) MODE64,
            command = in(reg) command,
            result = out(reg) result,
            options(nostack)
        );
        set_new_psw::<PROGRAM_NEW>(saved);
    }
    result
}

pub(super) fn wait_for_external() -> (u16, u32) {
    let mut wait = [MODE64 | WAIT | EXTERNAL_MASK, 0];
    let code: u32;
    let parameter: u32;
    unsafe {
        asm!(
            "larl {code}, 2f",
            "stg {code}, 8({wait})",
            "stg {code}, {next}",
            "lpswe 0({wait})",
            "2: llgh {code}, {code_addr}",
            "l {parameter}, {parameter_addr}",
            next = const EXTERNAL_NEW + 8,
            code_addr = const EXTERNAL_CODE,
            parameter_addr = const EXTERNAL_PARAMETER,
            wait = in(reg_addr) wait.as_mut_ptr(),
            code = out(reg) code,
            parameter = out(reg) parameter,
            options(nostack)
        );
    }
    (code as u16, parameter)
}

pub(super) fn facilities() -> [u64; 4] {
    let mut words = [0u64; 4];
    unsafe {
        asm!(
            "stfle 0({words})",
            words = in(reg_addr) words.as_mut_ptr(),
            inout("r0") 3u64 => _,
            options(nostack)
        );
    }
    words
}

pub(super) fn sense(address: u16) -> (u32, u32) {
    let mut status = 0;
    let condition;
    unsafe {
        asm!("sigp {status}, {address}, 1", "ipm {condition}", "srl {condition}, 28",
            status = inout(reg) status, address = in(reg) u32::from(address),
            condition = out(reg) condition, options(nostack));
    }
    (condition, status)
}

/// Install the prefix and enter the supplied PSW while DAT is still off.
pub(super) unsafe fn enter(prefix: u32, entry: u64, handoff: u64) -> ! {
    let mask = MODE64 | 0x0400_c000_0000_0000;
    let psw = [mask, entry];
    unsafe {
        asm!(
            "spx 0({prefix})",
            "ptlb",
            "lpswe 0({psw})",
            prefix = in(reg_addr) &prefix,
            psw = in(reg_addr) &psw,
            in("r2") handoff,
            options(noreturn, nostack)
        );
    }
}

pub(super) fn diagnose_storage() -> Option<u64> {
    let mut extent = [0u128; 1];
    let saved = read_new_psw::<PROGRAM_NEW>();
    let available: u32;
    unsafe {
        asm!(
            "larl {available}, 2f",
            "stg {available}, {pgm_entry}",
            "stg {mask}, {pgm_new}",
            "diag %r2, %r4, 0x260",
            "lghi {available}, 1",
            "j 3f",
            "2: llgh {available}, {pgm_code}",
            "chi {available}, 1",
            "je 4f",
            "chi {available}, 6",
            "je 4f",
            "lpswe 0({saved})",
            "4: lghi {available}, 0",
            "3:",
            pgm_entry = const PROGRAM_NEW + 8,
            pgm_new = const PROGRAM_NEW,
            pgm_code = const PROGRAM_CODE,
            saved = in(reg_addr) &saved,
            mask = in(reg) MODE64,
            available = out(reg) available,
            inout("r2") extent.as_mut_ptr() => _,
            inout("r3") 16u64 => _,
            inout("r4") 0x10u64 => _,
            options(nostack)
        );
        set_new_psw::<PROGRAM_NEW>(saved);
    }
    let start = (extent[0] >> 64) as u64;
    let end = extent[0] as u64;
    if available != 0 && start == 0 && end != 0 {
        end.checked_add(1)
    } else {
        None
    }
}

pub(super) fn system_info(block: &mut [u8; 4096], function: u32, one: u32, two: u32) -> u32 {
    let condition;
    unsafe {
        asm!(
            "stsi 0({address})",
            "ipm {condition}",
            "srl {condition}, 28",
            address = in(reg_addr) block.as_mut_ptr(),
            inout("r0") ((function << 28) | one) => _,
            inout("r1") two => _,
            condition = out(reg) condition,
            options(nostack)
        );
    }
    condition
}
