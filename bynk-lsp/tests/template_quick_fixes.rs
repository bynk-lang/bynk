//! #3927 (typed HTML, slice 5): the quick fixes of §12 that the editor offers from the
//! checker's own suggestions: quote an unquoted attribute in a template file, and replace
//! `Html.unsafe("<literal>", …)` with `html"…"`.

use std::path::Path;

use bynk_lsp::code_actions::quick_fixes;
use bynk_syntax::span::Span;
use tower_lsp::lsp_types::{CodeActionOrCommand, DocumentChanges, TextEdit, Url};

fn analysed(group: &str, fixture: &str) -> (bynk_ide::ProjectDiagnostics, std::path::PathBuf) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bynk-tests/tests/fixtures")
        .join(group)
        .join(fixture);
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    (bynk_ide::diagnose_project(&root, &sources), root)
}

/// The text after applying the edits of every code action the checker's suggestions give for the
/// diagnostic named `code` in file `rel`, with each action's title.
fn fixed(r: &bynk_ide::ProjectDiagnostics, rel: &str, code: &str) -> Vec<(String, String)> {
    let file = r
        .files
        .iter()
        .find(|f| f.source_path == Path::new(rel))
        .unwrap_or_else(|| panic!("{rel} is analysed"));
    let d = file
        .diagnostics
        .iter()
        .find(|d| d.error.category == code)
        .unwrap_or_else(|| panic!("{code} is reported in {rel}"));
    let uri = Url::parse("file:///f").unwrap();
    let requested = Span::new(d.error.span.start, d.error.span.start);
    quick_fixes(&file.text, std::slice::from_ref(d), requested, &uri, None)
        .into_iter()
        .map(|a| {
            let CodeActionOrCommand::CodeAction(a) = a else {
                panic!("a code action")
            };
            let Some(DocumentChanges::Edits(docs)) = a.edit.unwrap().document_changes else {
                panic!("document edits")
            };
            let mut text = file.text.clone();
            let mut edits: Vec<TextEdit> = docs
                .into_iter()
                .flat_map(|d| d.edits)
                .map(|e| match e {
                    tower_lsp::lsp_types::OneOf::Left(e) => e,
                    tower_lsp::lsp_types::OneOf::Right(e) => e.text_edit,
                })
                .collect();
            // Apply back to front, so earlier offsets stay valid.
            edits.sort_by_key(|e| std::cmp::Reverse((e.range.start.line, e.range.start.character)));
            for e in edits {
                let at = |p: tower_lsp::lsp_types::Position| {
                    bynk_lsp::position::position_to_offset(&text, p).expect("a position")
                };
                let (from, to) = (at(e.range.start), at(e.range.end));
                text.replace_range(from..to, &e.new_text);
            }
            (a.title, text)
        })
        .collect()
}

#[test]
fn an_unquoted_placeholder_is_offered_quotes() {
    let (r, _) = analysed("negative", "3927_template_c4_unquoted_attribute");
    let fixes = fixed(&r, "embeds/page.html", "bynk.template.unquoted_attribute");
    assert_eq!(fixes.len(), 1, "{fixes:?}");
    assert_eq!(fixes[0].0, "quote the attribute value");
    assert_eq!(fixes[0].1, "<img alt=\"\\(v)\">\n");
}

#[test]
fn an_unsafe_literal_is_offered_as_an_html_fragment() {
    let (r, _) = analysed("behaviour", "3927_unsafe_literal_hint");
    let fixes = fixed(&r, "src/t/page.bynk", "bynk.html.unsafe_literal");
    assert_eq!(fixes.len(), 1, "{fixes:?}");
    assert_eq!(fixes[0].0, "write the literal as `html\"…\"`");
    assert!(
        fixes[0].1.contains("html\"<p class=\\\"ok\\\">Saved</p>\""),
        "{}",
        fixes[0].1
    );
}
