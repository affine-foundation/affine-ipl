// SPDX-License-Identifier: Apache-2.0

use affine_ipl::loader::{
    deck,
    elf::{Image, Stage},
};
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Args)]
pub struct Build {
    /// Source checkout containing the guest manifest and linker scripts.
    #[arg(long)]
    source: Option<PathBuf>,
    #[arg(long)]
    out: PathBuf,
    /// Compare both flattened stages with the configured objcopy.
    #[arg(long)]
    verify_objcopy: bool,
}

#[derive(Args)]
pub struct Prepare {
    #[arg(long)]
    stage1: PathBuf,
    #[arg(long)]
    stage2: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// Compare both flattened stages with the configured objcopy.
    #[arg(long)]
    verify_objcopy: bool,
}

#[derive(Args)]
pub struct Inspect {
    #[arg(value_enum)]
    stage: StageNumber,
    elf: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
enum StageNumber {
    First,
    Second,
}

pub fn build(config: &Path, args: Build) -> Result<()> {
    affine_ipl_xtask::build(args.source.as_deref(), &args.out)?;
    if args.verify_objcopy {
        verify_pair(
            config,
            &args.out.join("stage1.elf"),
            &args.out.join("stage2.elf"),
        )?;
    }
    Ok(())
}

pub fn prepare(config: &Path, args: Prepare) -> Result<()> {
    if args.verify_objcopy {
        verify_pair(config, &args.stage1, &args.stage2)?;
    }
    affine_ipl_xtask::prepare(&args.stage1, &args.stage2, &args.out)
}

fn verify_pair(config: &Path, stage1: &Path, stage2: &Path) -> Result<()> {
    let objcopy = crate::config::select_objcopy(config)?;
    compare_objcopy(&objcopy, stage1, Stage::First)?;
    compare_objcopy(&objcopy, stage2, Stage::Second)
}

pub fn inspect(args: Inspect) -> Result<()> {
    let stage = match args.stage {
        StageNumber::First => Stage::First,
        StageNumber::Second => Stage::Second,
    };
    let bytes = fs::read(&args.elf).with_context(|| format!("read {}", args.elf.display()))?;
    let image = Image::parse(&bytes)?;
    let range = image.stage_range(stage)?;
    if matches!(stage, Stage::First) {
        let padded = range.len().div_ceil(deck::PAYLOAD_BYTES) * deck::PAYLOAD_BYTES;
        ensure!(
            padded <= deck::IPL_READ_BYTES,
            "Stage 1 exceeds the padded CKD IPL read limit"
        );
        println!("IPL deck loads {padded} bytes");
    }
    println!(
        "Initialized storage {:#x}..{:#x} ({} bytes)",
        range.start,
        range.end,
        range.len()
    );
    for segment in image.segments() {
        println!(
            "  {:#x}..{:#x}, {} initialized bytes, executable={}",
            segment.address,
            segment.memory_end,
            segment.initialized.len(),
            segment.executable
        );
    }
    Ok(())
}

fn compare_objcopy(objcopy: &Path, elf: &Path, stage: Stage) -> Result<()> {
    let expected = affine_ipl_xtask::flatten(elf, stage)?;
    let directory = tempfile::tempdir()?;
    let binary = directory.path().join("stage.bin");
    crate::config::check(
        Command::new(objcopy)
            .args(["-O", "binary"])
            .arg(elf)
            .arg(&binary),
        "objcopy",
    )?;
    ensure!(
        fs::read(&binary)? == expected,
        "objcopy disagrees with the IPL flattener for {}",
        elf.display()
    );
    Ok(())
}
