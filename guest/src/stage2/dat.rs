// SPDX-License-Identifier: Apache-2.0

//! Initial DAT tables for the identity alias and the nucleus HHDM.

use super::{HHDM_START, Stop, arch, image::Images};
use core::{cell::UnsafeCell, ptr, slice};

const PAGE: u64 = 1 << 12;
const SEGMENT: u64 = 1 << 20;
const TABLE_ENTRIES: usize = 2048;
const PAGES_PER_SEGMENT: usize = (SEGMENT / PAGE) as usize;
const TABLE_BYTES: u64 = 16384;
const LENGTH: u64 = 3;
const PREFIX_BYTES: u64 = 8192;
const PREFIX_LIMIT: u64 = 1 << 31;
const PREFERRED_POOL_START: u64 = 32 << 20;
const SEGMENT_TABLE_COVERAGE: u64 = SEGMENT * TABLE_ENTRIES as u64;
const REGION3_TABLE_COVERAGE: u64 = SEGMENT_TABLE_COVERAGE * TABLE_ENTRIES as u64;

const INVALID: u64 = 0x20;
const FIRST: u64 = 0x0c;
const SECOND: u64 = 0x08;
const THIRD: u64 = 0x04;
const LARGE: u64 = 0x400;
const RO: u64 = 0x200;
const NO_EXECUTE: u64 = 0x100;
const CR0_EDAT: u64 = 1 << (63 - 40);
const CR0_IEP: u64 = 1 << (63 - 43);
const CR0_SECONDARY_ASCE: u64 = 1 << (63 - 29);

#[repr(C, align(16384))]
struct RootTables(UnsafeCell<[[u64; TABLE_ENTRIES]; 3]>);

// Stage 2 runs on the IPL CPU while the other CPUs are stopped.
unsafe impl Sync for RootTables {}

static ROOTS: RootTables = RootTables(UnsafeCell::new([[0; TABLE_ENTRIES]; 3]));

pub(super) struct Dat {
    pub(super) pool_start: u64,
    pub(super) pool_end: u64,
    pub(super) coverage: u64,
    pub(super) asce: u64,
    pub(super) cr0: u64,
}

