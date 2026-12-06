// SPDX-License-Identifier: Apache-2.0

//! Host build and artifact preparation for the Affine IPL guest stages.

use affine_ipl::loader::{
    deck,
    elf::{Image, Stage},
};
use anyhow::{Context, Result, ensure};
use std::{fs, io::Write, path::Path, process::Command};

pub const DECK_FILE: &str = "core.zxfoundationloader00.sys";
pub const STAGE2_FILE: &str = "core.zxfoundationloader01.sys";

const GUEST_TARGET: &str = "s390x-unknown-none-softfloat";

/// Build the guest sources from the same revision as this crate, or from an
/// explicitly selected development checkout. Cargo output goes under `out`.
pub fn build(source: Option<&Path>, out: &Path) -> Result<()> {
    let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let guest = source.unwrap_or(&bundled).join("guest");
    let manifest = guest.join("Cargo.toml");
    ensure!(
        manifest.is_file(),
        "guest sources missing in {}",
        guest.display()
    );
    let target = std::path::absolute(out)?.join("target");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--locked", "--release", "--target", GUEST_TARGET])
        .args([
            "-Zbuild-std=core",
            "-Zbuild-std-features=compiler-builtins-mem",
        ])
        .arg("--manifest-path")
        .arg(manifest)
        .arg("--target-dir")
        .arg(&target)
        .status()
        .context("launch Cargo for the IPL stages")?;
    ensure!(status.success(), "IPL stage build failed ({status})");

    let directory = target.join(GUEST_TARGET).join("release");
    let stage1 = directory.join("affine-ipl-stage1");
    let stage2 = directory.join("affine-ipl-stage2");
    prepare(&stage1, &stage2, out)?;
    for (source, name) in [(stage1, "stage1.elf"), (stage2, "stage2.elf")] {
        let mut input = fs::File::open(source)?;
        write_artifact(out, name, |output| {
            std::io::copy(&mut input, output).map(|_| ())
        })?;
    }
    Ok(())
}

/// Write the Stage 1 IPL card deck and the flat Stage 2 image.
pub fn prepare(stage1: &Path, stage2: &Path, out: &Path) -> Result<()> {
    let first = flatten(stage1, Stage::First)?;
    let second = flatten(stage2, Stage::Second)?;
    let cards = deck::cards(&first).context("Stage 1 exceeds the padded CKD IPL read limit")?;
    fs::create_dir_all(out)?;
    write_artifact(out, DECK_FILE, |output| {
        for card in cards {
            output.write_all(&card)?;
        }
        Ok(())
    })?;
    write_artifact(out, STAGE2_FILE, |output| output.write_all(&second))?;
    eprintln!("Prepared IPL stages in {}", out.display());
    Ok(())
}

pub fn flatten(path: &Path, stage: Stage) -> Result<Vec<u8>> {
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
