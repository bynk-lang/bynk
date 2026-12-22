//! `cargo xtask stage-crate-assets` (#5450): put the site files `bynk` embeds into the crate package.
//!
//! `bynk/build.rs` reads the Book bundle, the alias table, the Upgrading page and the release
//! list from `../site/`, which a crate package does not contain, so `cargo install bynk` would
//! embed none of them. This copies them into `bynk/embedded/` (gitignored; `include` in
//! `bynk/Cargo.toml` carries it into the package) and then asks Cargo what the package would
//! hold, failing if any of them is missing, so a publish cannot silently ship without them.
//! `cargo publish` of `bynk` needs `--allow-dirty` after this, because Cargo counts the ignored,
//! included files as uncommitted.

use std::path::Path;
use std::process::Command;

#[path = "../../bynk/embed_support.rs"]
mod embed_support;

/// The directory under `bynk/` the build falls back to.
pub const STAGED_DIR: &str = "bynk/embedded";

/// Copy every embedded file into `bynk/embedded/` under `root`; the file names written.
pub fn stage(root: &Path) -> Result<Vec<&'static str>, String> {
    let site = root.join("site");
    let out = root.join(STAGED_DIR);
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    for (name, under_site) in embed_support::SITE_INPUTS {
        let from = site.join(under_site);
        let text = std::fs::read_to_string(&from).map_err(|e| {
            let hint = if name == "book.txt" {
                " (generate it first: `node site/scripts/build-diagnostics-index.mjs` then `node site/scripts/build-llms-full.mjs`)"
            } else {
                ""
            };
            format!("cannot read {}: {e}{hint}", from.display())
        })?;
        std::fs::write(out.join(name), text)
            .map_err(|e| format!("cannot write {}: {e}", out.join(name).display()))?;
    }
    let versions = embed_support::release_versions(&site.join(embed_support::RELEASES_DIR));
    if versions.is_empty() {
        return Err("no released versions found under the release pages".to_string());
    }
    let to = out.join(embed_support::RELEASE_VERSIONS);
    std::fs::write(&to, versions).map_err(|e| format!("cannot write {}: {e}", to.display()))?;
    Ok(embed_support::names())
}

/// The embedded files a `cargo package --list` output does not carry.
pub fn missing_from_package(list: &str) -> Vec<String> {
    let listed: Vec<&str> = list.lines().map(str::trim).collect();
    embed_support::names()
        .into_iter()
        .map(|name| format!("embedded/{name}"))
        .filter(|path| !listed.contains(&path.as_str()))
        .collect()
}

/// Stage the files, then check the package would carry them.
pub fn run(root: &Path) -> Result<(), String> {
    let names = stage(root)?;
    let output = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "package",
            "--locked",
            "-p",
            "bynk",
            "--list",
            "--allow-dirty",
        ])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run cargo package: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo package --list failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let missing = missing_from_package(&String::from_utf8_lossy(&output.stdout));
    if !missing.is_empty() {
        return Err(format!(
            "the `bynk` package would not carry {}: check `include` in bynk/Cargo.toml",
            missing.join(", ")
        ));
    }
    println!(
        "stage-crate-assets: staged {} and the package carries them",
        names.join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_list_missing_a_file_is_reported() {
        let full: String = embed_support::names()
            .iter()
            .map(|n| format!("embedded/{n}\n"))
            .collect();
        assert!(missing_from_package(&full).is_empty());
        let short = full.replace("embedded/upgrading.md\n", "");
        assert_eq!(missing_from_package(&short), ["embedded/upgrading.md"]);
    }

    #[test]
    fn the_manifest_includes_the_staged_directory_and_the_build_script_support_file() {
        let manifest = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../bynk/Cargo.toml"),
        )
        .expect("read bynk/Cargo.toml");
        for needed in ["\"/embedded/**\"", "\"/embed_support.rs\"", "\"/build.rs\""] {
            assert!(
                manifest.contains(needed),
                "bynk/Cargo.toml `include` must list {needed}, or the crate package loses it"
            );
        }
    }

    #[test]
    fn release_versions_reads_the_titles_and_the_versioned_rows() {
        let dir = std::env::temp_dir().join(format!("bynk-crate-assets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.md"),
            "---\ntitle: v1.0.0-rc.2\n---\n| **#5567** | z |\n| **v1.0.0-rc.2** | x |\n| not a row |\n| **v0.9.0** | y |\n",
        )
        .unwrap();
        assert_eq!(embed_support::release_versions(&dir), "1.0.0-rc.2\n0.9.0");
        std::fs::remove_dir_all(&dir).ok();
    }
}
