// SPDX-License-Identifier: Apache-2.0

use affine_ipl::{
    loader::{
        ReadAt,
        ckd::{Error as CkdError, ReadRecord, Volume},
        elf::{NucleusPlan, PlanError},
    },
    protocol::{SysModule, ZXFL_MODULES_MAX},
};
use core::{ptr, slice, str};

use super::{Stop, arch};

const PAGE_BYTES: u64 = 4096;
const COMMAND_BYTES: usize = 512;
const MIN_STORAGE: u64 = 2 << 20;
const MAX_STORAGE: u64 = 16 << 40;
const NUCLEUS: &str = "CORE.ZXF.NUCLEUS";
const PARMFILE: &str = "ETC.ZXF.PARM";

pub(super) struct Parmfile {
    length: usize,
    bytes: [u8; COMMAND_BYTES],
}

impl Parmfile {
    pub(super) fn read<R: ReadRecord>(volume: &mut Volume<R>) -> Result<Self, Stop> {
        let mut file = Self {
            length: 0,
            bytes: [0; COMMAND_BYTES],
        };
        let mut dataset = match volume.dataset(PARMFILE) {
            Ok(dataset) => dataset,
            Err(CkdError::Missing) => return Ok(file),
            Err(_) => return Err(Stop::Parmfile),
        };
        let count = dataset.len().min(COMMAND_BYTES as u64) as usize;
        dataset
            .read_exact_at(0, &mut file.bytes[..count])
            .map_err(|_| Stop::Parmfile)?;
        let end = file.bytes[..count]
            .iter()
            .position(|byte| matches!(byte, b'\0' | b'\r' | b'\n'))
            .unwrap_or(count);
        if end >= COMMAND_BYTES || !file.bytes[..end].is_ascii() {
            return Err(Stop::Parmfile);
        }
        file.bytes[end..].fill(0);
        file.length = end;
        Ok(file)
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length + 1]
    }

    fn words(&self) -> impl Iterator<Item = &str> {
        str::from_utf8(&self.bytes[..self.length])
            .expect("ASCII parmfile")
            .split_ascii_whitespace()
    }

    pub(super) fn storage_limit(&self, installed: u64) -> Result<u64, Stop> {
        let mut sizes = self.words().filter_map(|arg| arg.strip_prefix("syssize="));
        let limit = if let Some(value) = sizes.next() {
            if sizes.next().is_some() {
                return Err(Stop::Parmfile);
            }
            let (digits, multiplier) = match value.as_bytes().last() {
                Some(b'G' | b'g') => (&value[..value.len() - 1], 1 << 30),
                Some(b'M' | b'm') => (&value[..value.len() - 1], 1 << 20),
                _ => (value, 1 << 20),
            };
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(Stop::Parmfile);
            }
            let bytes = digits
                .parse::<u64>()
                .ok()
                .and_then(|value| value.checked_mul(multiplier))
                .ok_or(Stop::Parmfile)?;
            if bytes == 0 {
                installed
            } else {
                installed.min(bytes)
            }
        } else {
            installed
        };
        if !(MIN_STORAGE..=MAX_STORAGE).contains(&limit) || !limit.is_multiple_of(PAGE_BYTES) {
            return Err(Stop::Storage);
        }
        Ok(limit)
    }

    fn module_names(&self) -> impl Iterator<Item = &str> {
        self.words()
            .filter_map(|arg| arg.strip_prefix("sysmodule="))
            .flat_map(|names| names.split(','))
    }
}

pub(super) struct Images {
    pub(super) nucleus: NucleusPlan,
    pub(super) start: u64,
    pub(super) end: u64,
    pub(super) modules: [SysModule; ZXFL_MODULES_MAX],
    pub(super) module_count: usize,
}

