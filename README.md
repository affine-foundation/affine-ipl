# Affine IPL

IBM Z IPL tooling and the loader-to-nucleus handoff. This release prepares
and packages the existing ZXFL stages. The Rust guest stages are in development.

## Host tooling

Install the host tool from the release tag.

```sh
cargo install --git https://github.com/assembler-0/affine-ipl --tag v0.1.0 --locked affine-ipl-xtask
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
to compare the results with the installed objcopy. Creating the CKD volume
requires the Hercules `dasdload64` or `dasdload` utility.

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

In an Affine checkout, select the prepared stage pair with
`cargo xtask config --ipl-artifacts /path/to/loaders`. Affine discovers
`affine-ipl` on PATH or uses the executable configured with
`cargo xtask config --ipl-packager /path/to/affine-ipl`.

## Rust API

`protocol` exposes the V4 handoff and its validation. `loader` exposes the
ELF and card formats. Each feature builds on host and freestanding targets.

```toml
[dependencies]
affine-ipl = { git = "https://github.com/assembler-0/affine-ipl", tag = "v0.1.0", default-features = false, features = ["protocol"] }
```

Generate the API reference with
`cargo doc --locked -p affine-ipl --all-features --no-deps`.
[API documentation](https://assembler-0.github.io/affine-ipl/)

## License

Apache 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
