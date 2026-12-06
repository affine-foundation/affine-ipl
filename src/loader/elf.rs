// SPDX-License-Identifier: Apache-2.0

//! The subset of big-endian ELF64 required for the two statically linked IPL stages.

const ELF_HEADER_BYTES: usize = 64;
const PROGRAM_HEADER_BYTES: usize = 56;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: usize = 2;
const PT_INTERP: usize = 3;
const PF_X: u32 = 1;
const PF_W: u32 = 2;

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
