// SPDX-License-Identifier: Apache-2.0

use super::{Stop, arch, stop};
use affine_ipl::protocol::{SclpFeatures, SclpInfo};
use core::arch::asm;

const SCP_INFO: u32 = 0x0002_0001;
const SCP_INFO_FORCED: u32 = 0x0012_0001;
const SCCB_BYTES: usize = 4096;
const SCLP_COMPLETED: u16 = 0x0010;
const INVALID_COMMAND: u16 = 0x01f0;
const SERVICE_SIGNAL: u16 = 0x2401;
const CLOCK_COMPARATOR: u16 = 0x1004;
const COMPARATOR_ENABLE: u64 = 1 << (63 - 52);
const SERVICE_SIGNAL_ENABLE: u64 = 1 << (63 - 54);

#[repr(C, align(4096))]
pub(super) struct Sccb([u8; SCCB_BYTES]);

impl Sccb {
    pub(super) const fn new() -> Self {
        Self([0; SCCB_BYTES])
    }

    pub(super) fn bytes(&self) -> &[u8; SCCB_BYTES] {
        &self.0
    }

    pub(super) fn prepare(&mut self, length: usize) -> &mut [u8] {
        let bytes = &mut self.0[..length];
        bytes.fill(0);
        bytes[..2].copy_from_slice(&(length as u16).to_be_bytes());
        bytes
    }

    pub(super) fn call(&mut self, command: u32) -> Option<u16> {
        call(command, self)
    }
}

pub(super) fn storage() -> Option<(u64, SclpInfo)> {
    let mut sccb = Sccb::new();
    for command in [SCP_INFO_FORCED, SCP_INFO] {
        let bytes = sccb.prepare(SCCB_BYTES);
        bytes[2] = 0x80;
        bytes[5] = 0x80;
        match sccb.call(command) {
            Some(SCLP_COMPLETED) => return parse(&sccb.0),
            Some(INVALID_COMMAND) => continue,
            _ => return None,
        }
    }
    None
}

fn call(command: u32, sccb: &mut Sccb) -> Option<u16> {
    let address = sccb.0.as_mut_ptr().addr() as u64;
    let deadline = arch::clock()?.wrapping_add(super::machine_ipl::TOD_SECOND);
    let mut saved_comparator = 0u64;
    let saved_cr0 = arch::control::<0>();
    let saved_psw = arch::read_new_psw::<{ arch::EXTERNAL_NEW }>();
    // The BSP owns lowcore during IPL. Only service signals and the
    // comparator can interrupt the bounded wait below.
    unsafe {
        asm!(
            "stckc 0({saved})",
            "sckc 0({deadline})",
            saved = in(reg_addr) &mut saved_comparator,
            deadline = in(reg_addr) &deadline,
            options(nostack)
        );
        arch::set_new_psw::<{ arch::EXTERNAL_NEW }>([arch::MODE64, 0]);
        arch::set_control::<0>((saved_cr0 & !0xffff) | COMPARATOR_ENABLE | SERVICE_SIGNAL_ENABLE);
    }
    let mut condition = arch::issue_service(command, address);
    let response = loop {
        match condition {
            0 | 2 => {
                let (code, parameter) = arch::wait_for_external();
                if code == CLOCK_COMPARATOR {
                    if condition == 0 {
                        // Firmware still owns the SCCB. Never release its stack storage.
                        stop(Stop::FirmwareTimeout);
                    }
                    break None;
                }
                if code == SERVICE_SIGNAL {
                    if condition == 2 {
                        condition = arch::issue_service(command, address);
                    } else if u64::from(parameter & !7) == address {
                        break Some(halfword(&sccb.0[6..8]));
                    }
                }
            }
            _ => break None,
        }
    };
    unsafe {
        arch::set_control::<0>(saved_cr0);
        asm!("sckc 0({saved})", saved = in(reg_addr) &saved_comparator, options(nostack));
        arch::set_new_psw::<{ arch::EXTERNAL_NEW }>(saved_psw);
    }
    response
}

fn parse(bytes: &[u8; SCCB_BYTES]) -> Option<(u64, SclpInfo)> {
    let length = usize::from(halfword(bytes));
    if !(56..=SCCB_BYTES).contains(&length) {
        return None;
    }
    let mut rnmax = u64::from(halfword(&bytes[8..]));
    let mut increment = u64::from(bytes[10]);
    if rnmax == 0 || increment == 0 {
        if length < 112 {
            return None;
        }
        if rnmax == 0 {
            rnmax = u64::from_be_bytes(bytes[104..112].try_into().ok()?);
        }
        if increment == 0 {
            increment = u64::from(u32::from_be_bytes(bytes[100..104].try_into().ok()?));
        }
    }
    let rzm = increment << 20;
    let storage = rnmax.checked_mul(rzm).filter(|size| *size != 0)?;
    let cores = halfword(&bytes[16..]);
    let highest = if length >= 122 {
        halfword(&bytes[120..])
    } else {
        0
    };
    let mt = bytes[42] & 0x80 != 0;
    Some((
        storage,
        SclpInfo {
            facilities: u64::from_be_bytes(bytes[48..56].try_into().ok()?),
            max_cores: if highest != 0 {
                u32::from(highest) + 1
            } else {
                u32::from(cores)
            },
            mtid: if mt { u32::from(bytes[42] & 31) } else { 0 },
            mtid_cp: if mt { u32::from(bytes[43] & 31) } else { 0 },
            rnmax,
            rzm,
            feature_bits: core_features(&bytes[..length], cores),
            ..SclpInfo::default()
        },
    ))
}

fn core_features(bytes: &[u8], count: u16) -> SclpFeatures {
    let offset = usize::from(halfword(&bytes[18..]));
    let Some(entries) = bytes
        .get(offset..)
        .and_then(|data| data.get(..usize::from(count) * 16))
        .filter(|_| offset >= 56)
    else {
        return SclpFeatures::empty();
    };
    let bsp = arch::cpu_address();
    for entry in entries.as_chunks::<16>().0 {
        if u16::from(entry[0]) == bsp {
            let flags = ((entry[2] & 0x08) >> 3)
                | ((entry[3] & 0x10) >> 3)
                | ((entry[3] & 0x08) >> 1)
                | ((entry[3] & 0x20) >> 2)
                | ((entry[7] & 0x20) >> 1)
                | ((entry[7] & 0x10) << 1)
                | ((entry[2] & 0x04) << 4);
            return SclpFeatures::from_bits_retain(u32::from(flags));
        }
    }
    SclpFeatures::empty()
}

fn halfword(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}
