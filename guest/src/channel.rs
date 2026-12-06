// SPDX-License-Identifier: Apache-2.0

use affine_ipl::loader::ckd::{BLOCK_BYTES, Field, ReadRecord, Record};
use core::{arch::asm, mem::size_of};

const FORMAT_ONE_ALL_PATHS: u32 = 0x0080_ff00;
const SLI: u8 = 0x20;
const CHAIN: u8 = 0x40;
const END: u16 = 0x0c00;
const UNIT_EXCEPTION: u16 = 0x0100;
use super::machine_ipl::{TOD_SECOND, clock, stop};

const IO_TIMEOUT: u64 = TOD_SECOND;

#[repr(C, align(8))]
struct Ccw {
    command: u8,
    flags: u8,
    count: u16,
    data: u32,
}

impl Ccw {
    const EMPTY: Self = Self {
        command: 0,
        flags: 0,
        count: 0,
        data: 0,
    };

    fn new(command: u8, flags: u8, bytes: &[u8]) -> Result<Self, Error> {
        Ok(Self {
            command,
            flags,
            count: bytes.len() as u16,
            data: address(bytes.as_ptr())?,
        })
    }
}

#[repr(C)]
struct Orb {
    interruption_parameter: u32,
    flags: u32,
    program: u32,
    reserved: [u32; 5],
}

#[repr(C, align(8))]
struct Buffer([u8; BLOCK_BYTES]);

pub(super) struct Channel {
    subchannel: u32,
    failure_base: u64,
    program: [Ccw; 4],
    seek: [u8; 6],
    search: [u8; 5],
    buffer: Buffer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    Address,
    Start(u32),
    Status(u32),
    Clock,
}

impl Channel {
    pub(super) fn new(subchannel: u32, failure_base: u64) -> Self {
        Self {
            subchannel,
            failure_base,
            program: [const { Ccw::EMPTY }; 4],
            seek: [0; 6],
            search: [0; 5],
            buffer: Buffer([0; BLOCK_BYTES]),
        }
    }

    fn execute(&mut self, bytes: usize) -> Result<usize, Error> {
        let orb = Orb {
            interruption_parameter: 0,
            flags: FORMAT_ONE_ALL_PATHS,
            program: address(self.program.as_ptr())?,
            reserved: [0; 5],
        };
        let started = clock().ok_or(Error::Clock)?;
        let code: u32;
        // The command words and buffers reside in real storage while DAT
        // is off. Completion is drained before this method returns.
        unsafe {
            asm!(
                "ssch 0({orb})",
                "ipm {code}",
                "srl {code}, 28",
                orb = in(reg_addr) &orb,
                code = out(reg) code,
                in("r1") self.subchannel,
                options(nostack)
            );
        }
        if code != 0 {
            return Err(Error::Start(code));
        }

        let mut irb = [0u32; 24];
        loop {
            let code: u32;
            unsafe {
                asm!(
                    "tsch 0({irb})",
                    "ipm {code}",
                    "srl {code}, 28",
                    irb = in(reg_addr) irb.as_mut_ptr(),
                    code = out(reg) code,
                    in("r1") self.subchannel,
                    options(nostack)
                );
            }
            match code {
                0 => break,
                1 => {
                    if clock().is_none_or(|now| now.wrapping_sub(started) >= IO_TIMEOUT) {
                        // The subchannel can still address the command
                        // program. Preserve all of its storage in wait.
                        stop(self.failure_base + 1);
                    }
                    core::hint::spin_loop();
                }
                _ => stop(self.failure_base + 2),
            }
        }

        let status = irb[2];
        let residual = (status & 0xffff) as usize;
        let completion = (status >> 16) as u16;
        if completion == END | UNIT_EXCEPTION && residual == bytes {
            return Ok(0);
        }
        if completion != END || residual >= bytes {
            return Err(Error::Status(status));
        }
        Ok(bytes - residual)
    }
}

impl ReadRecord for Channel {
    type Error = Error;

    fn read_record(
        &mut self,
        record: Record,
        field: Field,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let count = out.len();
        if count == 0 || count > self.buffer.0.len() {
            return Err(Error::Address);
        }
        self.seek[2..4].copy_from_slice(&record.cylinder.to_be_bytes());
        self.seek[4..6].copy_from_slice(&record.head.to_be_bytes());
        self.search[..4].copy_from_slice(&self.seek[2..]);
        self.search[4] = record.number;
        let search = address(&self.program[1])?;
        let read = match field {
            Field::Data => 0x06,
            Field::KeyAndData => 0x0e,
        };
        self.program = [
            Ccw::new(0x07, CHAIN | SLI, &self.seek)?,
            Ccw::new(0x31, CHAIN | SLI, &self.search)?,
            Ccw {
                command: 0x08,
                flags: 0,
                count: 0,
                data: search,
            },
            Ccw::new(read, SLI, &self.buffer.0[..count])?,
        ];
        let completed = self.execute(count)?;
        out[..completed].copy_from_slice(&self.buffer.0[..completed]);
        Ok(completed)
    }
}

fn address<T>(object: *const T) -> Result<u32, Error> {
    let address = object.addr();
    if address >= 0x8000_0000 {
        return Err(Error::Address);
    }
    Ok(address as u32)
}

const _: () = assert!(size_of::<Ccw>() == 8 && size_of::<Orb>() == 32);
