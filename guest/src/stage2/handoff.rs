// SPDX-License-Identifier: Apache-2.0

use affine_ipl::protocol::{
    MemRegion, MemType, Protocol, ProtocolFlags, SclpInfo, ZXFL_LOADER_MAJOR, ZXFL_LOADER_MINOR,
    ZXFL_MAGIC, ZXFL_MEM_MAP_MAX, ZXFL_VERSION_4,
};

use super::{
    HHDM_START, Stop, arch, cpu,
    dat::Dat,
    image::{Images, Parmfile},
    machine::Storage,
};

const LOW_STORAGE_END: u64 = 2 << 20;
const LOADER_RESERVED_START: u64 = 1 << 20;

pub(super) fn enter(
    subchannel: u32,
    storage: &Storage,
    storage_end: u64,
    parms: &Parmfile,
    images: &Images,
    dat: Dat,
) -> Result<core::convert::Infallible, Stop> {
    let mut protocol = Protocol::ZERO;
    let mut memory = [MemRegion::default(); ZXFL_MEM_MAP_MAX];
    let mut count = 0;
    let image_start = images.start.max(LOW_STORAGE_END);
    let image_end = images.end.max(LOW_STORAGE_END);
    let ranges = [
        (0, LOADER_RESERVED_START, MemType::RESERVED),
        (LOADER_RESERVED_START, LOW_STORAGE_END, MemType::LOADER),
        (LOW_STORAGE_END, image_start, MemType::USABLE),
        (image_start, image_end, MemType::KERNEL),
        (image_end, dat.pool_start, MemType::USABLE),
        (dat.pool_start, dat.pool_end, MemType::LOADER),
        (dat.pool_end, storage_end, MemType::USABLE),
    ];

    for (start, end, kind) in ranges {
        if start > end || end > storage_end {
            return Err(Stop::Dat);
        }
        if start == end {
            continue;
        }
        memory[count] = MemRegion {
            base: start,
            length: end - start,
            kind,
            numa_node: 0,
            _pad: [0; 3],
        };
        count += 1;
        if matches!(kind, MemType::KERNEL | MemType::USABLE) {
            protocol.mem_total_bytes += end - start;
        }
    }

    protocol.magic = ZXFL_MAGIC;
    protocol.version = ZXFL_VERSION_4;
    protocol.flags = ProtocolFlags::MEM_MAP | ProtocolFlags::CMDLINE | ProtocolFlags::LOWCORE;
    protocol.loader_major = ZXFL_LOADER_MAJOR;
    protocol.loader_minor = ZXFL_LOADER_MINOR;
    protocol.ipl_schid = subchannel;
    protocol.ipl_dev_type = 0x3390;
    protocol.kernel_phys_start = images.start;
    protocol.kernel_phys_end = images.end;
    protocol.kernel_entry = images.nucleus.entry;
    protocol.mem_map_addr = HHDM_START + memory.as_ptr().addr() as u64;
    protocol.mem_map_count = count as u32;
    protocol.mem_detect_source = storage.source;
    protocol.hhdm_phys_coverage_end = dat.coverage;
    protocol.lowcore_phys = dat.pool_start;
    protocol.cmdline_addr = HHDM_START + parms.as_bytes().as_ptr().addr() as u64;
    protocol.cmdline_len = (parms.as_bytes().len() - 1) as u32;
    protocol.cr0_snapshot = dat.cr0;
    protocol.cr1_snapshot = dat.asce;
    protocol.cr13_snapshot = dat.asce;
    protocol.pgtbl_pool_end = dat.pool_end;
    protocol.modules = images.modules;
    protocol.module_count = images.module_count as u32;
    if let Some(sclp) = &storage.sclp {
        protocol.sclp_info_addr = HHDM_START + (sclp as *const SclpInfo).addr() as u64;
        protocol.flags |= ProtocolFlags::SCLP;
    }
    cpu::discover(&mut protocol)?;
    super::stsi::detect(&mut protocol);
    if let Some(tod) = arch::clock() {
        protocol.tod_boot = tod;
        protocol.flags |= ProtocolFlags::TOD;
    }

    // Stage 2 retains ownership of the complete stack below 1 MiB through
    // the transfer. The kernel validates and reserves every referenced range.
    let hhdm = affine_uf::address::Hhdm::new(HHDM_START, dat.coverage).map_err(|_| Stop::Dat)?;
    let validated = protocol.validate(hhdm).map_err(|_| Stop::Dat)?;
    validated
        .validate_memory_map(&memory[..count])
        .map_err(|_| Stop::Dat)?;
    let address = HHDM_START + (&protocol as *const Protocol).addr() as u64;
    unsafe {
        arch::set_control::<0>(dat.cr0);
        arch::set_control::<1>(dat.asce);
        arch::set_control::<13>(dat.asce);
        arch::enter(dat.pool_start as u32, protocol.kernel_entry, address)
    }
}
