// SPDX-License-Identifier: Apache-2.0

fn main() {
    let root = std::env::var("CARGO_MANIFEST_DIR").expect("Cargo manifest directory");
    for stage in ["stage1", "stage2"] {
        println!("cargo::rerun-if-changed={stage}.ld");
        println!("cargo::rustc-link-arg-bin=affine-ipl-{stage}=-T{root}/{stage}.ld");
    }
}
