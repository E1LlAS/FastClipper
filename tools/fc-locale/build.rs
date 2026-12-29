use std::{env, fs, path::PathBuf};

fn main() {
    // The catalog belongs to the application, outside this proc-macro crate.
    // Track it explicitly even when several worktrees share Cargo's target.
    println!("cargo:rerun-if-changed=build.rs");
    let catalog = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../src/i18n/en.json")
        .canonicalize()
        .expect("locate FastClipper English UI catalog");
    println!("cargo:rerun-if-changed={}", catalog.display());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("en.json");
    fs::copy(catalog, out).expect("stage English UI catalog for fc-locale");
}
