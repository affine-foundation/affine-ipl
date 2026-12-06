// SPDX-License-Identifier: Apache-2.0

//! Checked views of the executable and card formats used to construct IPL media.

pub mod deck;
pub mod elf;

pub mod ckd;

/// A bounded IPL input. Implementations can read directly from boot media.
pub trait ReadAt {
    type Error;

    fn len(&self) -> u64;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn read_exact_at(&mut self, offset: u64, out: &mut [u8]) -> Result<(), Self::Error>;
}
