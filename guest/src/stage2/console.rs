// SPDX-License-Identifier: Apache-2.0

use super::sclp::Sccb;

const WRITE_EVENT_DATA: u32 = 0x0076_0005;
const WRITE_EVENT_MASK: u32 = 0x0078_0005;
const EVENT_COMPLETE: u16 = 0x0020;
const INVALID_MASK_LENGTH: u16 = 0x74f0;
const MESSAGE: u8 = 0x02;
const PRIORITY_MESSAGE: u8 = 0x09;

pub(super) struct Console(u8);

impl Console {
    pub(super) fn open() -> Option<Self> {
        let mut page = Sccb::new();
        for width in [8, 4] {
            let bytes = page.prepare(12 + 4 * width);
            bytes[10..12].copy_from_slice(&(width as u16).to_be_bytes());
            bytes[12 + width..14 + width].copy_from_slice(&[0x40, 0x80]);
            match page.call(WRITE_EVENT_MASK) {
                Some(INVALID_MASK_LENGTH) if width == 8 => {}
                Some(EVENT_COMPLETE) => {
                    let receive = &page.bytes()[12 + width * 2..14 + width * 2];
                    return if receive[0] & 0x40 != 0 {
                        Some(Self(MESSAGE))
                    } else if receive[1] & 0x80 != 0 {
                        Some(Self(PRIORITY_MESSAGE))
                    } else {
                        None
                    };
                }
                _ => return None,
            }
        }
        None
    }

    pub(super) fn write(&self, line: &str) {
        const TEXT_HEADER: usize = 82;
        const TEXT: usize = 92;
        if line.len() > 4096 - TEXT {
            return;
        }
        let mut page = Sccb::new();
        let size = TEXT + line.len();
        let bytes = page.prepare(size);
        bytes[2] = 0x80;
        field(bytes, 8, size - 8);
        bytes[10] = self.0;
        field(bytes, 14, size - 14);
        field(bytes, 16, 1);
        bytes[18..22].copy_from_slice(&[0xd4, 0xc4, 0xc2, 0x40]);
        bytes[22..26].copy_from_slice(&1u32.to_be_bytes());
        field(bytes, 26, TEXT_HEADER - 26);
        field(bytes, 28, 1);
        field(bytes, TEXT_HEADER, size - TEXT_HEADER);
        field(bytes, 84, 4);
        field(bytes, 86, 0x1000);
        for (out, byte) in bytes[TEXT..size].iter_mut().zip(line.bytes()) {
            *out = match byte {
                b'A'..=b'I' => 0xc1 + (byte - b'A'),
                b'J'..=b'R' => 0xd1 + (byte - b'J'),
                b'S'..=b'Z' => 0xe2 + (byte - b'S'),
                b'a'..=b'i' => 0x81 + (byte - b'a'),
                b'j'..=b'r' => 0x91 + (byte - b'j'),
                b's'..=b'z' => 0xa2 + (byte - b's'),
                b'0'..=b'9' => 0xf0 + (byte - b'0'),
                b' ' => 0x40,
                b'-' => 0x60,
                b':' => 0x7a,
                _ => 0x6f,
            };
        }
        let _ = page.call(WRITE_EVENT_DATA);
    }
}

fn field(bytes: &mut [u8], at: usize, value: usize) {
    bytes[at..at + 2].copy_from_slice(&(value as u16).to_be_bytes());
}
