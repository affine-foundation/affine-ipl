# Contributing

Run the format, test, and guest build checks before submitting a change.

```sh
cargo fmt --all --check
cargo test --locked --workspace --all-features
cargo check --locked -p affine-ipl --features loader --target s390x-unknown-none-softfloat -Zbuild-std=core
```

For changes to media or the handoff, qualify the generated IPL image on
Hercules through Affine's IPL and root-task suites. Include the Hercules
version, test configuration, and result in the pull request.

Code and documentation use [Apache 2.0](LICENSE). Preserve existing
attribution when moving code. See the [code of conduct](CODE_OF_CONDUCT.md)
and [security policy](SECURITY.md) for reporting procedures.
