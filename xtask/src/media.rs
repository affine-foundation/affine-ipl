// SPDX-License-Identifier: Apache-2.0

use affine_ipl::loader::{deck, elf};
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use std::{
    collections::BTreeSet,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const STAGE2_DATASET: &str = "CORE.ZXFL01.SYS";
const NUCLEUS_DATASET: &str = "CORE.ZXF.NUCLEUS";
const PARM_DATASET: &str = "ETC.ZXF.PARM";
const BLOCK_BYTES: u64 = 4096;
const BLOCKS_PER_TRACK: u64 = 12;
const COMMAND_LINE_BYTES: usize = 511;
const MODULE_LIMIT: usize = 16;

#[derive(Args)]
pub struct Package {
    #[arg(long)]
    deck: PathBuf,
    #[arg(long)]
    stage2: PathBuf,
    #[arg(long)]
    nucleus: PathBuf,
    #[arg(long)]
    parmfile: PathBuf,
    /// Add an opaque boot module as DATASET=FILE. Can be repeated.
    #[arg(long, value_name = "DATASET=FILE", value_parser = parse_module)]
    module: Vec<Module>,
    #[arg(long)]
    out: PathBuf,
    #[arg(long)]
    dasdload: Option<PathBuf>,
    #[arg(long, value_enum, default_value = "z")]
    compression: Compression,
    #[arg(long)]
    lfs: bool,
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(0..=5))]
    msg_level: u8,
}

#[derive(Clone, Copy, ValueEnum)]
enum Compression {
    None,
    Z,
    Bz2,
}

#[derive(Clone)]
struct Module {
    dataset: String,
    file: PathBuf,
}

pub fn package(config: &Path, args: Package) -> Result<()> {
    let dasdload = crate::config::select(
        config,
        "dasd",
        "dasdload_path",
        args.dasdload.as_deref(),
        &["dasdload64", "dasdload"],
    )?;
    let deck_metadata = fs::metadata(&args.deck)?;
    ensure!(
        deck_metadata.len()
            <= ((deck::IPL_READ_BYTES / deck::PAYLOAD_BYTES + 1) * deck::CARD_BYTES) as u64,
        "IPL deck exceeds the maximum card count"
    );
    let cards = fs::read(&args.deck)?;
    deck::loaded_bytes(&cards).context("invalid or oversized Stage 1 IPL deck")?;

    let stage2_size = input_size(&args.stage2)?;
    let stage2_capacity = (elf::NUCLEUS_FLOOR - elf::STAGE2_BASE) as u64;
    ensure!(
        stage2_size.div_ceil(BLOCK_BYTES) * BLOCK_BYTES <= stage2_capacity,
        "Stage 2 dataset overlaps nucleus storage"
    );
    let nucleus_size = input_size(&args.nucleus)?;
    let parmfile = command_line(&fs::read_to_string(&args.parmfile)?, &args.module)?;

    let parent = args
        .out
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    let dir = staging.path();

    fs::write(dir.join("stage1.deck"), cards)?;
    copy_input(&args.stage2, &dir.join("stage2.bin"), stage2_size)?;
    copy_input(&args.nucleus, &dir.join("nucleus.elf"), nucleus_size)?;
    // The IPL reader consumes the first line of the first CKD record.
    fs::write(dir.join("ipl.parm"), parmfile)?;
    let mut control = String::from("ZXF00 3390-2 * stage1.deck\nSYSVTOC VTOC TRK 13\n");
    dataset(
        &mut control,
        STAGE2_DATASET,
        "stage2.bin",
        tracks(stage2_size).max(5),
        BLOCK_BYTES,
    );
    dataset(
        &mut control,
        NUCLEUS_DATASET,
        "nucleus.elf",
        tracks(nucleus_size).max(400),
        BLOCK_BYTES,
    );
    dataset(&mut control, PARM_DATASET, "ipl.parm", 1, BLOCK_BYTES);
    for (index, module) in args.module.iter().enumerate() {
        let name = format!("module-{index}.bin");
        let size = input_size(&module.file)?;
        copy_input(&module.file, &dir.join(&name), size)?;
        // One-byte logical records prevent padding the end of the module.
        dataset(&mut control, &module.dataset, &name, tracks(size), 1);
    }
    fs::write(dir.join("sysres.conf"), control)?;

    let mut command = Command::new(dasdload);
    command.current_dir(dir).arg(match args.compression {
        Compression::None => "-0",
        Compression::Z => "-z",
        Compression::Bz2 => "-bz2",
    });
    if args.lfs {
        command.arg("-lfs");
    }
    command
        .args(["sysres.conf", "sysres.cckd"])
        .arg(args.msg_level.to_string());
    crate::config::check(&mut command, "dasdload")?;
    fs::rename(dir.join("sysres.cckd"), &args.out)
        .with_context(|| format!("publish {}", args.out.display()))?;
    eprintln!("Packaged {}", args.out.display());
    Ok(())
}

