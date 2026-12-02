//! `tools.toml` (S4.2, #4910): the tool versions CI installs, in one file. This holds the real tree
//! to it, shows that a bump of one tool changes one file and leaves nothing else to do by hand, and
//! that drift of each kind fails `cargo xtask sync --check` with the file named.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use xtask::tools::{
    DEPLOY_WORKFLOW, INSTALL_BINARYEN, INSTALL_TOOL, KEYS, TOOLS_FILE, drift, input_files, load,
};

fn real_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// A scratch copy of the files the pin check reads.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bynk-tool-pins-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for relative in input_files(&real_root()) {
        let to = dir.join(&relative);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(real_root().join(&relative), &to)
            .unwrap_or_else(|e| panic!("copy {relative}: {e}"));
    }
    dir
}

fn read(root: &Path, relative: &str) -> String {
    fs::read_to_string(root.join(relative)).unwrap_or_else(|e| panic!("read {relative}: {e}"))
}

/// Every file of the scratch tree and its text, to see which a bump changed.
fn snapshot(root: &Path) -> BTreeMap<String, String> {
    input_files(root)
        .into_iter()
        .map(|f| (f.clone(), read(root, &f)))
        .collect()
}

fn changed(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    after
        .iter()
        .filter(|(f, t)| before.get(*f) != Some(*t))
        .map(|(f, _)| f.clone())
        .collect()
}

fn have_bash() -> bool {
    let ok = Command::new("bash").arg("--version").output().is_ok();
    assert!(ok || !cfg!(target_os = "linux"), "bash is required");
    ok
}

