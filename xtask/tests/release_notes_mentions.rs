//! `scripts/ci/release-notes-mentions.mjs` makes GitHub's generated release notes safe to publish.
//!
//! A PR title that names a Bynk attribute or an npm scope (`@rateLimit`, `@bynk-lang/site-theme`)
//! is copied into the generated notes verbatim, and GitHub reads it as an @mention of whoever owns
//! that username: they are listed as a release "contributor" and may be notified. This ran on
//! v0.884.8. The script wraps every `@token` that is not a real author in backticks; these tests
//! run it, as `release.yml` does, on stdin and stdout, against the notes that release got.
//!
//! The fixture is verbatim from `POST /repos/bynk-lang/bynk/releases/generate-notes` for
//! `v0.884.8`: every line that names a stray token (17 of them, on 15 lines), the line whose
//! `@busyAfter(d)` was already in backticks, a few ordinary lines, and the "New Contributors"
//! and footer lines.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scripts/ci/release-notes-mentions.mjs")
}

fn fixture() -> String {
    std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/release-notes-v0.884.8.md"),
    )
    .unwrap()
}

/// True when `node` is on PATH. The script needs it; the Linux gate always has it, so a miss there
/// fails loudly rather than skipping.
fn have_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    assert!(ok || !cfg!(target_os = "linux"), "node is required");
    ok
}

/// Run the script on `input`: its stdout, or its stderr and exit status when it fails.
fn run_raw(input: &str) -> Option<Result<String, (i32, String)>> {
    if !have_node() {
        return None;
    }
    let mut child = Command::new("node")
        .arg(script())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    Some(if out.status.success() {
        Ok(String::from_utf8(out.stdout).unwrap())
    } else {
        Err((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ))
    })
}

fn run(input: &str) -> Option<String> {
    run_raw(input).map(|r| r.unwrap_or_else(|(code, err)| panic!("exit {code}: {err}")))
}

fn strip_backticks(s: &str) -> String {
    s.replace('`', "")
}

/// Every `@token` of `text` that is outside a single-backtick span and not at the end of a
/// `by @x in` tail: an independent, simpler reading than the script's, for the property that
/// nothing stray is left.
fn bare_mentions(text: &str, authors: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.lines() {
        let mut outside = String::new();
        let mut in_span = false;
        for c in line.chars() {
            if c == '`' {
                in_span = !in_span;
            } else if !in_span {
                outside.push(c);
            }
        }
        let chars: Vec<char> = outside.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            let before = if i == 0 { ' ' } else { chars[i - 1] };
            if c != '@' || before.is_ascii_alphanumeric() || before == '_' {
                continue;
            }
            let rest: String = chars[i + 1..].iter().collect();
            let mut name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                .collect();
            if rest[name.len()..].starts_with("[bot]") {
                name.push_str("[bot]");
            }
            if !name.is_empty() && !authors.contains(&name.to_lowercase().as_str()) {
                found.push(format!("@{name}"));
            }
        }
    }
    found
}

/// The 17 stray tokens of v0.884.8, each as the notes had it and as it must come out.
const V0_884_8: &[(&str, &str)] = &[
    (
        "with @cache(noStore: true) by",
        "with `@cache(noStore: true)` by",
    ),
    ("over an @indexed equality", "over an `@indexed` equality"),
    ("Add @unique(by:) for", "Add `@unique(by:)` for"),
    (
        "HTTP: @rateLimit(Limiter, key: clientIp) refuses",
        "HTTP: `@rateLimit(Limiter, key: clientIp)` refuses",
    ),
    (
        "HTTP: @rateLimit key: identity",
        "HTTP: `@rateLimit` key: identity",
    ),
    ("of an @rateLimit route", "of an `@rateLimit` route"),
    (
        "existing @unique(by: …) duplicates",
        "existing `@unique(by: …)` duplicates",
    ),
    ("Agents: @jurisdiction pins", "Agents: `@jurisdiction` pins"),
    ("D1: @jurisdiction pins", "D1: `@jurisdiction` pins"),
    (
        "Wire names: @name on any field, variant and payload field, and @discriminator on a sum",
        "Wire names: `@name` on any field, variant and payload field, and `@discriminator` on a sum",
    ),
    (
        "(take @bynk-lang/site-theme 0.4.1)",
        "(take `@bynk-lang/site-theme` 0.4.1)",
    ),
    (
        "with @instances(by: K) (#4112)",
        "with `@instances(by: K)` (#4112)",
    ),
    ("a typed @instances key", "a typed `@instances` key"),
    (
        "identity @rateLimit on a route",
        "identity `@rateLimit` on a route",
    ),
    (
        "site: take @bynk-lang/site-theme 0.4.2",
        "site: take `@bynk-lang/site-theme` 0.4.2",
    ),
    ("bump @types/node from", "bump `@types/node` from"),
];

