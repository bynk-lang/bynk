//! #3927 (typed HTML, slice 2; typed-HTML §11.2): `bynk.html`'s `Href.of` against the WHATWG URL
//! parser. A corpus of known `javascript:` bypasses (case, entities, encodings, whitespace) and
//! generated strings is read by the `url` crate, which implements the WHATWG URL standard, and
//! checked by the real `Href.of`, compiled and run by `bynk test`. For every string, `Href.of(s)`
//! is `Some` only if the URL standard reads it as one of the four schemes, or as a reference that
//! stays on the page's own origin; and every string with an ASCII control character, a space or a
//! backslash is `None`.

use std::path::PathBuf;
use std::process::Command;

use proptest::strategy::{Strategy, ValueTree};

/// The schemes `Href.of` accepts.
const SCHEMES: &[&str] = &["http", "https", "mailto", "tel"];

/// Known ways to write a `javascript:` (or other script) URL past a naive check.
const BYPASSES: &[&str] = &[
    "javascript:alert(1)",
    "JavaScript:alert(1)",
    "JAVASCRIPT:alert(1)",
    " javascript:alert(1)",
    "\tjavascript:alert(1)",
    "\njavascript:alert(1)",
    "java\tscript:alert(1)",
    "java\nscript:alert(1)",
    "java\rscript:alert(1)",
    "jav\u{0}ascript:alert(1)",
    "\u{1}javascript:alert(1)",
    "javascript\t:alert(1)",
    "&#106;avascript:alert(1)",
    "&#x6A;avascript:alert(1)",
    "javascript&colon;alert(1)",
    "javascript%3Aalert(1)",
    "%6Aavascript:alert(1)",
    "%20javascript:alert(1)",
    "vbscript:msgbox(1)",
    "VBScript:msgbox(1)",
    "data:text/html,<script>alert(1)</script>",
    "DATA:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==",
    "blob:https://example.com/uuid",
    "file:///etc/passwd",
    "//evil.example",
    "///evil.example",
    "/\\evil.example",
    "\\\\evil.example",
    "\\/evil.example",
    "/\t/evil.example",
    "/\n/evil.example",
    "https:evil.example",
    "http:\\\\evil.example",
    "javascript://%0Aalert(1)",
    "jAvAsCrIpT:alert(1)",
    "javascript\u{A0}:alert(1)",
    "\u{FEFF}javascript:alert(1)",
    "\u{2028}javascript:alert(1)",
    "ja\u{AD}vascript:alert(1)",
    "/ok",
    "ok",
    "./ok",
    "?q=1",
    "#top",
    "https://example.com/a?b#c",
    "mailto:a@example.com",
    "tel:+441234567890",
    "/a/b:c",
];

/// Whether the URL standard reads `s` as one of the four schemes, or, against a page on
/// `https://site.example`, as a reference that stays on that origin.
fn whatwg_safe(s: &str) -> bool {
    let base = url::Url::parse("https://site.example/dir/page").unwrap();
    match url::Url::parse(s) {
        Ok(u) => SCHEMES.contains(&u.scheme()),
        Err(url::ParseError::RelativeUrlWithoutBase) => match base.join(s) {
            Ok(u) => u.scheme() == "https" && u.host_str() == Some("site.example"),
            Err(_) => true,
        },
        // A string the standard cannot read at all is no link a browser follows.
        Err(_) => true,
    }
}

fn has_forbidden(s: &str) -> bool {
    s.chars()
        .any(|c| (c as u32) <= 0x20 || c == '\u{7F}' || c == '\\')
}

/// `s` as a Bynk string literal.
fn literal(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            _ => out.push_str(&format!("\\u{{{:X}}}", c as u32)),
        }
    }
    out.push('"');
    out
}

/// The corpus: every bypass, and strings generated from an alphabet of the characters a URL
/// turns on.
fn corpus() -> Vec<String> {
    let mut out: Vec<String> = BYPASSES.iter().map(|s| s.to_string()).collect();
    let mut runner = proptest::test_runner::TestRunner::deterministic();
    let strategy = proptest::string::string_regex(
        "(java|JaVa|vb|data|http|https|mailto|tel|ftp|blob|x)?(script)?[:/\\\\?#%a-zA-Z0-9 .+\\-@\t\n&;]{0,10}",
    )
    .unwrap();
    for _ in 0..400 {
        out.push(strategy.new_tree(&mut runner).unwrap().current());
    }
    out.sort();
    out.dedup();
    out
}

fn project(cases: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("href-whatwg");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/h")).unwrap();
    std::fs::create_dir_all(root.join("tests/h")).unwrap();
    std::fs::write(
        root.join("bynk.toml"),
        "[project]\nname = \"href-whatwg\"\n\n[unstable]\nallow = [\"bynk.html.typed\"]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/h/check.bynk"),
        "commons h.check\n\nuses bynk.html\n\n\
         fn holds(s: String, safe: Bool, forbidden: Bool) -> Bool {\n\
         \tmatch Href.of(s) {\n\t\tSome(h) => safe && !forbidden && h.toString() == s\n\t\tNone => true\n\t}\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("tests/h/check.bynk"),
        format!("suite h.check {{\n{cases}}}\n"),
    )
    .unwrap();
    root
}

#[test]
fn href_of_accepts_only_what_the_url_standard_keeps_on_the_four_schemes_or_the_origin() {
    let corpus = corpus();
    let mut cases = String::new();
    for (n, s) in corpus.iter().enumerate() {
        cases.push_str(&format!(
            "  case \"{n}\" {{\n    expect holds({}, {}, {})\n  }}\n",
            literal(s),
            whatwg_safe(s),
            has_forbidden(s)
        ));
    }
    let root = project(&cases);
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(&root)
        .arg("--output")
        .arg(root.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .expect("bynk runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let failed: Vec<&String> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("✗ "))
        .filter_map(|n| n.trim().parse::<usize>().ok())
        .map(|n| &corpus[n])
        .collect();
    assert!(
        out.status.success() && failed.is_empty(),
        "Href.of disagrees with the URL standard on {failed:?}\n{text}"
    );
    assert!(
        text.contains(&format!("{} passed, 0 failed", corpus.len())),
        "{text}"
    );
}
