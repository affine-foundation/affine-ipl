// SPDX-License-Identifier: Apache-2.0

//! Sequential IPL datasets on a standard 3390 volume.

use core::ops::RangeInclusive;

pub const BLOCK_BYTES: usize = 4096;
const BLOCKS_PER_TRACK: u32 = 12;
const HEADS: u32 = 15;
const DSCB_BYTES: usize = 140;
const MAX_EXTENTS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record {
    pub cylinder: u16,
    pub head: u16,
    pub number: u8,
}

#[derive(Clone, Copy)]
pub enum Field {
    Data,
    KeyAndData,
}

/// A completed record read returns the actual byte count. Zero denotes CKD EOF.
pub trait ReadRecord {
    type Error;

    fn read_record(
        &mut self,
        record: Record,
        field: Field,
        out: &mut [u8],
    ) -> Result<usize, Self::Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error<E> {
    Io(E),
    Label,
    Vtoc,
    Name,
    Missing,
    Dataset,
    Extents,
    Bounds,
    Record,
}

#[derive(Clone, Copy)]
struct Extent {
    first: u32,
    last: u32,
}

impl Extent {
    const EMPTY: Self = Self { first: 0, last: 0 };

    fn tracks(self) -> RangeInclusive<u32> {
        self.first..=self.last
    }
}

pub struct Volume<R> {
    io: R,
    tracks: u32,
    vtoc: Extent,
    first_dscb: Record,
    highest_dscb: Record,
    dscbs_per_track: u8,
}

impl<R: ReadRecord> Volume<R> {
    pub fn open(mut io: R) -> Result<Self, Error<R::Error>> {
        let mut label = [0; 80];
        let count = io
            .read_record(at(0, 3), Field::Data, &mut label)
            .map_err(Error::Io)?;
        if count != label.len() || label[..4] != [0xe5, 0xd6, 0xd3, 0xf1] {
            return Err(Error::Label);
        }
        let first_dscb = decode_record(&label[11..16]);
        let descriptor = read_dscb(&mut io, first_dscb)?;
        let cylinders = u32::from(halfword(&descriptor[62..64]));
        if descriptor[44] != 0xf4
            || descriptor[59] != 1
            || u32::from(halfword(&descriptor[64..66])) != HEADS
            || cylinders == 0
        {
            return Err(Error::Vtoc);
        }
        let tracks = cylinders * HEADS;
        let vtoc = decode_extent(&descriptor[105..115], tracks).ok_or(Error::Vtoc)?;
        let highest_dscb = decode_record(&descriptor[45..50]);
        let dscbs_per_track = descriptor[74];
        let first = track(first_dscb, tracks).ok_or(Error::Vtoc)?;
        let highest = track(highest_dscb, tracks).ok_or(Error::Vtoc)?;
        if !vtoc.tracks().contains(&first)
            || !vtoc.tracks().contains(&highest)
            || first > highest
            || first == highest && first_dscb.number > highest_dscb.number
            || first_dscb.number > dscbs_per_track
            || highest_dscb.number > dscbs_per_track
        {
            return Err(Error::Vtoc);
        }
        Ok(Self {
            io,
            tracks,
            vtoc,
            first_dscb,
            highest_dscb,
            dscbs_per_track,
        })
    }

    pub fn dataset(&mut self, name: &str) -> Result<Dataset<'_, R>, Error<R::Error>> {
        let mut key = [0x40; 44];
        if name.is_empty() || name.len() > key.len() {
            return Err(Error::Name);
        }
        for (target, ascii) in key.iter_mut().zip(name.bytes()) {
            *target = match ascii {
                b'A'..=b'I' => 0xc1 + (ascii - b'A'),
                b'J'..=b'R' => 0xd1 + (ascii - b'J'),
                b'S'..=b'Z' => 0xe2 + (ascii - b'S'),
                b'0'..=b'9' => 0xf0 + (ascii - b'0'),
                b'.' => 0x4b,
                _ => return Err(Error::Name),
            };
        }

        let first = track(self.first_dscb, self.tracks).ok_or(Error::Vtoc)?;
        let highest = track(self.highest_dscb, self.tracks).ok_or(Error::Vtoc)?;
        for physical in first..=highest {
            let from = if physical == first {
                self.first_dscb.number
            } else {
                1
            };
            let to = if physical == highest {
                self.highest_dscb.number
            } else {
                self.dscbs_per_track
            };
            for number in from..=to {
                let record = read_dscb(&mut self.io, at(physical, number))?;
                if record[44] == 0xf1 && record[..44] == key {
                    return self.open_dataset(&record);
                }
            }
        }
        Err(Error::Missing)
    }

