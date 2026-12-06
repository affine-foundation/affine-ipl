// SPDX-License-Identifier: Apache-2.0

//! Formats shared by the IPL loader, its host tools, and the nucleus.

#![no_std]

#[cfg(feature = "host")]
extern crate std;

#[cfg(feature = "host")]
pub mod host;
#[cfg(feature = "loader")]
pub mod loader;
#[cfg(feature = "protocol")]
pub mod protocol;
