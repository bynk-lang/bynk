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

use std::{
    env, fs,
    path::{Path, PathBuf},
};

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

    embed_upgrade_notes(&out_dir);
}

/// #5367: embed the Upgrading page and the list of every released version, for `bynk upgrade-notes`.
///
/// Both are committed text the release stamp already edits (`reference/upgrading.md` gets each
/// breaking entry; each `reference/releases/*.md` page tabulates its increments as `| **vX** |`
/// rows), so the embedded copy is the page the site publishes for this exact commit — nothing
/// separate to keep in sync. A crate tarball with no `site/` embeds empty text, which the command
/// reports.
fn embed_upgrade_notes(out_dir: &Path) {
    let docs = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("../site/src/content/docs/reference");
    let upgrading = docs.join("upgrading.md");
    if upgrading.is_file() {
        println!("cargo:rerun-if-changed={}", upgrading.display());
    }
    embed(
        &out_dir.join("upgrading.md"),
        &fs::read_to_string(&upgrading).unwrap_or_default(),
    );

    let releases = docs.join("releases");
    let mut versions = Vec::new();
    if releases.is_dir() {
        println!("cargo:rerun-if-changed={}", releases.display());
    }
    let mut pages: Vec<_> = fs::read_dir(&releases)
        .map(|dir| dir.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    pages.sort();
    for page in pages
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
    {
        println!("cargo:rerun-if-changed={}", page.display());
        for line in fs::read_to_string(page).unwrap_or_default().lines() {
            if let Some(rest) = line.strip_prefix("| **v")
                && let Some((version, _)) = rest.split_once("**")
            {
                versions.push(version.to_string());
            }
        }
    }
    embed(&out_dir.join("release-versions.txt"), &versions.join("\n"));
}

/// Write `text` to `out` for `include_str!`, leaving an unchanged file alone so `bynk` isn't recompiled.
fn embed(out: &PathBuf, text: &str) {
    if fs::read_to_string(out).ok().as_deref() != Some(text) {
        fs::write(out, text).expect("write an embedded Book file");
    }
}
