//! #3927 (typed HTML, slice 3): `bynk check --unsafe-html` lists every `Html.unsafe` call the
//! build compiles, the project's own first and then each dependency by name, each with its file,
//! line and reason. Drives the real CLI against `behaviour/3927_unsafe_html_listing`, whose
//! dependency `acme/markdown` calls `Html.unsafe` too.

use std::path::PathBuf;
use std::process::Command;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/3927_unsafe_html_listing")
}

fn run(extra: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(fixture())
        .args(extra)
        .output()
        .expect("run bynk check");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn the_listing_groups_calls_by_package_with_the_project_first() {
    let (ok, stdout, stderr) = run(&["--unsafe-html"]);
    // Paths print as the platform writes them.
    let stdout = stdout.replace('\\', "/");
    assert!(ok, "the fixture checks clean:\n{stderr}");
    assert!(
        stdout.starts_with("2 `Html.unsafe` calls in this build\n"),
        "{stdout}"
    );
    let own = stdout
        .find("this project\n")
        .expect("the project's own group");
    let dependency = stdout
        .find("acme/markdown\n")
        .expect("the dependency's group");
    assert!(
        own < dependency,
        "the project's own calls come first:\n{stdout}"
    );
    assert!(
        stdout.contains("src/t/page.bynk:9:2: \"a note the editor wrote, sanitised upstream\""),
        "{stdout}"
    );
    assert!(
        stdout.contains("render.bynk:9:2: \"markdown rendered by this package's own renderer\""),
        "{stdout}"
    );
}

#[test]
fn a_plain_check_prints_no_listing() {
    let (ok, stdout, _) = run(&[]);
    assert!(ok);
    assert!(!stdout.contains("Html.unsafe"), "{stdout}");
}

#[test]
fn the_listing_conflicts_with_fix_and_emit() {
    for flag in ["--fix", "--emit", "--each"] {
        let (ok, _, stderr) = run(&["--unsafe-html", flag]);
        assert!(!ok, "{flag} with --unsafe-html is refused");
        assert!(stderr.contains("cannot be used with"), "{flag}: {stderr}");
    }
}

fn hint_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/3927_unsafe_literal_hint")
}

/// `Html.unsafe("<literal>", …)` is a hint, `bynk.html.unsafe_literal`, which offers `html"…"` as a
/// machine-applicable fix only when the literal is a valid fragment (a literal that ends inside a
/// tag is not).
#[test]
fn a_literal_passed_to_unsafe_is_a_hint_with_a_fix_when_it_is_a_valid_fragment() {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(hint_fixture())
        .args(["--format", "ndjson"])
        .output()
        .expect("run bynk check");
    assert!(out.status.success(), "a hint does not fail the check");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let hints: Vec<&str> = stdout
        .lines()
        .filter(|l| l.contains("bynk.html.unsafe_literal"))
        .collect();
    assert_eq!(hints.len(), 2, "one hint per literal:\n{stdout}");
    assert!(
        hints[0].contains(r#""applicability":"machine""#),
        "{}",
        hints[0]
    );
    assert!(
        hints[0].contains(r#""replacement":"html\"<p class=\\\"ok\\\">Saved</p>\"""#),
        "the fix writes the literal as a fragment: {}",
        hints[0]
    );
    assert!(
        hints[1].contains(r#""fixes":[]"#),
        "a literal that is not a fragment gets no fix: {}",
        hints[1]
    );
}

/// `bynk check --fix=bynk.html.unsafe_literal` applies the fix to the literal that is a fragment.
#[test]
fn the_fix_rewrites_the_literal_and_leaves_the_one_that_is_not_a_fragment() {
    let dir = std::env::temp_dir().join(format!("bynk-unsafe-literal-fix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    copy(&hint_fixture(), &dir);
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(&dir)
        .arg("--fix=bynk.html.unsafe_literal")
        .output()
        .expect("run bynk check --fix");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let fixed = std::fs::read_to_string(dir.join("src/t/page.bynk")).unwrap();
    assert!(
        fixed.contains(r#"html"<p class=\"ok\">Saved</p>""#),
        "{fixed}"
    );
    assert!(
        fixed.contains(r#"Html.unsafe("<a href=\"/x\"", "a tag the next fragment closes")"#),
        "{fixed}"
    );
}

fn copy(from: &std::path::Path, to: &std::path::Path) {
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let dest = to.join(entry.file_name());
        if entry.path().is_dir() {
            std::fs::create_dir_all(&dest).unwrap();
            copy(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

/// A dependency that calls `Html.unsafe` compiles only in a project that allows `bynk.html.typed`:
/// the gate is the root project's, so the dependency's call is as experimental as the project's.
#[test]
fn a_dependency_that_uses_it_needs_the_projects_gate() {
    let dir = std::env::temp_dir().join(format!("bynk-unsafe-gate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    copy(&fixture(), &dir);
    let manifest = std::fs::read_to_string(dir.join("bynk.toml")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        manifest.replace("[unstable]\nallow = [\"bynk.html.typed\"]\n", ""),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(&dir)
        .args(["--format", "short"])
        .output()
        .expect("run bynk check");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(
        stderr.contains("render.bynk") && stderr.contains("bynk.stability.experimental"),
        "the dependency's own use is refused:\n{stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
