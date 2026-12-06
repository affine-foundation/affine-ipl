// SPDX-License-Identifier: Apache-2.0

use affine_ipl::protocol::{Protocol, ProtocolFlags, SystemInfo};
use affine_uf::machine::{CpuEvidence, CpuType};

use super::arch;

#[repr(C, align(4096))]
struct Block([u8; 4096]);

pub(super) fn detect(protocol: &mut Protocol) {
    let mut block = Block([0; 4096]);
    let info = &mut protocol.sysinfo;
    if arch::system_info(&mut block.0, 1, 1, 1) == 0 {
        machine(info, &block.0);
        protocol.flags |= ProtocolFlags::SYSINFO;
    }
    block.0.fill(0);
    if arch::system_info(&mut block.0, 1, 2, 2) == 0 {
        let bytes = &block.0;
        info.nominal_cap = word(bytes, 24);
        info.secondary_cap = word(bytes, 28);
        info.capability = word(bytes, 32);
        info.cpus_total = halfword(bytes, 36);
        info.cpus_configured = halfword(bytes, 38);
        info.cpus_standby = halfword(bytes, 40);
        info.cpus_reserved = halfword(bytes, 42);
    }
    block.0.fill(0);
    if arch::system_info(&mut block.0, 2, 2, 2) == 0 {
        partition(info, &block.0);
    }
    block.0.fill(0);
    if arch::system_info(&mut block.0, 15, 1, 2) == 0 {
        topology(protocol, &block.0);
    }
}

fn machine(info: &mut SystemInfo, bytes: &[u8]) {
    text(&mut info.manufacturer, &bytes[32..48]);
    text(&mut info.sys_type, &bytes[48..52]);
    text(&mut info.model_capacity, &bytes[64..80]);
    text(&mut info.sequence, &bytes[80..96]);
    text(&mut info.plant, &bytes[96..100]);
    text(&mut info.model, &bytes[100..116]);
    text(&mut info.model_perm_cap, &bytes[116..132]);
    text(&mut info.model_temp_cap, &bytes[132..148]);
    info.model_cap_rating = word(bytes, 148);
    info.model_perm_cap_rating = word(bytes, 152);
    info.model_temp_cap_rating = word(bytes, 156);
    info.typepct.copy_from_slice(&bytes[160..165]);
    info.ncr = word(bytes, 168);
    info.npr = word(bytes, 172);
    info.ntr = word(bytes, 176);
    text(&mut info.model_var_cap, &bytes[184..200]);
    info.model_var_cap_rating = word(bytes, 200);
    info.nvr = word(bytes, 204);
}

fn partition(info: &mut SystemInfo, bytes: &[u8]) {
    info.lpar_number = halfword(bytes, 32);
    info.lpar_characteristics = bytes[35];
    text(&mut info.lpar_name, &bytes[44..52]);
    info.lpar_caf = word(bytes, 52);
    info.lpar_mt_installed = bytes[64] >> 7;
    info.lpar_mt_stid = bytes[64] & 31;
    info.lpar_mt_gtid = bytes[65] & 31;
    info.lpar_cpus_dedicated = halfword(bytes, 72);
    info.lpar_cpus_shared = halfword(bytes, 74);
    info.lpar_vsne = bytes[79];
    info.lpar_uuid.copy_from_slice(&bytes[80..96]);
}

fn topology(protocol: &mut Protocol, block: &[u8; 4096]) {
    let length = usize::from(halfword(block, 2));
    let Some(mut entries) = block.get(16..length) else {
        return;
    };
    if !valid_topology(entries) {
        return;
    }
    let cpus = &mut protocol.cpu_map[..protocol.cpu_count as usize];
    let mut containers = [0u8; 5];
    let mut core = 0;
    while let Some(level) = entries.first().copied() {
        if level > 0 {
            let level = usize::from(level - 1);
            containers[..level].fill(0);
            containers[level] = entries[7].saturating_sub(1);
            entries = &entries[8..];
            continue;
        }

        let engine = match entries[5] {
            0 => CpuType::CP,
            2 => CpuType::ZAAP,
            3 => CpuType::IFL,
            4 => CpuType::ICF,
            5 => CpuType::ZIIP,
            _ => CpuType::UNKNOWN,
        };
        let origin = halfword(entries, 6);
        let mask = u64::from_be_bytes(entries[8..16].try_into().expect("validated topology"));
        for bit in 0..64 {
            if mask & (1 << (63 - bit)) == 0 {
                continue;
            }
            if let Some(address) = origin.checked_add(bit)
                && let Ok(index) = cpus.binary_search_by_key(&address, |cpu| cpu.cpu_addr)
            {
                let cpu = &mut cpus[index];
                cpu.kind = engine;
                cpu.socket_id = containers[0];
                cpu.book_id = containers[1];
                cpu.drawer_id = containers[2];
                cpu.core_id = core;
                cpu.topology_evidence.remove(CpuEvidence::FALLBACK);
                cpu.topology_evidence.insert(CpuEvidence::STSI);
            }
        }
        core = core.wrapping_add(1);
        entries = &entries[16..];
    }
}

fn valid_topology(mut entries: &[u8]) -> bool {
    while let Some(level) = entries.first() {
        let length = if *level == 0 { 16 } else { 8 };
        if *level > 5 || entries.len() < length {
            return false;
        }
        entries = &entries[length..];
    }
    true
}

fn text(out: &mut [u8], input: &[u8]) {
    let length = input
        .iter()
        .rposition(|byte| *byte != 0x40)
        .map_or(0, |i| i + 1);
    for (target, byte) in out.iter_mut().zip(&input[..length]) {
        *target = match byte {
            0xc1..=0xc9 => b'A' + (byte - 0xc1),
            0xd1..=0xd9 => b'J' + (byte - 0xd1),
            0xe2..=0xe9 => b'S' + (byte - 0xe2),
            0x81..=0x89 => b'a' + (byte - 0x81),
            0x91..=0x99 => b'j' + (byte - 0x91),
            0xa2..=0xa9 => b's' + (byte - 0xa2),
            0xf0..=0xf9 => b'0' + (byte - 0xf0),
            0x40 => b' ',
            0x4b => b'.',
            0x60 => b'-',
            _ => b'?',
        };
    }
}

fn halfword(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes(bytes[offset..offset + 2].try_into().expect("STSI halfword"))
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("STSI word"))
}
