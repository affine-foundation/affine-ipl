// SPDX-License-Identifier: Apache-2.0

use anyhow::{Context, Result, bail};
use clap::Args;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use toml::{Table, Value};

#[derive(Args)]
pub struct Bootstrap {
    /// Optional reference tool for checking the Rust image flattener.
    #[arg(long)]
    objcopy: Option<PathBuf>,
}

const OBJCOPY: &[&str] = &["llvm-objcopy", "s390x-linux-gnu-objcopy"];

pub fn bootstrap(path: &Path, args: Bootstrap) -> Result<()> {
    let mut settings = load(path)?;
    if args.objcopy.is_some() || configured(&settings, "tools", "objcopy")?.is_none() {
        let Some(tool) = find(args.objcopy.as_deref(), OBJCOPY)? else {
            eprintln!("No reference objcopy found. Stage builds use the Rust flattener.");
            return Ok(());
        };
        let value = tool.to_str().context("tool path is not UTF-8")?;
        let section = settings
            .entry("tools")
            .or_insert_with(|| Value::Table(Table::new()));
        section
            .as_table_mut()
            .context("tools must be a TOML table")?
            .insert("objcopy".into(), Value::String(value.into()));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(toml::to_string_pretty(&settings)?.as_bytes())?;
    file.persist(path)
        .with_context(|| format!("save {}", path.display()))?;
    eprintln!("Saved tool paths to {}", path.display());
    Ok(())
}

pub fn select_objcopy(path: &Path) -> Result<PathBuf> {
    let settings = load(path)?;
    find(configured(&settings, "tools", "objcopy")?, OBJCOPY)?.with_context(|| {
        format!(
            "install llvm-objcopy or configure tools.objcopy in {}",
            path.display()
        )
    })
}

fn load(path: &Path) -> Result<Table> {
    match fs::read_to_string(path) {
        Ok(raw) => toml::from_str(&raw).with_context(|| format!("parse {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Table::new()),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

fn configured<'a>(settings: &'a Table, table: &str, key: &str) -> Result<Option<&'a Path>> {
    let Some(section) = settings.get(table) else {
        return Ok(None);
    };
    let value = section
        .as_table()
        .with_context(|| format!("{table} must be a TOML table"))?
        .get(key);
    value
        .map(|value| {
            value
                .as_str()
                .filter(|value| !value.is_empty())
                .map(Path::new)
                .with_context(|| format!("{table}.{key} must be a nonempty tool path"))
        })
        .transpose()
}

fn find(explicit: Option<&Path>, defaults: &[&str]) -> Result<Option<PathBuf>> {
    if let Some(explicit) = explicit {
        return which::which(explicit)
            .map(Some)
            .with_context(|| format!("locate {}", explicit.display()));
    }
    for default in defaults {
        if let Ok(path) = which::which(default) {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

pub fn check(command: &mut std::process::Command, label: &str) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("launch {label}"))?;
    if !status.success() {
        bail!("{label} exited with {status}");
    }
    Ok(())
}