/// What `scripts/ci/read-pin.sh <key>` prints, run from `root`.
fn read_pin(root: &Path, key: &str) -> String {
    let out = Command::new("bash")
        .arg(root.join("scripts/ci/read-pin.sh"))
        .arg(key)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Set `key` in a scratch `tools.toml`.
fn bump(root: &Path, key: &str, to: &str) {
    let text = read(root, TOOLS_FILE);
    let line = text
        .lines()
        .find(|l| l.starts_with(&format!("{key} = \"")))
        .unwrap_or_else(|| panic!("no {key}"))
        .to_string();
    fs::write(
        root.join(TOOLS_FILE),
        text.replacen(&line, &format!("{key} = \"{to}\""), 1),
    )
    .unwrap();
}

#[test]
fn the_real_tree_has_no_drift() {
    let found = drift(&real_root()).unwrap();
    assert_eq!(
        found,
        Vec::<String>::new(),
        "run `cargo xtask sync --check`:\n{found:?}"
    );
}

#[test]
fn the_values_are_the_ones_ci_pinned_before_the_file_existed() {
    // S4.2 moves where the pins live; it bumps none. These are the values the workflows and
    // scripts held when the file was introduced.
    let pins = load(&real_root()).unwrap();
    assert_eq!(pins["nextest"], "0.9");
    assert_eq!(pins["binaryen"], "120");
    assert_eq!(
        pins["binaryen-sha256-linux-x64"],
        "ddb097af51d1bdb17300d986b0de7d97422f1933dedb4c9eda3510e0bf4076cc"
    );
    assert_eq!(pins["wrangler-deploy"], "4.112.0");
    assert_eq!(pins.keys().map(String::as_str).collect::<Vec<_>>(), KEYS);
}

#[test]
fn the_reader_answers_with_the_file_for_every_key() {
    if !have_bash() {
        return;
    }
    let pins = load(&real_root()).unwrap();
    for (key, value) in &pins {
        assert_eq!(&read_pin(&real_root(), key), value, "{key}");
    }
}

/// The slice's point: a bump of one tool is one edit, to one file, and nothing is left to do.
#[test]
fn bumping_a_tool_changes_one_file_and_leaves_no_drift() {
    if !have_bash() {
        return;
    }
    for (key, to) in [
        ("nextest", "0.10"),
        ("binaryen", "121"),
        (
            "binaryen-sha256-linux-x64",
            "0000000000000000000000000000000000000000000000000000000000000001",
        ),
        ("wrangler-deploy", "4.200.1"),
    ] {
        let root = scratch(key);
        let before = snapshot(&root);
        bump(&root, key, to);
        assert_eq!(changed(&before, &snapshot(&root)), [TOOLS_FILE], "{key}");
        assert_eq!(read_pin(&root, key), to, "{key}: the reader sees the bump");
        assert_eq!(
            drift(&root).unwrap(),
            Vec::<String>::new(),
            "{key}: nothing else to do"
        );
        let _ = fs::remove_dir_all(root);
    }
}

/// wasm-bindgen is the exception that proves the rule: its source is `Cargo.lock`, which
/// Dependabot bumps, and the reader follows it.
#[test]
fn a_dependabot_bump_of_the_lockfile_moves_wasm_bindgen_cli_and_nothing_else() {
    if !have_bash() {
        return;
    }
    let root = scratch("wasm-bindgen");
    let before = snapshot(&root);
    let lock = read(&root, "Cargo.lock");
    let from = read_pin(&root, "wasm-bindgen-cli");
    let block = format!("name = \"wasm-bindgen\"\nversion = \"{from}\"");
    assert!(
        lock.contains(&block),
        "the lockfile holds the crate's entry"
    );
    fs::write(
        root.join("Cargo.lock"),
        lock.replacen(&block, "name = \"wasm-bindgen\"\nversion = \"0.2.999\"", 1),
    )
    .unwrap();
    assert_eq!(changed(&before, &snapshot(&root)), ["Cargo.lock"]);
    assert_eq!(read_pin(&root, "wasm-bindgen-cli"), "0.2.999");
    assert_eq!(drift(&root).unwrap(), Vec::<String>::new());
    let _ = fs::remove_dir_all(root);
}

/// Each kind of drift fails, with the file named.
#[test]
fn drift_of_each_kind_is_named() {
    // (tag, file to edit, the edit, text the one drift line must contain)
    type Edit = Box<dyn Fn(&str) -> String>;
    let cases: Vec<(&str, &str, Edit, &str)> = vec![
        (
            "nextest-version-in-a-workflow",
            ".github/workflows/ci.yml",
            Box::new(|t| t.replacen("tool: nextest\n", "tool: nextest@0.8\n", 1)),
            "ci.yml:",
        ),
        (
            "wasm-bindgen-version-in-a-workflow",
            ".github/workflows/release.yml",
            Box::new(|t| {
                t.replacen(
                    "tool: wasm-bindgen-cli\n",
                    "tool: wasm-bindgen-cli@0.2.127\n",
                    1,
                )
            }),
            "release.yml:",
        ),
        (
            "wrangler-in-the-deploy",
            DEPLOY_WORKFLOW,
            Box::new(|t| t.replacen("\"$WRANGLER_SPEC\"", "wrangler@4.112.0", 1)),
            "hard-codes a Wrangler version",
        ),
        (
            "binaryen-version-in-the-script",
            INSTALL_BINARYEN,
            Box::new(|t| t.replacen("VERSION=\"$(\"$pin\" binaryen)\"", "VERSION=120", 1)),
            "holds a binaryen version or digest of its own",
        ),
        (
            "binaryen-digest-in-the-script",
            INSTALL_BINARYEN,
            Box::new(|t| {
                t.replacen(
                    "sha256=\"$(\"$pin\" binaryen-sha256-linux-x64)\"",
                    "sha256=ddb097af51d1bdb17300d986b0de7d97422f1933dedb4c9eda3510e0bf4076cc",
                    1,
                )
            }),
            "holds a binaryen version or digest of its own",
        ),
        (
            "installer-stopped-reading-the-pins",
            INSTALL_TOOL,
            Box::new(|t| t.replace("read-pin.sh", "something-else.sh")),
            "does not read the pins",
        ),
        (
            "a-key-removed",
            TOOLS_FILE,
            Box::new(|t| {
                t.lines()
                    .filter(|l| !l.starts_with("nextest ="))
                    .collect::<Vec<_>>()
                    .join("\n")
                    + "\n"
            }),
            "has no `nextest`",
        ),
        (
            "an-unknown-key",
            TOOLS_FILE,
            Box::new(|t| format!("{t}cargo-audit = \"0.21\"\n")),
            "unknown key `cargo-audit`",
        ),
        (
            "a-digest-that-is-not-one",
            TOOLS_FILE,
            Box::new(|t| t.replacen("ddb097af", "DDB097AF", 1)),
            "64 lowercase hex digits",
        ),
    ];
    for (tag, file, edit, wants) in cases {
        let root = scratch(tag);
        assert_eq!(
            drift(&root).unwrap(),
            Vec::<String>::new(),
            "{tag}: the copy starts sound"
        );
        let text = read(&root, file);
        let new = edit(&text);
        assert_ne!(new, text, "{tag}: the edit changed nothing");
        fs::write(root.join(file), new).unwrap();
        let found = drift(&root).unwrap();
        assert!(!found.is_empty(), "{tag}: no drift reported");
        assert!(
            found.iter().any(|l| l.contains(wants))
                && found
                    .iter()
                    .any(|l| l.contains(file.rsplit('/').next().unwrap())),
            "{tag}: expected `{wants}` naming {file}: {found:?}"
        );
        let _ = fs::remove_dir_all(root);
    }
}

#[test]
fn a_floating_wrangler_line_is_not_drift() {
    // The registry canary runs `wrangler@4` on purpose (it checks the service against the newest).
    assert!(read(&real_root(), ".github/workflows/registry-canary.yml").contains("wrangler@4"));
    assert_eq!(drift(&real_root()).unwrap(), Vec::<String>::new());
}

/// The installers really use the pins: run each with a stand-in for the download script that
/// records its arguments and stops, and read what it was asked to fetch. Nothing is downloaded.
#[cfg(unix)]
#[test]
fn the_installers_ask_for_the_pinned_versions() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("installers");
    // The scripts run from a copy beside a stub `gh-release-fetch.sh`.
    let run = |script: &str, args: &[&str]| -> String {
        let fetch = root.join("scripts/ci/gh-release-fetch.sh");
        // To a file: the installer reads `--latest`'s answer through `$(...)`, which would eat stdout.
        let log = root.join("fetch.log");
        let _ = fs::remove_file(&log);
        fs::write(
            &fetch,
            format!(
                "#!/usr/bin/env bash\necho \"FETCH $*\" >> {}\nexit 3\n",
                log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&fetch, fs::Permissions::from_mode(0o755)).unwrap();
        let out = Command::new("bash")
            .arg(root.join(script))
            .args(args)
            .env("RUNNER_OS", "Linux")
            .env("RUNNER_ARCH", "X64")
            .env("RUNNER_TEMP", &root)
            .env("GITHUB_PATH", root.join("path"))
            .current_dir(&root)
            .output()
            .unwrap();
        format!(
            "{}{}{}",
            fs::read_to_string(&log).unwrap_or_default(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };
    let pins = load(&root).unwrap();

    // nextest, named without a version, is the newest release of tools.toml's line.
    let out = run(INSTALL_TOOL, &["nextest"]);
    assert!(
        out.contains(&format!(
            "FETCH --latest nextest-rs/nextest cargo-nextest-{}.",
            pins["nextest"]
        )),
        "{out}"
    );
    // wasm-bindgen-cli, named without a version, is the lockfile's exact version.
    let locked = read_pin(&root, "wasm-bindgen-cli");
    let out = run(INSTALL_TOOL, &["wasm-bindgen-cli"]);
    assert!(
        out.contains(&format!("FETCH wasm-bindgen/wasm-bindgen {locked} ")),
        "{out}"
    );
    // binaryen: the release and the digest are tools.toml's.
    let out = run(INSTALL_BINARYEN, &[]);
    let asset = format!("binaryen-version_{}-x86_64-linux.tar.gz", pins["binaryen"]);
    assert!(
        out.contains(&format!(
            "FETCH WebAssembly/binaryen version_{} {asset} ",
            pins["binaryen"]
        )) && out.contains(&pins["binaryen-sha256-linux-x64"]),
        "{out}"
    );
    // A bump reaches the installer with no other edit.
    bump(&root, "binaryen", "121");
    bump(&root, "binaryen-sha256-linux-x64", &"a".repeat(64));
    let out = run(INSTALL_BINARYEN, &[]);
    assert!(
        out.contains("version_121 binaryen-version_121-x86_64-linux.tar.gz"),
        "{out}"
    );
    assert!(out.contains(&"a".repeat(64)), "{out}");
    let _ = fs::remove_dir_all(root);
}