impl Dat {
    pub(super) fn prepare(images: &Images, storage_end: u64) -> Result<Self, Stop> {
        let facility = arch::facilities();
        let edat = facility[0] & (1 << (63 - 8)) != 0;
        let iep = facility[2] & (1 << (63 - (130 - 128))) != 0;
        let nx = if iep { NO_EXECUTE } else { 0 };
        let coverage = storage_end
            .checked_next_multiple_of(SEGMENT_TABLE_COVERAGE)
            .ok_or(Stop::Dat)?;
        let segment_tables = coverage / SEGMENT_TABLE_COVERAGE;
        let region_tables = coverage.div_ceil(REGION3_TABLE_COVERAGE);
        let r2_alias = ((HHDM_START >> 42) & 0x7ff) as usize;
        if region_tables as usize > TABLE_ENTRIES - r2_alias {
            return Err(Stop::Dat);
        }
        let first_image_segment = images.start / SEGMENT;
        let last_image_segment = (images.end - 1) / SEGMENT;
        let page_tables = if edat {
            last_image_segment - first_image_segment + 1 + u64::from(first_image_segment != 0)
        } else {
            coverage / SEGMENT
        };
        let region_bytes = (1 + segment_tables + region_tables) * TABLE_BYTES;
        let table_bytes = region_bytes + page_tables * PAGES_PER_SEGMENT as u64 * 8;
        let pool_bytes = table_bytes.next_multiple_of(PAGE);

        let floor = images.end.max(2 * SEGMENT);
        let ceiling = storage_end.min(PREFIX_LIMIT);
        let pool_start = find_pool(floor.max(PREFERRED_POOL_START), ceiling, pool_bytes)
            .or_else(|| find_pool(floor, ceiling, pool_bytes))
            .ok_or(Stop::Dat)?;
        let pool_end = pool_start + pool_bytes;

        // Both roots point at the same lower tables, so every storage alias
        // inherits the same page permissions.
        let [root, identity, high] = unsafe { &mut *ROOTS.0.get() };
        root.fill(INVALID | LENGTH | FIRST);
        identity.fill(INVALID | LENGTH | SECOND);
        high.fill(INVALID | LENGTH | SECOND);
        root[0] = identity.as_ptr().addr() as u64 | LENGTH | FIRST;
        root[((HHDM_START >> 53) & 0x7ff) as usize] = high.as_ptr().addr() as u64 | LENGTH | FIRST;

        let mut regions = Pool {
            next: pool_start + TABLE_BYTES,
            end: pool_start + region_bytes,
        };
        let mut pages = Pool {
            next: regions.end,
            end: pool_start + table_bytes,
        };
        for region_index in 0..region_tables as usize {
            let (address, region) = regions.table::<TABLE_ENTRIES>(INVALID | LENGTH | THIRD)?;
            identity[region_index] = address | LENGTH | SECOND;
            high[r2_alias + region_index] = address | LENGTH | SECOND;
            let base = region_index as u64 * REGION3_TABLE_COVERAGE;
            let entries = (coverage - base).min(REGION3_TABLE_COVERAGE) / SEGMENT_TABLE_COVERAGE;
            for (index, region_entry) in region[..entries as usize].iter_mut().enumerate() {
                let (address, segments) = regions.table::<TABLE_ENTRIES>(INVALID)?;
                *region_entry = address | LENGTH | THIRD;
                let segment_base = base + index as u64 * SEGMENT_TABLE_COVERAGE;
                for (index, segment) in segments.iter_mut().enumerate() {
                    let physical = segment_base + index as u64 * SEGMENT;
                    let image_segment =
                        (first_image_segment..=last_image_segment).contains(&(physical / SEGMENT));
                    if edat && physical != 0 && !image_segment {
                        *segment = physical | LARGE | nx;
                    } else {
                        // Base-page translation applies prefixing to real
                        // addresses zero through 8191.
                        let (address, entries) = pages.table::<PAGES_PER_SEGMENT>(0)?;
                        *segment = address;
                        for (index, pte) in entries.iter_mut().enumerate() {
                            let page = physical + index as u64 * PAGE;
                            let section = images.nucleus.ranges().find(|range| {
                                (range.physical_start..range.physical_end).contains(&page)
                            });
                            let protection = section.map_or(nx, |range| {
                                (if range.writable { 0 } else { RO })
                                    | if range.executable { 0 } else { nx }
                            });
                            *pte = page | protection;
                        }
                    }
                }
            }
        }
        if regions.next != regions.end || pages.next != pages.end {
            return Err(Stop::Dat);
        }

        // Both ranges were reserved above. Install disabled-wait PSWs in the
        // new prefix before enabling it.
        let prefix = ptr::with_exposed_provenance_mut::<u64>(pool_start as usize);
        let lowcore = unsafe {
            ptr::write_bytes(prefix, 0, (PREFIX_BYTES / 8) as usize);
            slice::from_raw_parts_mut(prefix, (PREFIX_BYTES / 8) as usize)
        };
        for (slot, psw) in lowcore[0x1a0 / 8..0x200 / 8]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            *psw = [arch::MODE64 | arch::WAIT, 0xaff2_0300 + slot as u64];
        }

        let mut cr0 = arch::control::<0>() & !(CR0_EDAT | CR0_IEP | CR0_SECONDARY_ASCE);
        if edat {
            cr0 |= CR0_EDAT;
        }
        if iep {
            cr0 |= CR0_IEP;
        }
        let asce = root.as_ptr().addr() as u64 | FIRST | LENGTH;
        Ok(Self {
            pool_start,
            pool_end,
            coverage,
            asce,
            cr0,
        })
    }
}

fn find_pool(floor: u64, ceiling: u64, size: u64) -> Option<u64> {
    let mut start = floor.checked_next_multiple_of(TABLE_BYTES)?;
    while start <= ceiling && size <= ceiling - start {
        if let Some(blocked) = (start..start + size)
            .step_by(PAGE as usize)
            .find(|page| !arch::writable(*page))
        {
            start = (blocked + PAGE).next_multiple_of(TABLE_BYTES);
        } else {
            return Some(start);
        }
    }
    None
}

// The two arenas cover disjoint ranges of the probed DAT reservation.
// A table consumes its range before callers can allocate the next table.
struct Pool {
    next: u64,
    end: u64,
}

impl Pool {
    fn table<const ENTRIES: usize>(
        &mut self,
        initial: u64,
    ) -> Result<(u64, &'static mut [u64; ENTRIES]), Stop> {
        let bytes = (ENTRIES * size_of::<u64>()) as u64;
        let address = self.next;
        if bytes > self.end - address || !address.is_multiple_of(bytes) {
            return Err(Stop::Dat);
        }
        self.next += bytes;
        let pointer = ptr::with_exposed_provenance_mut::<[u64; ENTRIES]>(address as usize);
        let table = unsafe {
            pointer.write([initial; ENTRIES]);
            &mut *pointer
        };
        Ok((address, table))
    }
}
