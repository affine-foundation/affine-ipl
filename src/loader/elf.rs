// SPDX-License-Identifier: Apache-2.0

//! The subset of big-endian ELF64 required for the two statically linked IPL stages.

const ELF_HEADER_BYTES: usize = 64;
const PROGRAM_HEADER_BYTES: usize = 56;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: usize = 2;
const PT_INTERP: usize = 3;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;
const PAGE_BYTES: u64 = 4096;

pub const STAGE2_BASE: usize = 0x20000;
pub const NUCLEUS_FLOOR: usize = 0x100000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Header,
    ProgramHeaders,
    Dynamic,
    Segment,
    Overlap,
    Entry,
    Storage,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Header => "expected a big-endian static s390x ELF64 executable",
            Self::ProgramHeaders => "invalid ELF program-header table",
            Self::Dynamic => "ELF requests a dynamic linker or dynamic relocations",
            Self::Segment => "invalid ELF load segment",
            Self::Overlap => "overlapping ELF load segments",
            Self::Entry => "invalid IPL entry or IPL PSW",
            Self::Storage => "stage exceeds its IPL storage layout",
        })
    }
}

impl core::error::Error for Error {}

#[derive(Clone, Copy, Debug)]
pub enum Stage {
    First,
    Second,
}

pub struct Image<'a> {
    entry: usize,
    headers: &'a [[u8; PROGRAM_HEADER_BYTES]],
    bytes: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct Segment<'a> {
    pub address: usize,
    pub memory_end: usize,
    pub initialized: &'a [u8],
    pub executable: bool,
}

impl<'a> Image<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        let Header {
            entry,
            offset,
            count,
        } = Header::parse(bytes)?;
        let header_bytes =
            slice(bytes, offset, count * PROGRAM_HEADER_BYTES).ok_or(Error::ProgramHeaders)?;
        let (headers, _) = header_bytes.as_chunks::<PROGRAM_HEADER_BYTES>();
        let image = Self {
            entry,
            headers,
            bytes,
        };

        for (index, header) in headers.iter().enumerate() {
            if matches!(number::<4>(header, 0), Some(PT_DYNAMIC | PT_INTERP)) {
                return Err(Error::Dynamic);
            }
            let Some(segment) = image.segment(header)? else {
                continue;
            };
            for prior in &headers[..index] {
                if let Some(prior) = image.segment(prior)?
                    && segment.address < prior.memory_end
                    && prior.address < segment.memory_end
                {
                    return Err(Error::Overlap);
                }
            }
        }
        if entry % 2 != 0
            || !image.segments().any(|s| {
                s.executable && entry >= s.address && entry < s.address + s.initialized.len()
            })
        {
            return Err(Error::Entry);
        }
        Ok(image)
    }

    pub fn segments(&self) -> impl Iterator<Item = Segment<'a>> + '_ {
        self.headers
            .iter()
            .filter_map(|header| self.segment(header).expect("validated ELF program header"))
    }

    /// Check the linked footprint and return the initialized address range.
    pub fn stage_range(&self, stage: Stage) -> Result<core::ops::Range<usize>, Error> {
        let (start, ceiling) = match stage {
            Stage::First => (0, STAGE2_BASE),
            Stage::Second => (STAGE2_BASE, NUCLEUS_FLOOR),
        };
        if self.entry != start {
            return Err(Error::Entry);
        }
        let mut end = start;
        for segment in self.segments() {
            if segment.address < start || segment.memory_end > ceiling {
                return Err(Error::Storage);
            }
            if !segment.initialized.is_empty() {
                end = end.max(segment.address + segment.initialized.len());
            }
        }
        if matches!(stage, Stage::First) {
            let first = self
                .segments()
                .find(|s| s.address == 0)
                .ok_or(Error::Entry)?;
            let origin = number::<4>(first.initialized, 4).ok_or(Error::Entry)?;
            if number::<4>(first.initialized, 0) != Some(0x0008_0000) || origin & 0x8000_0000 == 0 {
                return Err(Error::Entry);
            }
            let code = origin & 0x7fff_ffff;
            if code < 0x2000
                || code % 2 != 0
                || !self.segments().any(|s| {
                    s.executable && code >= s.address && code < s.address + s.initialized.len()
                })
            {
                return Err(Error::Entry);
            }
            for segment in self.segments() {
                let protected_start = segment.address.max(8);
                let protected_end = (segment.address + segment.initialized.len()).min(0x2000);
                if protected_start < protected_end
                    && segment.initialized
                        [protected_start - segment.address..protected_end - segment.address]
                        .iter()
                        .any(|byte| *byte != 0)
                {
                    return Err(Error::Storage);
                }
            }
        }
        Ok(start..end)
    }

    fn segment(&self, header: &[u8]) -> Result<Option<Segment<'a>>, Error> {
        if number::<4>(header, 0) != Some(PT_LOAD as usize) {
            return Ok(None);
        }
        let field = |offset| number::<8>(header, offset).ok_or(Error::Segment);
        let flags = number::<4>(header, 4).ok_or(Error::Segment)? as u32;
        let offset = field(8)?;
        let address = field(16)?;
        let file_bytes = field(32)?;
        let memory_bytes = field(40)?;
        if field(24)? != address
            || file_bytes > memory_bytes
            || flags & (PF_X | PF_W) == (PF_X | PF_W)
        {
            return Err(Error::Segment);
        }
        if memory_bytes == 0 {
            return Ok(None);
        }
        let memory_end = address.checked_add(memory_bytes).ok_or(Error::Segment)?;
        let initialized = slice(self.bytes, offset, file_bytes).ok_or(Error::Segment)?;
        Ok(Some(Segment {
            address,
            memory_end,
            initialized,
            executable: flags & PF_X != 0,
        }))
    }
}

