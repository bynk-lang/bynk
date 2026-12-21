//! S5 of the standard-library track (#5351): `[package] toolchain`, the oldest `bynk` a package
//! compiles with, over the real binary.
//!
//! Pinned here: a dependency (path, here) or the root package that needs a newer `bynk` is refused
//! with `bynk.package.toolchain_too_old`, naming both versions; a minimum this `bynk` meets is
//! silent; a value that is not a bare semver version is a manifest error.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const NOW: &str = env!("CARGO_PKG_VERSION");

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("toolchain_key")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

/// `bynk check --format short` in `cwd`: (exit code, both streams).
fn check(cwd: &Path) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args(["check", "--format", "short"])
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn");
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

/// A workspace with `packages/money` (its `[package]` carrying `toolchain_line`) and `apps/shop`.
fn workspace(root: &Path, toolchain_line: &str) -> PathBuf {
    write(
        &root.join("bynk.toml"),
        "[workspace]\nmembers = [\"packages/*\", \"apps/*\"]\n",
    );
    write(
        &root.join("packages/money/bynk.toml"),
        &format!(
            "[package]\nname = \"acme-labs/money\"\nversion = \"1.4.0\"\n{toolchain_line}exports = [\"currency\"]\n"
        ),
    );
    write(
        &root.join("packages/money/src/currency.bynk"),
        "commons currency\n\nfn double(c: Int) -> Int {\n  c * 2\n}\n",
    );
    let shop = root.join("apps/shop");
    write(
        &shop.join("bynk.toml"),
        "[project]\nname = \"shop\"\n\n[dependencies]\nmoney = { package = \"acme-labs/money\", path = \"../../packages/money\" }\n",
    );
    write(
        &shop.join("src/pricing.bynk"),
        "commons pricing\n\nuses money.currency\n\nfn total(n: Int) -> Int {\n  double(n)\n}\n",
    );
    shop
}

#[test]
fn a_path_dependency_that_needs_a_newer_bynk_is_refused() {
    let shop = workspace(&scratch("dep_too_new"), "toolchain = \"99.0.0\"\n");
    let (code, out) = check(&shop);
    assert_eq!(code, 1, "{out}");
    let line = format!(
        "error[bynk.package.toolchain_too_old]: `acme-labs/money` 1.4.0 needs bynk 99.0.0 or newer; this is bynk {NOW}"
    );
    assert!(out.contains(&line), "missing {line}\n{out}");
}

/// #5565: a dependency written for a later edition can't be read here. Its minimum names the `bynk`
/// to upgrade to, so that is what is reported; without one, the edition is.
#[test]
fn a_dependency_in_an_unknown_edition_reports_its_minimum_first() {
    let edition = "edition = \"2030\"\n";
    let shop = workspace(
        &scratch("dep_edition_minimum"),
        &format!("toolchain = \"99.0.0\"\n{edition}"),
    );
    let (code, out) = check(&shop);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("`acme-labs/money` 1.4.0 needs bynk 99.0.0 or newer") && !out.contains("2030"),
        "{out}"
    );

    for minimum in ["", "toolchain = \"0.1.0\"\n"] {
        let shop = workspace(&scratch("dep_edition"), &format!("{minimum}{edition}"));
        let (code, out) = check(&shop);
        assert_eq!(code, 1, "{out}");
        assert!(
            out.contains("`[package]` `edition` is \"2030\", which this bynk doesn't know"),
            "{out}"
        );
    }
}

#[test]
fn a_minimum_this_bynk_meets_is_silent() {
    for min in [NOW, "0.1.0"] {
        let shop = workspace(&scratch("dep_ok"), &format!("toolchain = \"{min}\"\n"));
        let (code, out) = check(&shop);
        assert_eq!(code, 0, "toolchain = {min}: {out}");
    }
}

#[test]
fn the_root_package_is_checked_too() {
    let dir = scratch("root_too_new");
    write(
        &dir.join("bynk.toml"),
        "[package]\nname = \"acme-labs/money\"\nversion = \"1.4.0\"\ntoolchain = \"99.0.0\"\n",
    );
    write(
        &dir.join("src/currency.bynk"),
        "commons currency\n\nfn double(c: Int) -> Int {\n  c * 2\n}\n",
    );
    let (code, out) = check(&dir);
    assert_eq!(code, 1, "{out}");
    let line = format!(
        "error[bynk.package.toolchain_too_old]: this package's `[package] toolchain` is 99.0.0, but this is bynk {NOW}"
    );
    assert!(out.contains(&line), "missing {line}\n{out}");
}

#[test]
fn a_value_that_is_not_a_bare_version_is_a_manifest_error() {
    for bad in [">=0.9", "^0.925.0", "0.925", "latest"] {
        let dir = scratch("bad_value");
        write(
            &dir.join("bynk.toml"),
            &format!("[package]\nname = \"acme-labs/money\"\ntoolchain = \"{bad}\"\n"),
        );
        write(
            &dir.join("src/currency.bynk"),
            "commons currency\n\nfn double(c: Int) -> Int {\n  c * 2\n}\n",
        );
        let (code, out) = check(&dir);
        assert_eq!(code, 1, "{bad}: {out}");
        assert!(
            out.contains(&format!("`{bad}` isn't a bare semver version")),
            "{bad}: {out}"
        );
    }
}