fn input_size(path: &Path) -> Result<u64> {
    let metadata = fs::metadata(path).with_context(|| format!("read {}", path.display()))?;
    let size = metadata.len();
    ensure!(
        metadata.is_file() && (1..=i32::MAX as u64).contains(&size),
        "{} must be a nonempty file within the dasdload size limit",
        path.display()
    );
    Ok(size)
}

fn copy_input(source: &Path, destination: &Path, expected: u64) -> Result<()> {
    let actual =
        fs::copy(source, destination).with_context(|| format!("stage {}", source.display()))?;
    ensure!(
        actual == expected,
        "{} changed size during packaging",
        source.display()
    );
    Ok(())
}

fn parse_module(value: &str) -> Result<Module> {
    let (dataset, file) = value.split_once('=').context("expected DATASET=FILE")?;
    let valid = !dataset.is_empty()
        && dataset.len() <= 44
        && dataset.split('.').all(|part| {
            (1..=8).contains(&part.len())
                && part.as_bytes()[0].is_ascii_uppercase()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        });
    ensure!(
        valid && !file.is_empty(),
        "invalid module dataset or filename"
    );
    ensure!(
        ![STAGE2_DATASET, NUCLEUS_DATASET, PARM_DATASET, "SYSVTOC"].contains(&dataset),
        "{dataset} is reserved for IPL"
    );
    Ok(Module {
        dataset: dataset.into(),
        file: file.into(),
    })
}

fn command_line(parmfile: &str, modules: &[Module]) -> Result<String> {
    let line = parmfile.split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    ensure!(
        line.bytes()
            .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte)),
        "IPL parmfile first line contains a nonprinting or non-ASCII byte"
    );
    ensure!(modules.len() <= MODULE_LIMIT, "too many IPL modules");
    let mut supplied = BTreeSet::new();
    for module in modules {
        ensure!(
            supplied.insert(module.dataset.as_str()),
            "duplicate IPL module {}",
            module.dataset
        );
    }
    let mut listed = BTreeSet::new();
    for dataset in line
        .split_ascii_whitespace()
        .filter_map(|arg| arg.strip_prefix("sysmodule="))
        .flat_map(|names| names.split(','))
    {
        ensure!(
            supplied.contains(dataset),
            "parmfile requests missing IPL module {dataset}"
        );
        ensure!(
            listed.insert(dataset),
            "parmfile lists {dataset} more than once"
        );
    }
    let mut result = line.trim_end_matches([' ', '\t']).to_owned();
    for module in modules
        .iter()
        .filter(|module| !listed.contains(module.dataset.as_str()))
    {
        if !result.is_empty() {
            result.push(' ');
        }
        write!(result, "sysmodule={}", module.dataset)?;
    }
    ensure!(
        result.len() <= COMMAND_LINE_BYTES,
        "IPL parmfile first line exceeds {COMMAND_LINE_BYTES} bytes"
    );
    result.push('\n');
    Ok(result)
}

fn tracks(bytes: u64) -> u64 {
    (bytes.div_ceil(BLOCK_BYTES) + 1).div_ceil(BLOCKS_PER_TRACK)
}

fn dataset(control: &mut String, name: &str, input: &str, tracks: u64, lrecl: u64) {
    writeln!(
        control,
        "{name} SEQ {input} TRK {tracks} 0 0 PS FB {lrecl} {BLOCK_BYTES} 0"
    )
    .expect("write to String");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_module_once_and_checks_the_effective_first_line() {
        let module = parse_module("ZXF.INIT=root.elf").unwrap();
        let modules = &[module];
        assert_eq!(
            command_line("log=info\r\nignored", modules).unwrap(),
            "log=info sysmodule=ZXF.INIT\n"
        );
        assert_eq!(
            command_line("sysmodule=ZXF.INIT\n", modules).unwrap(),
            "sysmodule=ZXF.INIT\n"
        );
        assert!(command_line("sysmodule=ZXF.INIT,ZXF.INIT", modules).is_err());
        assert!(command_line("sysmodule=EXTRA.FILE", modules).is_err());
        assert!(command_line(&"x".repeat(COMMAND_LINE_BYTES), modules).is_err());
    }

    #[test]
    fn allocates_a_track_for_eof_after_a_full_track() {
        let full = BLOCKS_PER_TRACK * BLOCK_BYTES;
        assert_eq!(tracks(full - BLOCK_BYTES), 1);
        assert_eq!(tracks(full), 2);
    }
}
