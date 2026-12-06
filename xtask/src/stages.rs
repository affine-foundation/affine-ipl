// SPDX-License-Identifier: Apache-2.0

use affine_ipl::loader::{
    deck,
    elf::{Image, Stage},
};
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

pub const DECK_FILE: &str = "core.zxfoundationloader00.sys";
pub const STAGE2_FILE: &str = "core.zxfoundationloader01.sys";

#[derive(Args)]
pub struct Build {
    /// Source checkout containing the guest manifest and linker scripts.
    #[arg(long, default_value = ".")]
    source: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// Compare both flattened stages with the configured objcopy.
    #[arg(long)]
    verify_objcopy: bool,
}

const GUEST_TARGET: &str = "s390x-unknown-none-softfloat";

pub fn build(config: &Path, args: Build) -> Result<()> {
    let guest = args.source.join("guest");
    let manifest = guest.join("Cargo.toml");
    ensure!(
        manifest.is_file(),
        "guest sources missing in {}",
        guest.display()
    );
    let target = guest.join("target");
    crate::config::check(
        Command::new("cargo")
            .args(["build", "--locked", "--release", "--target", GUEST_TARGET])
            .args([
                "-Zbuild-std=core",
                "-Zbuild-std-features=compiler-builtins-mem",
            ])
            .arg("--manifest-path")
            .arg(manifest)
            .arg("--target-dir")
            .arg(&target),
        "build the IPL stages",
    )?;
    let directory = target.join(GUEST_TARGET).join("release");
    let stage1 = directory.join("affine-ipl-stage1");
    let stage2 = directory.join("affine-ipl-stage2");
    prepare(
        config,
        Prepare {
            stage1: stage1.clone(),
            stage2: stage2.clone(),
            out: args.out.clone(),
            verify_objcopy: args.verify_objcopy,
        },
    )?;
    for (source, name) in [(stage1, "stage1.elf"), (stage2, "stage2.elf")] {
        let mut input = fs::File::open(source)?;
        write_artifact(&args.out, name, |output| {
            std::io::copy(&mut input, output).map(|_| ())
        })?;
    }
    Ok(())
}

#[derive(Args)]
pub struct Prepare {
    #[arg(long)]
    stage1: PathBuf,
    #[arg(long)]
    stage2: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// Compare both Rust outputs with the configured objcopy.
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

pub fn prepare(config: &Path, args: Prepare) -> Result<()> {
    let first = flat(&args.stage1, Stage::First)?;
    let second = flat(&args.stage2, Stage::Second)?;
    let cards = deck::cards(&first).context("Stage 1 exceeds the padded CKD IPL read limit")?;
    if args.verify_objcopy {
        let objcopy = crate::config::select(
            config,
            "tools",
            "objcopy",
            None,
            &["llvm-objcopy", "s390x-linux-gnu-objcopy"],
        )?;
        compare_objcopy(&objcopy, &args.stage1, &first)?;
        compare_objcopy(&objcopy, &args.stage2, &second)?;
    }
    fs::create_dir_all(&args.out)?;
    write_artifact(&args.out, DECK_FILE, |output| {
        for card in cards {
            output.write_all(&card)?;
        }
        Ok(())
    })?;
    write_artifact(&args.out, STAGE2_FILE, |output| output.write_all(&second))?;
    eprintln!("Prepared IPL stages in {}", args.out.display());
    Ok(())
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

fn flat(path: &Path, stage: Stage) -> Result<Vec<u8>> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let image = Image::parse(&bytes).with_context(|| format!("validate {}", path.display()))?;
    let range = image
        .stage_range(stage)
        .with_context(|| format!("validate storage in {}", path.display()))?;
    let mut flat = vec![0; range.len()];
    for segment in image
        .segments()
        .filter(|segment| !segment.initialized.is_empty())
    {
        let offset = segment.address - range.start;
        flat[offset..offset + segment.initialized.len()].copy_from_slice(segment.initialized);
    }
    Ok(flat)
}

fn write_artifact(
    out: &Path,
    name: &str,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<()> {
    let mut output = tempfile::NamedTempFile::new_in(out)?;
    write(output.as_file_mut())?;
    output
        .persist(out.join(name))
        .with_context(|| format!("publish {name}"))?;
    Ok(())
}

fn compare_objcopy(objcopy: &Path, elf: &Path, expected: &[u8]) -> Result<()> {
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
