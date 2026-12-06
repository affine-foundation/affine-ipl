# Affine IPL

The Rust IBM Z IPL stages and V4 nucleus handoff.

## Host tooling

Install the host tool from the release tag.

```sh
cargo install --git https://github.com/affine-foundation/affine-ipl --tag v0.3.8 --locked affine-ipl-xtask
```

Run `affine-ipl bootstrap` to discover installed tools. In a source checkout,
`cargo xtask bootstrap` runs the same command. Select a shared TOML file by
setting `AFFINE_TOOL_CONFIG` before invoking either Affine or Affine IPL. Both
use `xtask/.cache/config.toml` in their respective checkouts by default.

```toml
[dasd]
dasdload_path = "/usr/local/bin/dasdload64"
hercules_path = "/usr/local/bin/hercules"

[tools]
objcopy = "/usr/bin/llvm-objcopy"
```

Bootstrap accepts `--dasdload`, `--hercules`, and `--objcopy` to select
executables explicitly. It retains existing choices unless an override is
supplied. Preparing stages uses a Rust ELF reader. Enable `--verify-objcopy`
to compare the results with the installed objcopy. Creating a Hercules test volume is owned by Affine's test xtask. The IPL crate only builds and validates the stages.

```sh
affine-ipl prepare --stage1 zxfl_stage1.elf --stage2 zxfl_stage2.elf --out loaders
affine-ipl inspect second zxfl_stage2.elf
affine-ipl package \
  --deck loaders/core.zxfoundationloader00.sys \
  --stage2 loaders/core.zxfoundationloader01.sys \
  --nucleus affine --parmfile affine.parm --out sysres.cckd
```

Use `--module DATASET=FILE` to add an opaque boot module. The packager
preserves its exact byte length. The caller supplies any authentication
envelope required by the nucleus.

## Build the Rust stages

Run these commands in the source checkout with nightly Rust and `rust-src`.

```sh
cargo xtask build --out target/ipl
```

The output directory contains the Stage 1 IPL record, flat Stage 2, and both
symbol ELFs. The build uses Rust's integrated assembler and `rust-lld`.
Stage 1 and Stage 2 boot from a read-only 3390 CKD volume. Stage 2 discovers
storage and CPUs, loads the nucleus ELF and requested modules, and transfers
control through the V4 handoff. The nucleus handles root-image authentication.
Nucleus-image authentication in the loader is pending.

In an Affine checkout, run `cargo xtask bootstrap --non-interactive`. It looks
for the host tool on PATH and a sibling `affine-ipl` checkout. Use
`cargo xtask config --ipl-source /path/to/affine-ipl` for a different checkout
or `cargo xtask config --ipl-artifacts /path/to/loaders` for a prepared stage
pair from the [release assets](https://github.com/affine-foundation/affine-ipl/releases/tag/v0.3.8).
Use `cargo xtask config --ipl-packager /path/to/affine-ipl` to select the
host executable explicitly.

## Rust API

`protocol` exposes the V4 handoff and its validation. `loader` exposes the
ELF and card formats. Each feature builds on host and freestanding targets.

```toml
[dependencies]
affine-ipl = { git = "https://github.com/affine-foundation/affine-ipl", tag = "v0.3.8", default-features = false, features = ["protocol"] }
```

Generate the API reference with
`cargo doc --locked -p affine-ipl --all-features --no-deps`.
[API documentation](https://affine-foundation.github.io/affine-ipl/)

## License

Apache 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
