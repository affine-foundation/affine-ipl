// SPDX-License-Identifier: Apache-2.0

//! Host-only stage construction and CKD packaging.

use crate::loader::{
    deck,
    elf::{self, Image, Stage},
};
use anyhow::{Context, Result, ensure};
use std::{
    borrow::ToOwned,
    format,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    vec,
    vec::Vec,
};

pub const STAGE1_FILE: &str = "core.zxfoundationloader00.sys";
pub const STAGE2_FILE: &str = "core.zxfoundationloader01.sys";

pub fn build(source: Option<&Path>, out: &Path) -> Result<()> {
    let root = source
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let guest = root.join("guest");
    let manifest = guest.join("Cargo.toml");
    ensure!(
        manifest.is_file(),
        "IPL guest sources missing at {}",
        guest.display()
    );
    let target = out.join("target");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args([
            "build",
            "--offline",
            "--release",
            "--target",
            "s390x-unknown-none-softfloat",
        ])
        .args([
            "-Zbuild-std=core",
            "-Zbuild-std-features=compiler-builtins-mem",
        ])
        .arg("--manifest-path")
        .arg(manifest)
        .arg("--target-dir")
        .arg(&target)
        .status()
        .context("launch Cargo for IPL stages")?;
    ensure!(status.success(), "IPL stage build failed ({status})");
    let release = target.join("s390x-unknown-none-softfloat/release");
    prepare(
        &release.join("affine-ipl-stage1"),
        &release.join("affine-ipl-stage2"),
        out,
    )
}

pub fn prepare(stage1: &Path, stage2: &Path, out: &Path) -> Result<()> {
    let first = flatten(stage1, Stage::First)?;
    let second = flatten(stage2, Stage::Second)?;
    let cards = deck::cards(&first).context("Stage 1 exceeds the IPL read limit")?;
    fs::create_dir_all(out)?;
    write_file(out.join(STAGE1_FILE), |file| {
        for card in cards {
            file.write_all(&card)?;
        }
        Ok(())
    })?;
    write_file(out.join(STAGE2_FILE), |file| file.write_all(&second))?;
    fs::copy(stage1, out.join("stage1.elf"))?;
    fs::copy(stage2, out.join("stage2.elf"))?;
    Ok(())
}

pub fn flatten(path: &Path, stage: Stage) -> Result<Vec<u8>> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let image = Image::parse(&bytes).with_context(|| format!("validate {}", path.display()))?;
    let range = image.stage_range(stage)?;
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

fn write_file(path: PathBuf, write: impl FnOnce(&mut File) -> io::Result<()>) -> Result<()> {
    let parent = path.parent().context("artifact has no parent")?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    write(temp.as_file_mut())?;
    temp.persist(path)?;
    Ok(())
}
