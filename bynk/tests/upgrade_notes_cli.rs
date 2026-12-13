//! `bynk upgrade-notes --from` (#5367) against the real embedded Upgrading page.

use std::process::{Command, Output};

fn notes(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bynk"))
        .arg("upgrade-notes")
        .args(args)
        .output()
        .expect("run bynk upgrade-notes")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn from_is_required() {
    assert_eq!(notes(&[]).status.code(), Some(2));
}

#[test]
fn the_running_version_has_nothing_to_upgrade() {
    let running = env!("CARGO_PKG_VERSION");
    for from in [running.to_string(), format!("v{running}")] {
        let o = notes(&["--from", &from]);
        assert!(o.status.success(), "{}", text(&o.stderr));
        assert!(text(&o.stdout).contains("No breaking changes"));
    }
}

#[test]
fn a_malformed_a_newer_and_an_unknown_version_are_errors() {
    for (from, why) in [
        ("nonsense", "is not a version"),
        ("999.0.0", "is newer than this toolchain"),
        ("0.0.1", "not a release"),
    ] {
        let o = notes(&["--from", from]);
        assert_eq!(o.status.code(), Some(1), "{from}");
        assert!(text(&o.stderr).contains(why), "{from}: {}", text(&o.stderr));
    }
}

#[test]
fn an_old_release_lists_entries_oldest_first() {
    let o = notes(&["--from", "0.810.2"]);
    // A build without the site says so and exits 1; with it there are entries.
    if !o.status.success() {
        assert!(text(&o.stderr).contains("no Upgrading page bundled"));
        return;
    }
    let out = text(&o.stdout);
    let headings: Vec<&str> = out.lines().filter(|l| l.starts_with("## v")).collect();
    assert!(!headings.is_empty(), "{out}");
    let mut sorted = headings.clone();
    sorted.sort_by_key(|h| semver::Version::parse(&h[4..]).unwrap());
    assert_eq!(headings, sorted);
}