fn slice(bytes: &[u8], offset: usize, length: usize) -> Option<&[u8]> {
    bytes.get(offset..)?.get(..length)
}

fn number<const N: usize>(bytes: &[u8], offset: usize) -> Option<usize> {
    let mut data = [0; 8];
    data[8 - N..].copy_from_slice(slice(bytes, offset, N)?);
    usize::try_from(u64::from_be_bytes(data)).ok()
}

struct Header {
    entry: usize,
    offset: usize,
    count: usize,
}

impl Header {
    fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if !bytes.starts_with(b"\x7fELF\x02\x02\x01")
            || number::<2>(bytes, 16) != Some(2)
            || number::<2>(bytes, 18) != Some(22)
            || number::<4>(bytes, 20) != Some(1)
            || number::<2>(bytes, 52) != Some(ELF_HEADER_BYTES)
            || number::<2>(bytes, 54) != Some(PROGRAM_HEADER_BYTES)
        {
            return Err(Error::Header);
        }
        let entry = number::<8>(bytes, 24).ok_or(Error::Entry)?;
        let offset = number::<8>(bytes, 32).ok_or(Error::ProgramHeaders)?;
        let count = number::<2>(bytes, 56).ok_or(Error::ProgramHeaders)?;
        if offset < ELF_HEADER_BYTES || !(1..=64).contains(&count) {
            return Err(Error::ProgramHeaders);
        }
        Ok(Self {
            entry,
            offset,
            count,
        })
    }
}

#[derive(Debug)]
pub enum PlanError<E> {
    Read(E),
    Elf(Error),
}

