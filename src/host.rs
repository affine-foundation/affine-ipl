// SPDX-License-Identifier: Apache-2.0

//! Host-only stage construction and CKD packaging.

use crate::loader::{
    deck,
    elf::{self, Image, Stage},
};
use anyhow::{Context, Result, ensure};
use std::{
    borrow::ToOwned,
    collections::BTreeSet,
    format,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    string::{String, ToString},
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

pub struct PackageInput<'a> {
    pub deck: &'a Path,
    pub stage2: &'a Path,
    pub nucleus: &'a Path,
    pub parmfile: &'a Path,
    pub modules: &'a [(String, PathBuf)],
    pub out: &'a Path,
    pub dasdload: &'a Path,
    pub compression: &'a str,
    pub lfs: bool,
    pub message_level: u8,
}

pub fn package(input: PackageInput<'_>) -> Result<()> {
    let cards = fs::read(input.deck)?;
    ensure!(
        deck::loaded_bytes(&cards).is_some(),
        "invalid Stage 1 IPL deck"
    );
    let stage2_size = file_size(input.stage2)?;
    ensure!(
        stage2_size.div_ceil(4096) * 4096 <= (elf::NUCLEUS_FLOOR - elf::STAGE2_BASE) as u64,
        "Stage 2 overlaps the nucleus load floor"
    );
    let nucleus_size = file_size(input.nucleus)?;
    let parm = command_line(&fs::read_to_string(input.parmfile)?, input.modules)?;
    let parent = input.out.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let temp = tempfile::tempdir_in(parent)?;
    let dir = temp.path();
    fs::write(dir.join("stage1.deck"), cards)?;
    fs::copy(input.stage2, dir.join("stage2.bin"))?;
    fs::copy(input.nucleus, dir.join("nucleus.elf"))?;
    fs::write(dir.join("ipl.parm"), parm)?;
    let mut control = String::from(
        "ZXF00 3390-2 * stage1.deck
SYSVTOC VTOC TRK 13
",
    );
    dataset(
        &mut control,
        "CORE.ZXFL01.SYS",
        "stage2.bin",
        tracks(stage2_size).max(5),
        4096,
    );
    dataset(
        &mut control,
        "CORE.ZXF.NUCLEUS",
        "nucleus.elf",
        tracks(nucleus_size).max(400),
        4096,
    );
    dataset(&mut control, "ETC.ZXF.PARM", "ipl.parm", 1, 4096);
    for (index, (name, source)) in input.modules.iter().enumerate() {
        let file = format!("module-{index}.bin");
        let size = file_size(source)?;
        fs::copy(source, dir.join(&file))?;
        dataset(&mut control, name, &file, tracks(size), 1);
    }
    fs::write(dir.join("sysres.conf"), control)?;
    let compression = match input.compression {
        "none" => "-0",
        "bz2" => "-bz2",
        _ => "-z",
    };
    let mut command = Command::new(input.dasdload);
    command.current_dir(dir).arg(compression);
    if input.lfs {
        command.arg("-lfs");
    }
    let level = input.message_level.to_string();
    command.args(["sysres.conf", "sysres.cckd", &level]);
    let status = command.status().context("launch dasdload")?;
    ensure!(status.success(), "dasdload exited with {status}");
    fs::rename(dir.join("sysres.cckd"), input.out)?;
    Ok(())
}

fn file_size(path: &Path) -> Result<u64> {
    let metadata = fs::metadata(path)?;
    ensure!(
        metadata.is_file() && metadata.len() > 0 && metadata.len() <= i32::MAX as u64,
        "{} must be a nonempty file within the DASD utility limit",
        path.display()
    );
    Ok(metadata.len())
}

fn command_line(parm: &str, modules: &[(String, PathBuf)]) -> Result<String> {
    let line = parm
        .split(char::from(10))
        .next()
        .unwrap_or_default()
        .trim_end_matches([' ', char::from(9), char::from(13)]);
    ensure!(
        line.bytes()
            .all(|byte| byte == 9 || (0x20..=0x7e).contains(&byte)),
        "parmfile contains non-ASCII bytes"
    );
    let mut supplied = BTreeSet::new();
    for (name, _) in modules {
        ensure!(supplied.insert(name.as_str()), "duplicate module {name}");
    }
    let mut listed = BTreeSet::new();
    for name in line
        .split_ascii_whitespace()
        .filter_map(|arg| arg.strip_prefix("sysmodule="))
        .flat_map(|list| list.split(','))
    {
        ensure!(
            supplied.contains(name),
            "parmfile requests missing module {name}"
        );
        ensure!(
            listed.insert(name),
            "parmfile lists module {name} more than once"
        );
    }
    let mut output = line.to_owned();
    for (name, _) in modules
        .iter()
        .filter(|(name, _)| !listed.contains(name.as_str()))
    {
        if !output.is_empty() {
            output.push(' ');
        }
        output.push_str("sysmodule=");
        output.push_str(name);
    }
    ensure!(output.len() <= 511, "parmfile first line exceeds 511 bytes");
    Ok(output + &char::from(10).to_string())
}

fn tracks(bytes: u64) -> u64 {
    (bytes.div_ceil(4096) + 1).div_ceil(12)
}
fn dataset(control: &mut String, name: &str, file: &str, tracks: u64, lrecl: u64) {
    use std::fmt::Write;
    writeln!(
        control,
        "{name} SEQ {file} TRK {tracks} 0 0 PS FB {lrecl} 4096 0"
    )
    .unwrap();
}
