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

fn scope() -> bynk_check::index::TemplateScope {
    use bynk_check::index::{TemplateField, TemplateScope};
    use bynk_check::templates::FieldKind;
    use bynk_syntax::ast::BaseType;
    TemplateScope {
        fields: vec![
            TemplateField {
                name: "title".into(),
                ty: "String".into(),
                kind: FieldKind::Scalar(BaseType::String),
            },
            TemplateField {
                name: "body".into(),
                ty: "Html".into(),
                kind: FieldKind::Html,
            },
        ],
        assets: vec!["app".into()],
    }
}

#[test]
fn a_refused_place_offers_every_field() {
    // `\(` in an event-handler attribute and in a `<script>` body is refused by the checker, so
    // nothing narrows the names: the author sees what the template declares, and no asset.
    for (text, at) in [
        ("<button onclick=\"go(\\(x))\">x</button>", 22),
        ("<script>var a = \\(x);</script>", 18),
    ] {
        let names: Vec<String> =
            bynk_ide::template_hover::placeholder_completions(text, at, &scope())
                .unwrap_or_else(|| panic!("a placeholder in {text}"))
                .into_iter()
                .map(|c| c.label)
                .collect();
        assert_eq!(names, ["title", "body"], "{text}");
    }
}

#[test]
fn a_refused_fragment_hole_says_why() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bynk-tests/tests/fixtures/negative/3927_fragment_c11_event_handler");
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let r = bynk_ide::diagnose_project(&root, &sources);
    let file = r
        .files
        .iter()
        .find(|f| f.source_path.ends_with("page.bynk"))
        .expect("the fragment's file");
    let offset = file.text.find("\\(s)").unwrap() + 3;
    let note = bynk_ide::template_hover::with_hole_note(None, &r.index, &file.source_path, offset)
        .expect("a note on the refused hole");
    assert!(note.starts_with("Refused here: "), "{note}");
}

#[test]
fn a_nested_fragment_hovers_with_the_inner_note() {
    // The outer hole's span holds the inner fragment's; the cursor in the inner hole gets the
    // inner note whatever order the checker recorded them in.
    let dir = std::env::temp_dir().join(format!("bynk-nested-hole-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src/t")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"nested\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.html.typed\"]\n",
    )
    .unwrap();
    let src = "commons t.page\n\nuses bynk.html\n\nfn list(xs: List[String]) -> Html {\n\thtml\"<ul>\\(Html.join(xs.map((x) => html\"<li class=\\\"\\(x)\\\">\\(x)</li>\")))</ul>\"\n}\n";
    std::fs::write(dir.join("src/t/page.bynk"), src).unwrap();
    let root = dir.canonicalize().unwrap();
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let r = bynk_ide::diagnose_project(&root, &sources);
    let file = r
        .files
        .iter()
        .find(|f| f.source_path.ends_with("page.bynk"))
        .expect("the file");
    let note_at = |needle: &str| {
        let offset =
            file.text.find(needle).expect("needle present") + needle.find("\\(").unwrap() + 3;
        bynk_ide::template_hover::with_hole_note(None, &r.index, &file.source_path, offset)
            .unwrap_or_else(|| panic!("a note at {needle}: {:?}", r.index.hole_notes))
    };
    // The inner hole in an attribute, the inner hole in text, and the outer hole in text.
    assert!(note_at("class=\\\"\\(x)").contains("Attribute `class` of `<li>`"));
    assert!(note_at("\">\\(x)</li>").contains("Element text"));
    assert!(note_at("<ul>\\(Html.join").contains("Element text"));
    let _ = std::fs::remove_dir_all(&dir);
}