    fn open_dataset(
        &mut self,
        first: &[u8; DSCB_BYTES],
    ) -> Result<Dataset<'_, R>, Error<R::Error>> {
        let expected = usize::from(first[59]);
        if !(1..=MAX_EXTENTS).contains(&expected)
            || first[82] != 0x40
            || first[84] != 0x90
            || usize::from(halfword(&first[86..88])) != BLOCK_BYTES
            || first[90] != 0
        {
            return Err(Error::Dataset);
        }
        let mut extents = Extents::new(self.tracks);
        extents.add(&first[105..135])?;
        let mut next = decode_record(&first[135..140]);
        let mut seen = [None; MAX_EXTENTS];
        let mut entries = 0;
        while next != at(0, 0) {
            let location = track(next, self.tracks).ok_or(Error::Extents)?;
            if entries == expected
                || seen[..entries].contains(&Some(next))
                || !self.vtoc.tracks().contains(&location)
                || next.number > self.dscbs_per_track
            {
                return Err(Error::Extents);
            }
            seen[entries] = Some(next);
            entries += 1;
            let more = read_dscb(&mut self.io, next)?;
            if more[44] != 0xf3 || more[..4] != [0x03; 4] {
                return Err(Error::Extents);
            }
            extents.add(&more[4..44])?;
            extents.add(&more[45..135])?;
            next = decode_record(&more[135..140]);
        }
        if extents.count != expected {
            return Err(Error::Extents);
        }

        let mut last_track = u32::from(halfword(&first[98..100]));
        if first[61] & 0x08 != 0 {
            last_track |= u32::from(first[104]) << 16;
        }
        let last_record = u32::from(first[100]);
        if !(1..=BLOCKS_PER_TRACK + 1).contains(&last_record) {
            return Err(Error::Dataset);
        }

        let mut block = [0; BLOCK_BYTES];
        let last = extents
            .resolve(last_track, last_record as u8)
            .ok_or(Error::Extents)?;
        let end = self
            .io
            .read_record(last, Field::Data, &mut block)
            .map_err(Error::Io)?;
        let preceding = last_track * BLOCKS_PER_TRACK + last_record - 1;
        let (last_index, last_bytes) = if end == 0 {
            let index = preceding.checked_sub(1).ok_or(Error::Dataset)?;
            let record = extents.resolve_block(index).ok_or(Error::Extents)?;
            let bytes = self
                .io
                .read_record(record, Field::Data, &mut block)
                .map_err(Error::Io)?;
            (index, bytes)
        } else {
            if last_record > BLOCKS_PER_TRACK {
                return Err(Error::Record);
            }
            (preceding, end)
        };
        if !(1..=BLOCK_BYTES).contains(&last_bytes) {
            return Err(Error::Record);
        }

        Ok(Dataset {
            io: &mut self.io,
            extents,
            len: u64::from(last_index) * BLOCK_BYTES as u64 + last_bytes as u64,
            block,
            cached: Some(last_index),
        })
    }
}

struct Extents {
    items: [Extent; MAX_EXTENTS],
    count: usize,
    tracks: u32,
}

impl Extents {
    fn new(tracks: u32) -> Self {
        Self {
            items: [Extent::EMPTY; MAX_EXTENTS],
            count: 0,
            tracks,
        }
    }

    fn add<E>(&mut self, bytes: &[u8]) -> Result<(), Error<E>> {
        for data in bytes.as_chunks::<10>().0 {
            if data[0] == 0 {
                continue;
            }
            let extent = decode_extent(data, self.tracks).ok_or(Error::Extents)?;
            if usize::from(data[1]) != self.count
                || self.count == MAX_EXTENTS
                || self.items[..self.count]
                    .iter()
                    .any(|prior| prior.first <= extent.last && extent.first <= prior.last)
            {
                return Err(Error::Extents);
            }
            self.items[self.count] = extent;
            self.count += 1;
        }
        Ok(())
    }

    fn resolve_block(&self, index: u32) -> Option<Record> {
        self.resolve(
            index / BLOCKS_PER_TRACK,
            (index % BLOCKS_PER_TRACK + 1) as u8,
        )
    }

    fn resolve(&self, mut relative: u32, number: u8) -> Option<Record> {
        for extent in &self.items[..self.count] {
            let tracks = extent.last - extent.first + 1;
            if relative < tracks {
                return Some(at(extent.first + relative, number));
            }
            relative -= tracks;
        }
        None
    }
}

