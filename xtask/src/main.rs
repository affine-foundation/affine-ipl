// SPDX-License-Identifier: Apache-2.0

mod config;
mod media;
mod stages;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(about = "Prepare IBM Z IPL stages and boot media")]
struct Cli {
    /// Tool settings file. Also accepts AFFINE_TOOL_CONFIG.
    #[arg(long, global = true)]
    config_file: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Find installed tools and save their paths.
    Bootstrap(config::Bootstrap),
    /// Build and prepare both Rust guest stages.
    Build(stages::Build),
    /// Flatten the linked stages and generate a CKD IPL card deck.
    Prepare(stages::Prepare),
    /// Check a linked stage and print its initialized range.
    Inspect(stages::Inspect),
    /// Create a bootable CKD volume using Hercules dasdload.
    Package(media::Package),
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let path = cli
        .config_file
        .or_else(|| std::env::var_os("AFFINE_TOOL_CONFIG").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("xtask/.cache/config.toml"));
    match cli.command {
        Command::Bootstrap(args) => config::bootstrap(&path, args),
        Command::Build(args) => stages::build(&path, args),
        Command::Prepare(args) => stages::prepare(&path, args),
        Command::Inspect(args) => stages::inspect(args),
        Command::Package(args) => media::package(&path, args),
    }
}