impl<E> From<Error> for PlanError<E> {
    fn from(error: Error) -> Self {
        Self::Elf(error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoadRange {
    pub physical_start: u64,
    pub physical_end: u64,
    pub file_offset: u64,
    pub file_bytes: u64,
    pub writable: bool,
    pub executable: bool,
}

/// Checked, page-rounded load ranges from a nucleus ELF. Planning reads only
/// metadata and leaves both the source and the destination storage intact.
#[derive(Eq, PartialEq)]
pub struct NucleusPlan {
    pub entry: u64,
    ranges: [Option<LoadRange>; 64],
}

impl NucleusPlan {
    pub fn read<R: super::ReadAt>(
        source: &mut R,
        virtual_base: u64,
        storage_end: u64,
    ) -> Result<Self, PlanError<R::Error>> {
        let mut bytes = [0; ELF_HEADER_BYTES];
        source
            .read_exact_at(0, &mut bytes)
            .map_err(PlanError::Read)?;
        let Header {
            entry,
            offset,
            count,
        } = Header::parse(&bytes)?;
        let entry = entry as u64;
        if !entry.is_multiple_of(2) || entry < virtual_base {
            return Err(Error::Entry.into());
        }
        let mut plan = Self {
            entry,
            ranges: [None; 64],
        };
        let offset = offset as u64;
        if offset > source.len() || (count * PROGRAM_HEADER_BYTES) as u64 > source.len() - offset {
            return Err(Error::ProgramHeaders.into());
        }
        let mut contains_entry = false;
        let mut header = [0; PROGRAM_HEADER_BYTES];
        for index in 0..count {
            source
                .read_exact_at(offset + (index * PROGRAM_HEADER_BYTES) as u64, &mut header)
                .map_err(PlanError::Read)?;
            match number::<4>(&header, 0) {
                Some(PT_DYNAMIC | PT_INTERP) => return Err(Error::Dynamic.into()),
                Some(1) => {}
                _ => continue,
            }
            let field = |offset| {
                number::<8>(&header, offset)
                    .map(|n| n as u64)
                    .ok_or(Error::Segment)
            };
            let file_offset = field(8)?;
            let address = field(16)?;
            let file_bytes = field(32)?;
            let memory_bytes = field(40)?;
            if file_bytes > memory_bytes {
                return Err(Error::Segment.into());
            }
            if memory_bytes == 0 {
                continue;
            }
            let flags = number::<4>(&header, 4).ok_or(Error::Segment)? as u32;
            let start = address.checked_sub(virtual_base).ok_or(Error::Storage)?;
            let size = memory_bytes
                .checked_next_multiple_of(PAGE_BYTES)
                .ok_or(Error::Storage)?;
            let end = start.checked_add(size).ok_or(Error::Storage)?;
            if address != field(24)?
                || flags & PF_R == 0
                || flags & (PF_W | PF_X) == (PF_W | PF_X)
                || file_offset > source.len()
                || file_bytes > source.len() - file_offset
            {
                return Err(Error::Segment.into());
            }
            if !start.is_multiple_of(PAGE_BYTES)
                || start < NUCLEUS_FLOOR as u64
                || end > storage_end
                || virtual_base.checked_add(end).is_none()
            {
                return Err(Error::Storage.into());
            }
            if plan
                .ranges()
                .any(|range| start < range.physical_end && range.physical_start < end)
            {
                return Err(Error::Overlap.into());
            }
            let writable = flags & PF_W != 0;
            let executable = flags & PF_X != 0;
            contains_entry |= executable
                && entry >= address
                && file_bytes >= 2
                && entry - address <= file_bytes - 2;
            plan.ranges[index] = Some(LoadRange {
                physical_start: start,
                physical_end: end,
                file_offset,
                file_bytes,
                writable,
                executable,
            });
        }
        if !contains_entry {
            return Err(Error::Entry.into());
        }
        Ok(plan)
    }

    pub fn ranges(&self) -> impl Iterator<Item = LoadRange> + '_ {
        self.ranges.iter().flatten().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::{super::ReadAt, *};

    struct Source([u8; 8192]);

    impl ReadAt for Source {
        type Error = ();

        fn len(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_exact_at(&mut self, offset: u64, out: &mut [u8]) -> Result<(), ()> {
            out.copy_from_slice(slice(&self.0, offset as usize, out.len()).ok_or(())?);
            Ok(())
        }
    }

    const HHDM: u64 = 0xffff_8000_0000_0000;

    fn nucleus() -> Source {
        let mut file = [0u8; 8192];
        file[..7].copy_from_slice(b"\x7fELF\x02\x02\x01");
        file[16..18].copy_from_slice(&2u16.to_be_bytes());
        file[18..20].copy_from_slice(&22u16.to_be_bytes());
        file[20..24].copy_from_slice(&1u32.to_be_bytes());
        let entry = HHDM + NUCLEUS_FLOOR as u64;
        file[24..32].copy_from_slice(&entry.to_be_bytes());
        file[32..40].copy_from_slice(&64u64.to_be_bytes());
        file[52..54].copy_from_slice(&64u16.to_be_bytes());
        file[54..56].copy_from_slice(&56u16.to_be_bytes());
        file[56..58].copy_from_slice(&1u16.to_be_bytes());

        file[64..68].copy_from_slice(&PT_LOAD.to_be_bytes());
        file[68..72].copy_from_slice(&(PF_R | PF_X).to_be_bytes());
        file[72..80].copy_from_slice(&4096u64.to_be_bytes());
        file[80..88].copy_from_slice(&entry.to_be_bytes());
        file[88..96].copy_from_slice(&entry.to_be_bytes());
        file[96..104].copy_from_slice(&12u64.to_be_bytes());
        file[104..112].copy_from_slice(&64u64.to_be_bytes());
        Source(file)
    }

    #[test]
    fn checks_destination_after_page_rounding() {
        let source = &mut nucleus();
        let ceiling = NUCLEUS_FLOOR as u64 + PAGE_BYTES;
        let plan = NucleusPlan::read(source, HHDM, ceiling).unwrap();
        assert_eq!(plan.ranges().next().unwrap().physical_end, ceiling);
        assert!(matches!(
            NucleusPlan::read(source, HHDM, ceiling - 1),
            Err(PlanError::Elf(Error::Storage))
        ));
    }

    #[test]
    fn rejects_write_execute_and_truncated_payloads() {
        let mut source = nucleus();
        source.0[68..72].copy_from_slice(&(PF_R | PF_W | PF_X).to_be_bytes());
        assert!(matches!(
            NucleusPlan::read(&mut source, HHDM, 2 << 20),
            Err(PlanError::Elf(Error::Segment))
        ));
        let mut source = nucleus();
        source.0[72..80].copy_from_slice(&8190u64.to_be_bytes());
        assert!(matches!(
            NucleusPlan::read(&mut source, HHDM, 2 << 20),
            Err(PlanError::Elf(Error::Segment))
        ));
    }
}
