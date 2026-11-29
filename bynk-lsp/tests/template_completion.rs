//! #3927 (typed HTML, slice 5): completion just after `\(` in a template file offers the fields
//! the placeholder's context accepts (or, in a code-loading attribute, the assets in scope), and
//! hover on a hole of an `html"…"` fragment says where it sits and what fills it there.

use std::path::Path;

fn analysed(fixture: &str) -> (bynk_ide::ProjectDiagnostics, std::path::PathBuf) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bynk-tests/tests/fixtures/positive")
        .join(fixture);
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    (bynk_ide::diagnose_project(&root, &sources), root)
}

/// The names offered with the cursor right after the `\(` that precedes `needle`'s placeholder.
fn offered(r: &bynk_ide::ProjectDiagnostics, rel: &str, needle: &str) -> Vec<String> {
    let path = Path::new(rel);
    let text = &r
        .files
        .iter()
        .find(|f| f.source_path == path)
        .expect("the template file is analysed")
        .text;
    let offset = text.find(needle).expect("needle present") + needle.find("\\(").unwrap() + 2;
    let scope = r.index.template_scopes.get(path).expect("a template scope");
    let mut names: Vec<String> =
        bynk_ide::template_hover::placeholder_completions(text, offset, scope)
            .expect("the cursor is inside a placeholder")
            .into_iter()
            .map(|c| c.label)
            .collect();
    names.sort();
    names
}

#[test]
fn element_text_offers_scalars_and_html() {
    let (r, _) = analysed("3927_template_contexts");
    let names = offered(&r, "embeds/page.html", "<h1>\\(title)");
    assert!(names.contains(&"title".to_string()), "{names:?}");
    assert!(
        names.contains(&"content".to_string()),
        "an Html field fills text: {names:?}"
    );
}

#[test]
fn an_attribute_offers_scalars_and_never_html() {
    let (r, _) = analysed("3927_template_contexts");
    let names = offered(&r, "embeds/page.html", "alt=\"\\(alt)");
    assert!(names.contains(&"alt".to_string()), "{names:?}");
    assert!(
        !names.contains(&"content".to_string()),
        "no Html in an attribute: {names:?}"
    );
}

#[test]
fn a_whole_url_attribute_offers_only_hrefs() {
    let (r, _) = analysed("3927_template_urls");
    let names = offered(&r, "embeds/links.html", "<a href=\"\\(next)");
    assert_eq!(names, ["canonical", "next"], "{names:?}");
}

#[test]
fn a_code_loading_attribute_offers_only_assets() {
    let (r, _) = analysed("3927_template_urls");
    let names = offered(&r, "embeds/links.html", "<script src=\"\\(app)");
    assert_eq!(names, ["app", "site"], "{names:?}");
}

#[test]
fn text_that_is_not_a_placeholder_offers_nothing() {
    let (r, _) = analysed("3927_template_contexts");
    let path = Path::new("embeds/page.html");
    let text = &r.files.iter().find(|f| f.source_path == path).unwrap().text;
    let scope = r.index.template_scopes.get(path).unwrap();
    let at = text.find("<h1>").unwrap() + 2;
    assert!(bynk_ide::template_hover::placeholder_completions(text, at, scope).is_none());
    // `\\(` is a backslash and text, not a placeholder.
    let doubled = "<p>\\\\(</p>";
    assert!(bynk_ide::template_hover::placeholder_completions(doubled, 6, scope).is_none());
}

#[test]
fn hover_on_a_fragment_hole_says_where_it_sits() {
    let (r, _) = analysed("3927_html_fragments");
    let file = r
        .files
        .iter()
        .find(|f| f.source_path.ends_with("page.bynk"))
        .expect("the fragments file");
    let note = |needle: &str| {
        let offset =
            file.text.find(needle).expect("needle present") + needle.find("\\(").unwrap() + 3;
        bynk_ide::template_hover::with_hole_note(None, &r.index, &file.source_path, offset)
            .expect("a note on the hole")
    };
    assert!(note("href=\\\"\\(item.link)").contains("URL attribute `href` of `<a>`: takes `Href`"));
    assert!(note("<p>Hello, \\(name)").contains("Element text: takes a scalar"));
    // The expression's own hover is kept, and the note follows it.
    let kept = bynk_ide::template_hover::with_hole_note(
        Some("name: String".to_string()),
        &r.index,
        &file.source_path,
        file.text.find("<p>Hello, \\(name)").unwrap() + 14,
    )
    .unwrap();
    assert!(
        kept.starts_with("name: String\n\n---\n\nElement text"),
        "{kept}"
    );
}
