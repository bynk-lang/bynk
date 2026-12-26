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
    // Only where the bash is the one the scripts are written for. On a Windows runner `bash` on
    // the test's PATH is not the Git Bash the workflows use (it can be the WSL launcher), so a test
    // that runs a script there sees nothing; every other bash-driven test in this crate is
    // `cfg(unix)` for the same reason. Linux and macOS run them.
    if !cfg!(unix) {
        return false;
    }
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
        ("ziglang", "0.18.0"),
        ("cargo-zigbuild", "0.26.0"),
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
            "wrangler-read-inside-an-echo",
            DEPLOY_WORKFLOW,
            Box::new(|t| {
                t.replacen(
                    "version=\"$(bash scripts/ci/read-pin.sh wrangler-deploy)\"",
                    "echo \"spec=wrangler@$(bash scripts/ci/read-pin.sh wrangler-deploy)\" >> \"$GITHUB_OUTPUT\"",
                    1,
                )
            }),
            "does not read its Wrangler into a variable",
        ),
        (
            "wrangler-guard-removed",
            DEPLOY_WORKFLOW,
            Box::new(|t| t.replacen("=~ ^[0-9]+\\.[0-9]+\\.[0-9]+$ ]]", "=~ ^.*$ ]]", 1)),
            "does not refuse a Wrangler version that is not a full x.y.z",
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
            "cargo-deny-back-on-the-container-action",
            ".github/workflows/ci.yml",
            Box::new(|t| {
                t.replacen(
                    "run: cargo deny --manifest-path",
                    "uses: EmbarkStudios/cargo-deny-action@v2 # --manifest-path",
                    1,
                )
            }),
            "uses EmbarkStudios/cargo-deny-action",
        ),
        (
            "cargo-deny-given-a-version-in-a-workflow",
            ".github/workflows/audit.yml",
            Box::new(|t| t.replacen("tool: cargo-deny", "tool: cargo-deny@0.22.2", 1)),
            "names a version for `cargo-deny`",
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

/// Run `read-pin.sh key` in `root` and return (success, stdout, stderr).
fn try_read_pin(root: &Path, key: &str) -> (bool, String, String) {
    let out = Command::new("bash")
        .arg(root.join("scripts/ci/read-pin.sh"))
        .arg(key)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The reader fails closed (ruling on #4910): a missing or repeated key, an empty value and a
/// value that is not a quoted string each exit non-zero with a reason and print nothing, because an
/// installer would read an empty answer as "the newest release" and carry on.
#[test]
fn the_reader_fails_closed() {
    if !have_bash() {
        return;
    }
    let root = scratch("fails-closed");
    fs::write(
        root.join(TOOLS_FILE),
        "ok = \"1\"\nwith-comment = \"2\" # a note\nempty = \"\"\ntwice = \"1\"\ntwice = \"2\"\nbare = 3\n",
    )
    .unwrap();
    for (key, wants) in [
        ("missing", "has no 'missing'"),
        ("empty", "an empty value for 'empty'"),
        ("twice", "'twice' 2 times"),
        ("bare", "not a quoted string"),
        ("a.b", "is not a key"),
        ("a b", "is not a key"),
    ] {
        let (ok, out, err) = try_read_pin(&root, key);
        assert!(!ok, "{key} must fail");
        assert_eq!(out, "", "{key}: nothing on stdout");
        assert!(err.contains(wants), "{key}: {err}");
    }
    // A good key, with and without a trailing comment, still answers.
    assert_eq!(
        try_read_pin(&root, "ok"),
        (true, "1\n".into(), String::new())
    );
    assert_eq!(try_read_pin(&root, "with-comment").1, "2\n");
    // No file at all.
    fs::remove_file(root.join(TOOLS_FILE)).unwrap();
    let (ok, out, err) = try_read_pin(&root, "nextest");
    assert!(
        !ok && out.is_empty() && err.contains("no tools.toml"),
        "{err}"
    );
    let _ = fs::remove_dir_all(root);
}

/// The same for the lockfile's answer: no `wasm-bindgen`, two of them, or one with no version.
#[test]
fn the_reader_fails_closed_on_the_lockfile_too() {
    if !have_bash() {
        return;
    }
    let root = scratch("lock-fails-closed");
    let entry = |v: &str| format!("[[package]]\nname = \"wasm-bindgen\"\nversion = \"{v}\"\n\n");
    for (lock, wants) in [
        (
            "[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\n",
            "no wasm-bindgen",
        ),
        (
            &format!("{}{}", entry("0.2.1"), entry("0.2.2")),
            "more than one wasm-bindgen",
        ),
        (&entry(""), "no wasm-bindgen with a version"),
    ] {
        fs::write(root.join("Cargo.lock"), lock).unwrap();
        let (ok, out, err) = try_read_pin(&root, "wasm-bindgen-cli");
        assert!(
            !ok && out.is_empty() && err.contains(wants),
            "{wants}: {out:?} {err}"
        );
    }
    fs::write(root.join("Cargo.lock"), entry("0.2.9")).unwrap();
    assert_eq!(try_read_pin(&root, "wasm-bindgen-cli").1, "0.2.9\n");
    let _ = fs::remove_dir_all(root);
}

/// An installer whose pin cannot be read stops, and asks nothing of the network: it never falls
/// back to "the newest release" (ruling on #4910).
#[cfg(unix)]
#[test]
fn an_installer_stops_when_its_pin_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("installer-stops");
    let fetch = root.join("scripts/ci/gh-release-fetch.sh");
    let log = root.join("fetch.log");
    fs::write(
        &fetch,
        format!(
            "#!/usr/bin/env bash\necho \"FETCH $*\" >> {}\nexit 3\n",
            log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fetch, fs::Permissions::from_mode(0o755)).unwrap();
    let run = |script: &str, args: &[&str]| {
        Command::new("bash")
            .arg(root.join(script))
            .args(args)
            .env("RUNNER_OS", "Linux")
            .env("RUNNER_ARCH", "X64")
            .env("RUNNER_TEMP", &root)
            .env("GITHUB_PATH", root.join("path"))
            .output()
            .unwrap()
    };
    let pins = read(&root, TOOLS_FILE);
    for (script, args, break_key) in [
        (INSTALL_TOOL, vec!["nextest"], "nextest"),
        (INSTALL_BINARYEN, vec![], "binaryen"),
        (INSTALL_BINARYEN, vec![], "binaryen-sha256-linux-x64"),
    ] {
        for broken in [
            // The key is gone, or its value is empty.
            pins.lines()
                .filter(|l| !l.starts_with(&format!("{break_key} = ")))
                .collect::<Vec<_>>()
                .join("\n"),
            pins.lines()
                .map(|l| {
                    if l.starts_with(&format!("{break_key} = ")) {
                        format!("{break_key} = \"\"")
                    } else {
                        l.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ] {
            fs::write(root.join(TOOLS_FILE), broken).unwrap();
            let _ = fs::remove_file(&log);
            let out = run(script, &args);
            assert!(
                !out.status.success(),
                "{script} {args:?} without {break_key} must stop"
            );
            assert!(
                !log.exists(),
                "{script}: it must not have asked for anything: {:?}",
                fs::read_to_string(&log)
            );
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("read-pin"),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
    let _ = fs::remove_dir_all(root);
}

/// The slice must not weaken the digest check on binaryen (ruling on #4910): the install still
/// verifies the download against the sha256 recorded in `tools.toml`. Run for real with a stand-in
/// `curl` that serves a small fake release: the right digest installs it, a wrong one does not.
#[cfg(unix)]
#[test]
fn a_wrong_binaryen_digest_still_fails_the_install() {
    use std::os::unix::fs::PermissionsExt;
    if !have_bash() {
        return;
    }
    let root = scratch("digest");
    // The real download script, which does the verifying; only `curl` is replaced.
    fs::copy(
        real_root().join("scripts/ci/gh-release-fetch.sh"),
        root.join("scripts/ci/gh-release-fetch.sh"),
    )
    .unwrap();
    let pins = load(&root).unwrap();
    let version = pins["binaryen"].clone();
    let asset = format!("binaryen-version_{version}-x86_64-linux.tar.gz");
    // A fake release: the tarball holds bin/wasm-opt, which reports the pinned version.
    let pack = root.join("pack");
    let top = pack.join(format!("binaryen-version_{version}/bin"));
    fs::create_dir_all(&top).unwrap();
    let wasm_opt = top.join("wasm-opt");
    fs::write(
        &wasm_opt,
        format!("#!/bin/sh\necho \"wasm-opt version {version} (version_{version})\"\n"),
    )
    .unwrap();
    fs::set_permissions(&wasm_opt, fs::Permissions::from_mode(0o755)).unwrap();
    let tarball = root.join(&asset);
    let status = Command::new("tar")
        .args(["-czf"])
        .arg(&tarball)
        .arg("-C")
        .arg(&pack)
        .arg(format!("binaryen-version_{version}"))
        .status()
        .unwrap();
    assert!(status.success());
    let sum = Command::new("sha256sum").arg(&tarball).output().unwrap();
    let digest = String::from_utf8_lossy(&sum.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string();
    assert_eq!(digest.len(), 64);
    // The stand-in curl answers the two API calls gh-release-fetch.sh makes.
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let curl = bin.join("curl");
    fs::write(
        &curl,
        format!(
            "#!/bin/sh\nout=\"\"; url=\"\"\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    -o) out=\"$2\"; shift 2 ;;\n    -H|--proto|--retry|--retry-delay) shift 2 ;;\n    -*) shift ;;\n    *) url=\"$1\"; shift ;;\n  esac\ndone\ncase \"$url\" in\n  */releases/tags/version_{version}) printf '%s' '{{\"assets\":[{{\"name\":\"{asset}\",\"id\":7,\"digest\":null}}]}}' ;;\n  */releases/assets/7) cp {tar} \"$out\" ;;\n  *) echo \"unexpected url $url\" >&2; exit 22 ;;\nesac\n",
            tar = tarball.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let install = |temp: &str| {
        let temp = root.join(temp);
        fs::create_dir_all(&temp).unwrap();
        let out = Command::new("bash")
            .arg(root.join(INSTALL_BINARYEN))
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("RUNNER_OS", "Linux")
            .env("RUNNER_ARCH", "X64")
            .env("RUNNER_TEMP", &temp)
            .env("GITHUB_PATH", temp.join("path"))
            .env("GH_TOKEN", "not-a-token")
            .output()
            .unwrap();
        (out, temp)
    };

    // The digest in tools.toml is the tarball's: it installs, and puts bin/ on the path.
    bump(&root, "binaryen-sha256-linux-x64", &digest);
    let (out, temp) = install("right");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains(&format!("verified sha256 {digest}")),
        "{said}"
    );
    assert!(
        fs::read_to_string(temp.join("path"))
            .unwrap()
            .contains(&format!("binaryen-{version}/bin"))
    );

    // Any other digest in tools.toml fails the install, naming both, and installs nothing.
    let wrong = "0".repeat(63) + "1";
    bump(&root, "binaryen-sha256-linux-x64", &wrong);
    let (out, temp) = install("wrong");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        !out.status.success(),
        "a wrong digest must fail the install"
    );
    assert!(
        said.contains("does not match the pinned")
            && said.contains(&wrong)
            && said.contains(&digest),
        "{said}"
    );
    assert!(!temp.join("path").exists(), "nothing is put on the path");
    let _ = fs::remove_dir_all(root);
}

/// The deploy reads its Wrangler in a step of its own, and a failed read must stop that step: run
/// the step's real script the way Actions does (`bash -eo pipefail`) against a pin file that cannot
/// be read, and require it to fail and to write no `spec=` (review of #4918: an `echo` around the
/// command substitution would have written `wrangler@`, which npm resolves to the newest release).
#[test]
fn a_failed_read_stops_the_deploys_wrangler_step() {
    if !have_bash() {
        return;
    }
    let root = scratch("deploy-step");
    let yaml = read(&root, DEPLOY_WORKFLOW);
    let after = yaml
        .split("- name: Read the pinned Wrangler")
        .nth(1)
        .expect("the step");
    let script: String = after
        .lines()
        .skip_while(|l| !l.trim_start().starts_with("run: |"))
        .skip(1)
        .take_while(|l| l.starts_with("          "))
        .map(|l| format!("{}\n", l.trim_start()))
        .collect();
    assert!(script.contains("read-pin.sh wrangler-deploy"), "{script}");
    let run = |root: &Path| {
        let output = root.join("github-output");
        let _ = fs::remove_file(&output);
        let out = Command::new("bash")
            .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", &script])
            .env("GITHUB_OUTPUT", &output)
            .current_dir(root)
            .output()
            .unwrap();
        (
            out.status.success(),
            fs::read_to_string(&output).unwrap_or_default(),
        )
    };
    // With the pin readable, it writes the spec.
    assert_eq!(run(&root), (true, "spec=wrangler@4.112.0\n".to_string()));
    // With it missing, empty or repeated, the step fails and writes nothing.
    let good = read(&root, TOOLS_FILE);
    let no_key: String = good
        .lines()
        .filter(|l| !l.starts_with("wrangler-deploy ="))
        .map(|l| format!("{l}\n"))
        .collect();
    let empty = good.replace("wrangler-deploy = \"4.112.0\"", "wrangler-deploy = \"\"");
    let twice = format!("{good}wrangler-deploy = \"4.1.0\"\n");
    // A value that is not a full x.y.z must not reach npx either (the ruling on #4918).
    let with = |v: &str| {
        good.replace(
            "wrangler-deploy = \"4.112.0\"",
            &format!("wrangler-deploy = \"{v}\""),
        )
    };
    let mut cases = vec![
        ("a missing key", no_key),
        ("an empty value", empty),
        ("a repeated key", twice),
    ];
    for v in [
        "4",
        "4.112",
        "latest",
        "^4.112.0",
        "4.112.0-rc.1",
        "4.112.0 --yes",
        "v4.112.0",
    ] {
        cases.push((v, with(v)));
    }
    for (what, broken) in cases {
        fs::write(root.join(TOOLS_FILE), broken).unwrap();
        let (ok, written) = run(&root);
        assert!(!ok, "{what} must stop the step");
        assert_eq!(written, "", "{what}: the step wrote {written:?}");
    }
    let _ = fs::remove_dir_all(root);
}

/// A Windows checkout may turn the files' line endings into CRLF. The reader must answer the same,
/// for `tools.toml` and for the lockfile, and a carriage return must never reach its output: CRLF
/// and mixed endings answer the exact value, a CR-only file or a CR inside a value fails closed.
#[test]
fn the_reader_reads_crlf_files_and_never_lets_a_carriage_return_through() {
    if !have_bash() {
        return;
    }
    let root = scratch("crlf");
    let toml = read(&root, TOOLS_FILE);
    let lock = read(&root, "Cargo.lock");
    let pins = load(&real_root()).unwrap();
    let locked = read_pin(&real_root(), "wasm-bindgen-cli");
    let crlf = |t: &str| t.replace("\r\n", "\n").replace('\n', "\r\n");
    // Every second line CRLF, the others LF.
    let mixed = |t: &str| {
        t.lines()
            .enumerate()
            .map(|(i, l)| {
                if i % 2 == 0 {
                    format!("{l}\r\n")
                } else {
                    format!("{l}\n")
                }
            })
            .collect::<String>()
    };
    let mut seen = Vec::new();
    for (what, toml_text, lock_text) in [
        ("CRLF", crlf(&toml), crlf(&lock)),
        ("mixed", mixed(&toml), mixed(&lock)),
    ] {
        fs::write(root.join(TOOLS_FILE), toml_text).unwrap();
        fs::write(root.join("Cargo.lock"), lock_text).unwrap();
        for (key, value) in &pins {
            let (ok, out, err) = try_read_pin(&root, key);
            assert!(ok, "{what} {key}: {err}");
            assert_eq!(out, format!("{value}\n"), "{what} {key}");
            seen.push(out);
        }
        let (ok, out, err) = try_read_pin(&root, "wasm-bindgen-cli");
        assert!(ok, "{what}: {err}");
        assert_eq!(out, format!("{locked}\n"), "{what}");
        seen.push(out);
    }
    // Refused, never passed on: a CR-only file (one long line, which no key matches), a CR inside
    // a value, and a CR just before the closing quote.
    fs::write(root.join(TOOLS_FILE), toml.replace('\n', "\r")).unwrap();
    let (ok, out, err) = try_read_pin(&root, "nextest");
    assert!(
        !ok && out.is_empty(),
        "a CR-only file must fail: {out:?} {err}"
    );
    for (what, broken) in [
        (
            "a CR inside a value",
            toml.replace("nextest = \"0.9\"", "nextest = \"0.\r9\""),
        ),
        (
            "a CR before the closing quote",
            toml.replace("nextest = \"0.9\"", "nextest = \"0.9\r\""),
        ),
        (
            "a CR before the closing quote, CRLF file",
            crlf(&toml).replace("nextest = \"0.9\"", "nextest = \"0.9\r\""),
        ),
    ] {
        fs::write(root.join(TOOLS_FILE), broken).unwrap();
        let (ok, out, err) = try_read_pin(&root, "nextest");
        assert!(!ok, "{what} must fail");
        assert_eq!(out, "", "{what}: nothing on stdout");
        assert!(err.contains("control character"), "{what}: {err}");
    }
    // The same for the lockfile.
    fs::write(root.join(TOOLS_FILE), &toml).unwrap();
    let entry = format!("name = \"wasm-bindgen\"\nversion = \"{locked}\"");
    assert!(lock.contains(&entry));
    for (what, broken) in [
        ("a CR-only lockfile", lock.replace('\n', "\r")),
        (
            "a CR before the closing quote",
            lock.replace(
                &entry,
                &format!("name = \"wasm-bindgen\"\nversion = \"{locked}\r\""),
            ),
        ),
        (
            "a CR inside the version",
            lock.replace(&entry, "name = \"wasm-bindgen\"\nversion = \"0.2.1\r27\""),
        ),
    ] {
        fs::write(root.join("Cargo.lock"), broken).unwrap();
        let (ok, out, err) = try_read_pin(&root, "wasm-bindgen-cli");
        assert!(!ok, "{what} must fail: {out:?}");
        assert_eq!(out, "", "{what}: nothing on stdout: {err}");
    }
    assert!(
        seen.iter().all(|o| !o.contains('\r')),
        "a carriage return reached the output: {seen:?}"
    );
    let _ = fs::remove_dir_all(root);
}

/// The cargo-deny steps run on the runner, from the pinned binary: neither workflow may use the
/// container action again (its run-time toolchain install broke on rust-toolchain.toml, 2026-12-02).
#[test]
fn cargo_deny_runs_on_the_runner_from_the_pinned_binary() {
    let root = real_root();
    assert!(load(&root).unwrap().contains_key("cargo-deny"));
    for file in [".github/workflows/ci.yml", ".github/workflows/audit.yml"] {
        let text = read(&root, file);
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code.contains("cargo-deny-action"),
            "{file} uses the container action"
        );
        assert!(
            code.contains("tool: cargo-deny\n"),
            "{file} does not install cargo-deny"
        );
        // The same checks the action ran, and no way to soften them.
        assert!(
            code.contains(
                "run: cargo deny --manifest-path ./Cargo.toml --all-features --log-level warn check\n"
            ),
            "{file} does not run `cargo deny check` with the action's arguments"
        );
        // Only that step: other steps of ci.yml may have their own `continue-on-error`.
        let step = code
            .split("      - name: Supply chain (cargo-deny)\n")
            .nth(1)
            .and_then(|rest| rest.split("\n      - ").next())
            .unwrap_or_else(|| panic!("{file} has no cargo-deny step"));
        assert!(
            !step.contains("continue-on-error")
                && !step.contains("--exclude")
                && !step.contains("--hide-inclusion-graph")
                && !step
                    .lines()
                    .any(|l| l.trim_start().starts_with("run:") && l.contains("||")),
            "{file} softens the check:\n{step}"
        );
    }
}