impl Images {
    pub(super) fn load<R: ReadRecord>(
        volume: &mut Volume<R>,
        parms: &Parmfile,
        storage_end: u64,
    ) -> Result<Self, Stop> {
        let nucleus = {
            let mut dataset = volume.dataset(NUCLEUS).map_err(|_| Stop::NucleusDataset)?;
            NucleusPlan::read(&mut dataset, super::HHDM_START, storage_end).map_err(
                |err| match err {
                    PlanError::Read(_) => Stop::ReadImage,
                    PlanError::Elf(_) => Stop::InvalidImage,
                },
            )?
        };

        let start = nucleus
            .ranges()
            .map(|range| range.physical_start)
            .min()
            .ok_or(Stop::InvalidImage)?;
        let mut end = nucleus
            .ranges()
            .map(|range| range.physical_end)
            .max()
            .ok_or(Stop::InvalidImage)?;
        let mut modules = [SysModule::ZERO; ZXFL_MODULES_MAX];
        let mut module_count = 0;
        for name in parms.module_names() {
            if [NUCLEUS, PARMFILE, "CORE.ZXFL01.SYS"].contains(&name)
                || modules[..module_count]
                    .iter()
                    .any(|module| module.name_str() == Some(name))
            {
                return Err(Stop::Module);
            }
            let module = modules.get_mut(module_count).ok_or(Stop::Module)?;
            if name.is_empty() || name.len() >= module.name.len() {
                return Err(Stop::Module);
            }
            let dataset = volume.dataset(name).map_err(|_| Stop::Module)?;
            module.name[..name.len()].copy_from_slice(name.as_bytes());
            module.phys_start = end;
            module.size_bytes = dataset.len();
            end = end
                .checked_add(dataset.len())
                .and_then(|end| end.checked_next_multiple_of(PAGE_BYTES))
                .filter(|end| *end <= storage_end)
                .ok_or(Stop::Storage)?;
            module_count += 1;
        }

        // Validate every destination page before the first write. The loader
        // executes and keeps its stack below the nucleus load floor.
        for page in (start..end).step_by(PAGE_BYTES as usize) {
            if !arch::writable(page) {
                return Err(Stop::Storage);
            }
        }

        let mut dataset = volume.dataset(NUCLEUS).map_err(|_| Stop::NucleusDataset)?;
        let checked = NucleusPlan::read(&mut dataset, super::HHDM_START, storage_end)
            .map_err(|_| Stop::ReadImage)?;
        if checked != nucleus {
            return Err(Stop::InvalidImage);
        }
        for range in nucleus.ranges() {
            // Ranges were checked for overlap, storage access, and end bounds.
            unsafe {
                write_image(
                    &mut dataset,
                    range.file_offset,
                    range.physical_start,
                    range.physical_end,
                    range.file_bytes,
                )
            }
            .map_err(|_| Stop::ReadImage)?;
        }

        for (name, module) in parms.module_names().zip(&modules[..module_count]) {
            let mut dataset = volume.dataset(name).map_err(|_| Stop::Module)?;
            if dataset.len() != module.size_bytes {
                return Err(Stop::Module);
            }
            let unrounded = module.phys_start + module.size_bytes;
            let limit = unrounded.next_multiple_of(PAGE_BYTES);
            // Module storage was planned above and lies after the nucleus.
            unsafe { write_image(&mut dataset, 0, module.phys_start, limit, module.size_bytes) }
                .map_err(|_| Stop::Module)?;
        }
        Ok(Self {
            nucleus,
            start,
            end,
            modules,
            module_count,
        })
    }
}

/// The caller owns the complete real-storage range and has probed its pages.
unsafe fn write_image<R: ReadAt>(
    image: &mut R,
    offset: u64,
    start: u64,
    end: u64,
    initialized: u64,
) -> Result<(), R::Error> {
    // Initialize the full destination before constructing a slice over it.
    let address = ptr::with_exposed_provenance_mut(start as usize);
    unsafe { ptr::write_bytes(address, 0, (end - start) as usize) };
    let target = unsafe { slice::from_raw_parts_mut(address, initialized as usize) };
    image.read_exact_at(offset, target)
}
