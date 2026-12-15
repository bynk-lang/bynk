//! #2463: embed the Bynk Book in the driver, so `bynk book` answers from the
//! text that matches this exact toolchain — offline, with no file to install
//! beside the binary (the extension downloads `bynk` as a single file).
//!
//! What is embedded (#5367, #5450): the Book bundle (`site/public/llms-full.txt`, which
//! `site/scripts/build-llms-full.mjs` generates and the site gitignores), the alias table
//! (`site/src/data/book-aliases.json`), the Upgrading page and the list of every released
//! version (from the release pages), for `bynk upgrade-notes`. Each is read from `../site/` when
//! that is there, which is every build from the repository. A crate package has no `site/`, so
//! `cargo xtask stage-crate-assets` copies the same files into `embedded/` before `cargo publish`
//! and `include` in `Cargo.toml` carries them, so `cargo install bynk` embeds them too. A build
//! with neither — a plain `cargo build` before the bundle is generated — embeds the Book bundle
//! and the Upgrading page empty, which `bynk book` and `bynk upgrade-notes` report so callers can
//! fall back to the hosted pages.
//!
//! The names and sources are in `embed_support.rs`, shared with the xtask that stages them.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[path = "embed_support.rs"]
mod embed_support;

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let site = manifest.join("../site");
    let staged = manifest.join("embedded");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=embed_support.rs");
    // A missing path is always stale to Cargo, so watching a (gitignored, often absent) file
    // itself would rerun this script on every build. Watch the directory it lives in when there
    // is one — it changes when the file appears or is regenerated.
    watch_dir(&staged);

    for (name, under_site) in embed_support::SITE_INPUTS {
        let source = site.join(under_site);
        if let Some(dir) = source.parent() {
            watch_dir(dir);
        }
        let text = fs::read_to_string(&source)
            .or_else(|_| fs::read_to_string(staged.join(name)))
            .unwrap_or_else(|_| empty(name).to_string());
        embed(&out_dir.join(name), &text);
    }

    let releases = site.join(embed_support::RELEASES_DIR);
    watch_dir(&releases);
    let versions = if releases.is_dir() {
        embed_support::release_versions(&releases)
    } else {
        fs::read_to_string(staged.join(embed_support::RELEASE_VERSIONS)).unwrap_or_default()
    };
    embed(&out_dir.join(embed_support::RELEASE_VERSIONS), &versions);
}

/// What an input that is neither under `site/` nor staged embeds: an empty alias table is `[]`.
fn empty(name: &str) -> &'static str {
    if name == "book-aliases.json" {
        "[]"
    } else {
        ""
    }
}

fn watch_dir(dir: &Path) {
    if dir.is_dir() {
        println!("cargo:rerun-if-changed={}", dir.display());
    }
}

/// Write `text` to `out` for `include_str!`, leaving an unchanged file alone so `bynk` isn't recompiled.
fn embed(out: &Path, text: &str) {
    if fs::read_to_string(out).ok().as_deref() != Some(text) {
        fs::write(out, text).expect("write an embedded Book file");
    }
}