#[test]
fn the_v0_884_8_notes_lose_every_stray_mention() {
    let input = fixture();
    let Some(out) = run(&input) else { return };
    // The notes really had them: the independent reader finds all 17 (the table has 16 entries
    // because one line, 208, names two).
    let authors = ["accuser", "bynk-stamp[bot]", "dependabot[bot]"];
    assert_eq!(
        bare_mentions(&input, &authors).len(),
        17,
        "the fixture has 17 stray mentions"
    );
    // Each is wrapped, with its `(...)` or `/path` inside the backticks.
    for (before, after) in V0_884_8 {
        assert!(input.contains(before), "fixture lacks `{before}`");
        assert!(out.contains(after), "output lacks `{after}`");
        assert!(!out.contains(before), "output still has `{before}`");
    }
    // None is left, by the independent reader.
    assert_eq!(bare_mentions(&out, &authors), Vec::<String>::new());
    // Nothing else changed: take the backticks the script added away and the input is back.
    assert_eq!(strip_backticks(&out), strip_backticks(&input));
    assert_eq!(out.matches('`').count() - input.matches('`').count(), 34);
    // The already-backticked `@busyAfter(d)` is untouched, so is every line it did not touch.
    let busy = input.lines().find(|l| l.contains("@busyAfter")).unwrap();
    assert!(
        out.lines().any(|l| l == busy),
        "the line with `@busyAfter(d)` is unchanged"
    );
    for line in input
        .lines()
        .filter(|l| !V0_884_8.iter().any(|(b, _)| l.contains(b)))
    {
        assert!(out.lines().any(|l| l == line), "`{line}` changed");
    }
    // The real authors are mentioned as before: the `by @x in` tails and the new contributor.
    assert_eq!(
        out.matches(" by @accuser in https://").count(),
        input.matches(" by @accuser in https://").count()
    );
    assert!(out.contains("by @dependabot[bot] in https://"));
    assert!(out.contains("* @bynk-stamp[bot] made their first contribution in https://"));
    // Run again, it changes nothing.
    assert_eq!(run(&out).unwrap(), out);
}

