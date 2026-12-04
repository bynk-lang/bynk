//! Ariadne-rendered golden tests (#520).
//!
//! `bynk-render` (now `bynk_driver::render`) previously had no direct tests; every diagnostic-rendering
//! regression (misplaced underlines, dropped labels) surfaced only through
//! humans. Each case renders a representative diagnostic with the colourless
//! plain renderer (byte-stable across machines) and compares against a
//! committed transcript.
//!
//! Regenerate after an intentional rendering change:
//!
//!     BYNK_BLESS=1 cargo test -p bynk-driver --test render_golden

use std::fs;
use std::path::PathBuf;

use bynk_driver::project::{self, BuildTarget};
use bynk_driver::render::render_errors_plain;
use bynk_syntax::CompileError;
use bynk_syntax::span::Span;

struct Case {
    name: &'static str,
    source: &'static str,
    errors: Vec<CompileError>,
}

/// The byte span of `needle` in `source`.
fn find(source: &str, needle: &str) -> Span {
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("`{needle}` not in source"));
    Span::new(start, start + needle.len())
}

fn cases() -> Vec<Case> {
    let regex_src = "commons demo {\n  type Bad = String where Matches(\"[unclosed\")\n}\n";
    let node_src = "commons demo {\n  type Node = { value: Int, next: Node }\n}\n";
    let non_ascii_src = "commons demo {\n  // naïve café\n  type T = Int where Positive\n  fn f() -> Int { nope }\n}\n";
    vec![
        Case {
            name: "message_and_note",
            source: regex_src,
            errors: vec![
                CompileError::new(
                    "bynk.types.invalid_regex",
                    find(regex_src, "Matches(\"[unclosed\")"),
                    "invalid regular expression in `Matches(\"[unclosed\")`",
                )
                .with_note("regex parse error (JS `RegExp` semantics): unbalanced bracket"),
            ],
        },
        Case {
            name: "secondary_label",
            source: node_src,
            errors: vec![
                CompileError::new(
                    "bynk.resolve.recursive_record_field",
                    find(node_src, "next: Node"),
                    "record `Node` cannot directly contain a field of its own type",
                )
                .with_label(find(node_src, "Node"), "type declared here")
                .with_note("wrap the recursive reference in `Option[...]` to break the cycle"),
            ],
        },
        Case {
            // The byte-vs-char regression class (#512): non-ASCII text before
            // the span must not shift the underline.
            name: "non_ascii_line",
            source: non_ascii_src,
            errors: vec![CompileError::new(
                "bynk.resolve.unknown_name",
                find(non_ascii_src, "nope"),
                "unknown name `nope`",
            )],
        },
    ]
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/render_golden")
}

#[test]
fn rendered_diagnostics_match_goldens() {
    let bless = std::env::var_os("BYNK_BLESS").is_some();
    let mut failures = Vec::new();
    for case in cases() {
        let rendered = render_errors_plain(&case.errors, case.source, "probe.bynk");
        let path = golden_dir().join(format!("{}.txt", case.name));
        if bless {
            fs::write(&path, &rendered).unwrap();
            continue;
        }
        let want = fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "could not read {} ({e}); regenerate with \
                 BYNK_BLESS=1 cargo test -p bynk-driver --test render_golden",
                path.display()
            )
        });
        if rendered != want {
            failures.push(format!(
                "=== {} ===\n--- expected ---\n{want}\n--- actual ---\n{rendered}",
                case.name
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "rendered output drifted (regenerate with BYNK_BLESS=1 if intended):\n{}",
        failures.join("\n")
    );
}

#[test]
fn rendered_unconsumed_context_note_matches_golden() {
    let source = "context shop.orders\n\nservice place {\n  on call() -> Effect[Int] by Caller {\n    let n <- shop.payment.charge(1)\n    Effect.pure(n)\n  }\n}\n";
    let diagnostic = project::analyse_in_memory(source, BuildTarget::Bundle, Default::default())
        .into_iter()
        .find(|diagnostic| diagnostic.error.category == "bynk.resolve.unconsumed_context")
        .expect("the unconsumed context call must produce its diagnostic");
    let rendered = render_errors_plain(
        std::slice::from_ref(&diagnostic.error),
        source,
        "probe.bynk",
    );
    let note = rendered
        .lines()
        .find_map(|line| {
            line.trim_start()
                .strip_prefix("│ ")
                .filter(|line| line.starts_with("Note:"))
        })
        .expect("the rendered diagnostic must include its note");
    let path = golden_dir().join("unconsumed_context.txt");

    if std::env::var_os("BYNK_BLESS").is_some() {
        fs::write(&path, format!("{note}\n")).unwrap();
        return;
    }

    let want = fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "could not read {} ({e}); regenerate with \
             BYNK_BLESS=1 cargo test -p bynk-driver --test render_golden",
            path.display()
        )
    });
    assert_eq!(
        note,
        want.strip_suffix('\n').expect("golden ends with newline")
    );
}
