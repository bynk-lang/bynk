//! #2463: embed the Bynk Book in the driver, so `bynk book` answers from the
//! text that matches this exact toolchain — offline, with no file to install
//! beside the binary (the extension downloads `bynk` as a single file).
//!
//! The bundle is `site/public/llms-full.txt`, which `site/scripts/build-llms-full.mjs`
//! generates (and the site gitignores). A release build generates it first; a
//! build without it — a plain `cargo build`, or `cargo install` from a crate
//! tarball that has no `site/` — embeds an empty bundle, which `bynk book`
//! reports so callers can fall back to the hosted Book.
//!
//! The alias table (`site/src/data/book-aliases.json`, track D2) is embedded the same way,
//! beside the bundle; it is committed, and a crate tarball with no `site/` embeds an empty one.

use std::{env, fs, path::PathBuf};

fn main() {
    let source = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("../site/public/llms-full.txt");
    // A missing path is always stale to Cargo, so watching the (gitignored,
    // often absent) bundle itself would rerun this script on every build. Watch
    // the directory it is generated into when there is one — it changes when the
    // bundle appears or is regenerated — else only this script.
    let watched = source.parent().filter(|dir| dir.is_dir());
    println!(
        "cargo:rerun-if-changed={}",
        watched.map_or("build.rs".into(), |dir| dir.display().to_string())
    );
    let bundle = fs::read_to_string(&source).unwrap_or_default();
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    embed(&out_dir.join("book.txt"), &bundle);

    let aliases = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("../site/src/data/book-aliases.json");
    if aliases.is_file() {
        println!("cargo:rerun-if-changed={}", aliases.display());
    }
    let table = fs::read_to_string(&aliases).unwrap_or_else(|_| "[]".to_string());
    embed(&out_dir.join("book-aliases.json"), &table);
}

/// Write `text` to `out` for `include_str!`, leaving an unchanged file alone so `bynk` isn't recompiled.
fn embed(out: &PathBuf, text: &str) {
    if fs::read_to_string(out).ok().as_deref() != Some(text) {
        fs::write(out, text).expect("write an embedded Book file");
    }
}
