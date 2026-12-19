//! A multi-line string's language tag that names a prefix string form
//! (`"""html`) is hinted: the literal is a plain `String`, highlighted only.
//! Other tags, no tag and the prefix form itself stay quiet, and the hint
//! never fails a build.

use bynk_syntax::Severity;

const CODE: &str = "bynk.lex.prefix_form_tag";

/// The hints `source` raises, checked as one `commons` file.
fn hints(source: &str) -> Vec<bynk_syntax::CompileError> {
    let (Ok(all) | Err(all)) = bynk_emit::check_with_warnings(source, "t.bynk");
    all.into_iter().filter(|e| e.category == CODE).collect()
}

fn commons(body: &str) -> String {
    format!("commons demo.page\n\nfn page() -> String {{\n{body}\n}}\n")
}

#[test]
fn an_html_tag_gets_one_hint_and_the_build_still_passes() {
    for open in ["\"\"\"html", "r\"\"\"html"] {
        let source = commons(&format!("{open}\n  <p>x</p>\n  \"\"\""));
        let found = hints(&source);
        assert_eq!(found.len(), 1, "{open}: {found:?}");
        assert_eq!(Severity::for_error(&found[0]), Severity::Hint);
        assert!(found[0].message.contains("plain `String`"));
        assert!(
            bynk_emit::check_with_warnings(&source, "t.bynk").is_ok(),
            "{open}: a hint does not fail the build"
        );
    }
}

#[test]
fn other_tags_no_tag_and_the_prefix_form_stay_quiet() {
    for body in [
        "\"\"\"sql\n  SELECT 1\n  \"\"\"",
        "r\"\"\"regex\n  a+\n  \"\"\"",
        "\"\"\"\n  <p>x</p>\n  \"\"\"",
    ] {
        assert!(hints(&commons(body)).is_empty(), "{body}");
    }
    let prefixed =
        "commons demo.page\n\nfn page() -> Html {\nhtml\"\"\"\n  <p>x</p>\n  \"\"\"\n}\n";
    assert!(hints(prefixed).is_empty());
}
