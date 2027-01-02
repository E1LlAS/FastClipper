use std::{env, fs, path::PathBuf};

fn main() {
    // Cargo runs this script in the package directory. Track the catalog
    // relative to that directory, so a shared target never watches another
    // checkout's absolute path or reuses its embedded manifest directory.
    let catalog = PathBuf::from("../../src/i18n/en.json");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", catalog.display());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("en.json");
    fs::copy(catalog, out).expect("stage English UI catalog for fc-locale");
}