/// `(input, output)`: one title or line each, with its own author tail where it is a list line.
const CASES: &[(&str, &str)] = &[
    // The upgrading section is not a list of PR lines: its prose goes through the same pass.
    (
        "- breaking: Queue @name(\"orders\") is now @unique, ping @a",
        "- breaking: Queue `@name(\"orders\")` is now `@unique`, ping `@a`",
    ),
    // A version after a scoped name is part of the token, not a second mention.
    (
        "* Pin @bynk-lang/site-theme@0.4.2 and @types/node@20.1.0 by @a in https://x/pull/9",
        "* Pin `@bynk-lang/site-theme@0.4.2` and `@types/node@20.1.0` by @a in https://x/pull/9",
    ),
    // A backslash before the `@` would escape the opening backtick: it goes inside the span.
    (
        r"* Escape \@foo and \\@bar by @a in https://x/pull/9",
        r"* Escape `\@foo` and \\`@bar` by @a in https://x/pull/9",
    ),
    // A backtick of the line's own beside a token must not merge with the wrapping.
    (
        "* A ` @foo b by @a in https://x/pull/9",
        "* A ` ``@foo`` b by @a in https://x/pull/9",
    ),
    (
        "* Odd `@foo and x`@bar by @a in https://x/pull/9",
        "* Odd `@foo and x` `@bar` by @a in https://x/pull/9",
    ),
    (
        "* x`code`@foo by @a in https://x/pull/9",
        "* x`code` `@foo` by @a in https://x/pull/9",
    ),
    // A bare attribute is wrapped; a real author's tail is not.
    (
        "* Fix @name by @a in https://x/pull/1",
        "* Fix `@name` by @a in https://x/pull/1",
    ),
    // Already in backticks, in a longer run, or with a run of another length inside: left alone.
    (
        "* `@x` and @y by @a in https://x/pull/9",
        "* `@x` and `@y` by @a in https://x/pull/9",
    ),
    (
        "* ``a `@x` b`` @y by @a in https://x/pull/9",
        "* ``a `@x` b`` `@y` by @a in https://x/pull/9",
    ),
    // A scope and its path go inside; a sentence's full stop and a comma stay out.
    (
        "* take @bynk-lang/site-theme 0.4 by @a in https://x/pull/9",
        "* take `@bynk-lang/site-theme` 0.4 by @a in https://x/pull/9",
    ),
    (
        "* bump @types/node. Also @x, @y. by @a in https://x/pull/9",
        "* bump `@types/node`. Also `@x`, `@y`. by @a in https://x/pull/9",
    ),
    (
        "* @scope/pkg/sub.name/file by @a in https://x/pull/9",
        "* `@scope/pkg/sub.name/file` by @a in https://x/pull/9",
    ),
    // A following `(...)`, balanced, goes inside; one that is not, or holds a backtick, does not.
    (
        "* @rateLimit(f(x), y) now by @a in https://x/pull/9",
        "* `@rateLimit(f(x), y)` now by @a in https://x/pull/9",
    ),
    (
        "* @rateLimit( now by @a in https://x/pull/9",
        "* `@rateLimit`( now by @a in https://x/pull/9",
    ),
    (
        "* @rateLimit(`x`) now by @a in https://x/pull/9",
        "* `@rateLimit`(`x`) now by @a in https://x/pull/9",
    ),
    (
        "* @a (not args) by @a in https://x/pull/9",
        "* @a (not args) by @a in https://x/pull/9",
    ),
    (
        "* @unique (by:) by @b in https://x/pull/9",
        "* `@unique` (by:) by @b in https://x/pull/9",
    ),
    // An email address is not a mention; a lone `@` and `@@x`, `@-x` are not tokens or are `@x`.
    (
        "* mail a@b.example by @a in https://x/pull/9",
        "* mail a@b.example by @a in https://x/pull/9",
    ),
    (
        "* a lone @ and @-x by @a in https://x/pull/9",
        "* a lone @ and @-x by @a in https://x/pull/9",
    ),
    (
        "* @@x by @a in https://x/pull/9",
        "* @`@x` by @a in https://x/pull/9",
    ),
    // Real authors, by the notes' own list, in any case, bots included; a path makes it not one.
    (
        "* thanks @Accuser and @dependabot[bot] by @accuser in https://x/pull/9\n* x by @dependabot[bot] in https://x/pull/9",
        "* thanks @Accuser and @dependabot[bot] by @accuser in https://x/pull/9\n* x by @dependabot[bot] in https://x/pull/9",
    ),
    (
        "* ask @accuser/team by @accuser in https://x/pull/9",
        "* ask `@accuser/team` by @accuser in https://x/pull/9",
    ),
    // A line that is not a list line: a heading and a plain one are processed, a URL is not.
    (
        "## What's @new\nThanks @stray",
        "## What's `@new`\nThanks `@stray`",
    ),
    (
        "**Full Changelog**: https://github.com/o/r/compare/a...b",
        "**Full Changelog**: https://github.com/o/r/compare/a...b",
    ),
    (
        "* see https://x.example/@foo/bar and @baz by @a in https://x/pull/9",
        "* see https://x.example/@foo/bar and `@baz` by @a in https://x/pull/9",
    ),
    // A new contributor is a real author and is left alone.
    (
        "* @new made their first contribution in https://x/pull/2\n* @new2 by @a in https://x/pull/9",
        "* @new made their first contribution in https://x/pull/2\n* `@new2` by @a in https://x/pull/9",
    ),
    // A backtick that pairs with nothing cannot swallow the wrapping: it uses another run length.
    (
        "* a ` then @name by @a in https://x/pull/9",
        "* a ` then ``@name`` by @a in https://x/pull/9",
    ),
    (
        "* a ` and `` then @name by @a in https://x/pull/9",
        "* a ` and `` then ```@name``` by @a in https://x/pull/9",
    ),
    // A backslash makes a backtick plain text.
    (
        "* a \\` @name by @a in https://x/pull/9",
        "* a \\` `@name` by @a in https://x/pull/9",
    ),
    // A fenced block is left alone.
    ("```\n@x\n```\n@y", "```\n@x\n```\n`@y`"),
    // Line endings and a missing final newline are kept.
    (
        "* t @n by @a in https://x/pull/9\r\n",
        "* t `@n` by @a in https://x/pull/9\r\n",
    ),
    (
        "* t @n by @a in https://x/pull/9",
        "* t `@n` by @a in https://x/pull/9",
    ),
    ("", ""),
    ("no mentions here\n", "no mentions here\n"),
];

#[test]
fn each_case_comes_out_as_written_and_is_stable() {
    for (input, want) in CASES {
        let Some(out) = run(input) else { return };
        assert_eq!(&out, want, "for {input:?}");
        assert_eq!(
            &run(&out).unwrap(),
            want,
            "running {want:?} again changes it"
        );
    }
}

/// The script reads its input from stdin and nothing else: a notes body the tag's own PR titles
/// wrote cannot reach a shell, so a title that looks like a command is only text.
#[test]
fn a_title_that_looks_like_a_command_is_only_text() {
    let title = "* $(touch /tmp/x) `rm -rf` @name \"; echo hi by @a in https://x/pull/3";
    let Some(out) = run(title) else { return };
    assert_eq!(
        out,
        "* $(touch /tmp/x) `rm -rf` `@name` \"; echo hi by @a in https://x/pull/3"
    );
}
