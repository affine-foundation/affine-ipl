// SPDX-License-Identifier: Apache-2.0

use affine_ipl::protocol::{MemProbe, SclpInfo};

use super::{arch, sclp};

const PROBE_GRANULE: u64 = 1 << 20;
const MAX_STORAGE: u64 = 16 << 40;

pub(super) struct Storage {
    pub(super) bytes: u64,
    pub(super) source: MemProbe,
    pub(super) sclp: Option<SclpInfo>,
}

impl Storage {
    pub(super) fn discover() -> Self {
        if let Some((bytes, info)) = sclp::storage() {
            return Self {
                bytes,
                source: MemProbe::SCLP,
                sclp: Some(info),
            };
        }
        if let Some(bytes) = arch::diagnose_storage() {
            return Self {
                bytes,
                source: MemProbe::DIAG,
                sclp: None,
            };
        }

        // The legacy fallback applies to a contiguous IPL storage
        // configuration. Destination pages are still probed individually.
        let mut first = 0;
        let mut limit = MAX_STORAGE / PROBE_GRANULE;
        while first + 1 < limit {
            let middle = first + (limit - first) / 2;
            if arch::writable(middle * PROBE_GRANULE) {
                first = middle;
            } else {
                limit = middle;
            }
        }
        Self {
            bytes: (first + 1) * PROBE_GRANULE,
            source: MemProbe::TPROT,
            sclp: None,
        }
    }
}