pub struct Dataset<'a, R: ReadRecord> {
    io: &'a mut R,
    extents: Extents,
    len: u64,
    block: [u8; BLOCK_BYTES],
    cached: Option<u32>,
}

impl<R: ReadRecord> super::ReadAt for Dataset<'_, R> {
    type Error = Error<R::Error>;

    fn len(&self) -> u64 {
        self.len
    }

    fn read_exact_at(&mut self, mut offset: u64, mut out: &mut [u8]) -> Result<(), Self::Error> {
        if offset > self.len || out.len() as u64 > self.len - offset {
            return Err(Error::Bounds);
        }
        while !out.is_empty() {
            let index = (offset / BLOCK_BYTES as u64) as u32;
            let within = (offset % BLOCK_BYTES as u64) as usize;
            if self.cached != Some(index) {
                self.cached = None;
                let record = self.extents.resolve_block(index).ok_or(Error::Extents)?;
                let expected = (self.len - u64::from(index) * BLOCK_BYTES as u64)
                    .min(BLOCK_BYTES as u64) as usize;
                if self
                    .io
                    .read_record(record, Field::Data, &mut self.block)
                    .map_err(Error::Io)?
                    != expected
                {
                    return Err(Error::Record);
                }
                self.cached = Some(index);
            }
            let count = out.len().min(BLOCK_BYTES - within);
            out[..count].copy_from_slice(&self.block[within..within + count]);
            out = &mut out[count..];
            offset += count as u64;
        }
        Ok(())
    }
}

fn read_dscb<R: ReadRecord>(
    io: &mut R,
    position: Record,
) -> Result<[u8; DSCB_BYTES], Error<R::Error>> {
    let mut bytes = [0; DSCB_BYTES];
    if io
        .read_record(position, Field::KeyAndData, &mut bytes)
        .map_err(Error::Io)?
        != bytes.len()
    {
        return Err(Error::Vtoc);
    }
    Ok(bytes)
}

fn halfword(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn decode_record(cchhr: &[u8]) -> Record {
    Record {
        cylinder: halfword(cchhr),
        head: halfword(&cchhr[2..]),
        number: cchhr[4],
    }
}

fn decode_extent(bytes: &[u8], tracks: u32) -> Option<Extent> {
    let first = track(
        Record {
            cylinder: halfword(&bytes[2..4]),
            head: halfword(&bytes[4..6]),
            number: 1,
        },
        tracks,
    )?;
    let last = track(
        Record {
            cylinder: halfword(&bytes[6..8]),
            head: halfword(&bytes[8..10]),
            number: 1,
        },
        tracks,
    )?;
    (bytes[0] != 0 && first <= last).then_some(Extent { first, last })
}

fn track(record: Record, limit: u32) -> Option<u32> {
    let result = u32::from(record.cylinder) * HEADS + u32::from(record.head);
    (record.number > 0 && u32::from(record.head) < HEADS && result < limit).then_some(result)
}

fn at(track: u32, number: u8) -> Record {
    Record {
        cylinder: (track / HEADS) as u16,
        head: (track % HEADS) as u16,
        number,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_dscb_extents_without_joining_disk_gaps() {
        let mut extents = Extents::new(100);
        let first = [1, 0, 0, 1, 0, 14, 0, 2, 0, 0];
        let second = [1, 1, 0, 3, 0, 5, 0, 3, 0, 6];
        extents.add::<()>(&first).unwrap();
        extents.add::<()>(&second).unwrap();
        assert_eq!(extents.resolve_block(11), Some(at(29, 12)));
        assert_eq!(extents.resolve_block(12), Some(at(30, 1)));
        assert_eq!(extents.resolve_block(24), Some(at(50, 1)));
        assert_eq!(extents.resolve_block(48), None);
    }

    #[test]
    fn rejects_overlapping_and_out_of_geometry_extents() {
        let mut extents = Extents::new(100);
        extents.add::<()>(&[1, 0, 0, 1, 0, 0, 0, 1, 0, 8]).unwrap();
        assert_eq!(
            extents.add::<()>(&[1, 1, 0, 1, 0, 8, 0, 1, 0, 10]),
            Err(Error::Extents)
        );
        assert_eq!(
            extents.add::<()>(&[1, 1, 0, 1, 0, 15, 0, 2, 0, 1]),
            Err(Error::Extents)
        );
    }
}
