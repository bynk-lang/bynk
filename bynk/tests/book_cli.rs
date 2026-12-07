//! `bynk book`'s arguments (S1, #4995): `--search` and `--section` are one lookup
//! each, and `--detail`, `--releases` and `--format` mean nothing without one.
//! These hold with or without a bundled Book.

use std::process::{Command, Output};

fn book(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bynk"))
        .arg("book")
        .args(args)
        .output()
        .expect("run bynk book")
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn search_and_section_are_refused_together() {
    let o = book(&["--search", "x", "--section", "a/b#c"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert!(stderr(&o).contains("cannot be used with"), "{}", stderr(&o));
}

#[test]
fn the_modifiers_need_a_lookup() {
    for args in [
        &["--detail", "titles"][..],
        &["--releases"][..],
        &["--format", "json"][..],
    ] {
        let o = book(args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", stderr(&o));
    }
    // `--detail` and `--releases` are search options, not section ones.
    let o = book(&["--section", "a/b#c", "--detail", "titles"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
}

#[test]
fn an_unknown_section_id_fails_and_points_at_a_titles_search() {
    let o = book(&["--section", "no/such/page#nothing"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let err = stderr(&o);
    // Without a bundle the build says so; with one, the id is the problem.
    assert!(
        err.contains("no Book bundled")
            || (err.contains("no/such/page#nothing") && err.contains("titles")),
        "{err}"
    );
}

#[test]
fn a_titles_search_prints_ids_a_section_fetch_accepts() {
    let o = book(&["--search", "refined types", "--detail", "titles"]);
    if !o.status.success() {
        assert!(stderr(&o).contains("no Book bundled"), "{}", stderr(&o));
        return;
    }
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    let id = out
        .lines()
        .find(|l| l.starts_with("1. "))
        .and_then(|l| l.split('`').nth(1))
        .unwrap_or_else(|| panic!("a numbered title line: {out}"));
    let fetched = book(&["--section", id]);
    assert!(fetched.status.success(), "{}", stderr(&fetched));
    assert!(String::from_utf8_lossy(&fetched.stdout).contains(id));
    let json = book(&["--section", id, "--format", "json"]);
    let doc: serde_json::Value = serde_json::from_slice(&json.stdout).expect("JSON");
    assert_eq!(doc["section"], id);
}

/// #5036: agents reach for `bynk book Clock` before `--search`. Bare words are a search, so
/// the two forms print the same text, and a bundle-less build says the same thing to both.
#[test]
fn bare_words_are_a_search() {
    for (bare, flag) in [
        (&["Clock"][..], &["--search", "Clock"][..]),
        (&["Log", "since"][..], &["--search", "Log since"][..]),
        (
            &["Clock", "--detail", "titles"][..],
            &["--search", "Clock", "--detail", "titles"][..],
        ),
        (
            &["Clock", "--format", "json"][..],
            &["--search", "Clock", "--format", "json"][..],
        ),
        (
            &["--releases", "refined", "types"][..],
            &["--search", "refined types", "--releases"][..],
        ),
    ] {
        let (a, b) = (book(bare), book(flag));
        assert_eq!(a.status.code(), b.status.code(), "{bare:?}: {}", stderr(&a));
        assert_eq!(a.stdout, b.stdout, "{bare:?}");
        assert_eq!(a.stderr, b.stderr, "{bare:?}");
    }
}

/// Words and `--search` or `--section` are two lookups, so they are refused together, as
/// `--search` and `--section` are; and the modifiers still need a lookup.
#[test]
fn bare_words_and_a_flag_lookup_are_refused_together() {
    for args in [
        &["Clock", "--search", "Log"][..],
        &["Clock", "--section", "a/b#c"][..],
    ] {
        let o = book(args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", stderr(&o));
        assert!(stderr(&o).contains("cannot be used with"), "{}", stderr(&o));
    }
    let o = book(&["--section", "a/b#c", "--detail", "titles"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
}
