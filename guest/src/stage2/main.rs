// SPDX-License-Identifier: Apache-2.0

#![no_std]
#![no_main]

mod arch;
#[path = "../channel.rs"]
mod channel;
mod console;
mod cpu;
mod dat;
mod handoff;
mod image;
mod machine;
#[path = "../machine_ipl.rs"]
mod machine_ipl;
mod sclp;
mod stsi;

use affine_ipl::loader::ckd;
use core::{arch::global_asm, panic::PanicInfo};

global_asm!(include_str!("entry.S"));

const HHDM_START: u64 = 0xffff_8000_0000_0000;

#[derive(Clone, Copy)]
#[repr(u64)]
enum Stop {
    FirmwareTimeout = 0xaff2_0003,
    Volume = 0xaff2_0010,
    NucleusDataset = 0xaff2_0011,
    ReadImage = 0xaff2_0012,
    InvalidImage = 0xaff2_0013,
    Parmfile = 0xaff2_0014,
    Module = 0xaff2_0015,
    Storage = 0xaff2_0016,
    Cpu = 0xaff2_0017,
    Dat = 0xaff2_0018,
    Panic = 0xaff2_00ff,
}

#[unsafe(no_mangle)]
extern "C" fn stage2_main(subchannel: u32) -> ! {
    machine_ipl::install_wait_psws(0xaff2_0000);
    let console = console::Console::open();
    if let Some(console) = &console {
        console.write("Affine IPL: Rust Stage 2");
    }
    let mut volume = ckd::Volume::open(channel::Channel::new(subchannel, 0xaff2_0000))
        .unwrap_or_else(|_| stop(Stop::Volume));
    let parms = image::Parmfile::read(&mut volume).unwrap_or_else(|reason| stop(reason));
    let storage = machine::Storage::discover();
    if let Some(console) = &console {
        let source = match storage.source {
            affine_ipl::protocol::MemProbe::SCLP => "Affine IPL: storage discovered by SCLP",
            affine_ipl::protocol::MemProbe::DIAG => "Affine IPL: storage discovered by DIAG 260",
            _ => "Affine IPL: storage discovered by TPROT",
        };
        console.write(source);
    }
    let limit = parms
        .storage_limit(storage.bytes)
        .unwrap_or_else(|reason| stop(reason));
    let images =
        image::Images::load(&mut volume, &parms, limit).unwrap_or_else(|reason| stop(reason));
    let dat = dat::Dat::prepare(&images, limit).unwrap_or_else(|reason| stop(reason));
    if let Some(console) = &console {
        console.write("Affine IPL: entering the nucleus");
    }
    match handoff::enter(subchannel, &storage, limit, &parms, &images, dat) {
        Ok(never) => match never {},
        Err(reason) => stop(reason),
    }
}

fn stop(reason: Stop) -> ! {
    machine_ipl::stop(reason as u64)
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    stop(Stop::Panic)
}
