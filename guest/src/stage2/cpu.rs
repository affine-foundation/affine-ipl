// SPDX-License-Identifier: Apache-2.0

use super::{Stop, arch};
use affine_ipl::protocol::{CpuInfo, CpuState, Protocol, ProtocolFlags};
use affine_uf::machine::{CpuEvidence, CpuType};

const RETRIES: usize = 8;
const STATUS_STORED: u32 = 1;
const BUSY: u32 = 2;
const NOT_OPERATIONAL: u32 = 3;
const STOPPED: u32 = 0x40;
const CHECK_STOP: u32 = 0x10;

pub(super) fn discover(protocol: &mut Protocol) -> Result<(), Stop> {
    let bsp = arch::cpu_address();
    protocol.bsp_cpu_addr = bsp;
    for address in 0..=u16::MAX {
        let mut evidence = CpuEvidence::FALLBACK;
        let state = if address == bsp {
            CpuState::ONLINE
        } else {
            let (condition, status) = sense(address);
            match condition {
                NOT_OPERATIONAL => continue,
                BUSY => return Err(Stop::Cpu),
                STATUS_STORED if status & (STOPPED | CHECK_STOP) == STOPPED => CpuState::STOPPED,
                _ => CpuState::UNKNOWN,
            }
        };
        if address != bsp {
            evidence |= CpuEvidence::SIGP;
        }
        let record = protocol
            .cpu_map
            .get_mut(protocol.cpu_count as usize)
            .ok_or(Stop::Cpu)?;
        *record = CpuInfo {
            cpu_addr: address,
            kind: CpuType::UNKNOWN,
            state,
            topology_evidence: evidence,
            capacity: 100,
            ..CpuInfo::ZERO
        };
        protocol.cpu_count += 1;
    }
    protocol.flags |= ProtocolFlags::SMP;
    Ok(())
}

fn sense(address: u16) -> (u32, u32) {
    for _ in 0..RETRIES {
        let result = arch::sense(address);
        if result.0 != BUSY {
            return result;
        }
        core::hint::spin_loop();
    }
    (BUSY, 0)
}
