//! fingerprints every first-party source file
//! a lock can then tell which code made a prediction
//! without version control and without the checkout still being there

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

fn main() {
    let crates = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo")).join("..");
    let root = crates.join("..");
    let mut files = vec![root.join("Cargo.toml"), root.join("Cargo.lock"), root.join("rust-toolchain.toml")];
    for c in std::fs::read_dir(&crates).expect("crates directory").flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        println!("cargo::rerun-if-changed={}", c.join("src").display());
        files.extend([c.join("Cargo.toml"), c.join("build.rs")]);
        walk(&c.join("src"), &mut files);
    }
    let mut named: Vec<(String, PathBuf)> = files
        .into_iter()
        .filter(|f| f.is_file())
        .map(|f| (f.strip_prefix(&crates).unwrap_or(&f).to_string_lossy().replace('\\', "/"), f))
        .collect();
    named.sort();

    let mut h = Sha256::new();
    for (name, path) in &named {
        println!("cargo::rerun-if-changed={}", path.display());
        let bytes = std::fs::read(path).expect("listed above");
        h.update((name.len() as u64).to_le_bytes());
        h.update(name.as_bytes());
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(&bytes);
    }
    let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    println!("cargo::rustc-env=LCO_SOURCE_SHA256={hex}");
    println!("cargo::rustc-env=LCO_SOURCE_FILES={}", named.len());
}
