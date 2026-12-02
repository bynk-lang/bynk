//! #3927 (typed HTML, slice 5): a placeholder in a template file is a reference to the field of
//! the fields record it reads, in the editor's index, so hover, go to definition, references and
//! rename reach it as they reach a field written in code.

use std::path::Path;

fn analysed() -> (bynk_ide::ProjectDiagnostics, String) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bynk-tests/tests/fixtures/positive/3927_template_contexts");
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let r = bynk_ide::diagnose_project(&root, &sources);
    let text = r
        .files
        .iter()
        .find(|f| f.source_path == Path::new("embeds/page.html"))
        .expect("the template file is analysed")
        .text
        .clone();
    (r, text)
}

#[test]
fn a_placeholder_is_a_reference_to_its_field() {
    let (r, text) = analysed();
    let path = Path::new("embeds/page.html");
    let offset = text.find("\\(title)").expect("a title placeholder") + 3;
    let (key, site) = r
        .index
        .symbol_at(path, offset)
        .expect("the placeholder is a symbol");
    assert_eq!(key.name, "PageFields.title", "{key:?}");
    assert_eq!(site.path, path);
    // Every use of the field is a site: the declaration, and both `\(title)` placeholders.
    let in_template = r
        .index
        .sites(key)
        .into_iter()
        .filter(|s| s.path == path)
        .count();
    assert_eq!(in_template, 2, "`title` is used twice in the template");
}

#[test]
fn text_that_is_not_a_placeholder_is_not_a_symbol() {
    let (r, text) = analysed();
    let offset = text.find("<h1>").expect("markup");
    assert!(
        r.index
            .symbol_at(Path::new("embeds/page.html"), offset)
            .is_none()
    );
}

#[test]
fn definition_and_rename_reach_the_placeholder() {
    let (r, text) = analysed();
    let path = Path::new("embeds/page.html");
    let offset = text.find("\\(title)").expect("a title placeholder") + 3;
    // The reference is the name alone, so a rename can rewrite it in place.
    let (_, site) = r.index.symbol_at(path, offset).expect("a symbol");
    assert_eq!(&text[site.span.range()], "title");
    // Go to definition lands on the field in the fields record.
    let (_, def) = bynk_lsp::index_queries::definition_at(&r.index, path, offset)
        .expect("the placeholder has a definition");
    assert!(def.path.ends_with("page.bynk"), "{:?}", def.path);
    // Rename of the field renames the placeholders of the template with it.
    let plan = bynk_lsp::index_queries::plan_rename(&r.index, path, offset, "heading")
        .expect("a rename plan");
    let in_template = plan.edits.get(path).expect("edits in the template file");
    assert_eq!(in_template.len(), 2, "both placeholders: {in_template:?}");
    assert!(
        plan.edits.keys().any(|p| p.ends_with("page.bynk")),
        "and the declaration and its uses in code: {:?}",
        plan.edits.keys().collect::<Vec<_>>()
    );
}

use std::collections::HashMap;
use std::path::PathBuf;

fn hover_at(
    r: &bynk_ide::ProjectDiagnostics,
    rel: &Path,
    text: &str,
    offset: usize,
) -> Option<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bynk-tests/tests/fixtures/positive/3927_template_contexts");
    let snapshots: HashMap<PathBuf, String> = r
        .files
        .iter()
        .map(|f| (f.source_path.clone(), f.text.clone()))
        .collect();
    bynk_lsp::hover::hover_content(&bynk_lsp::hover::HoverInput {
        analysis: Some(bynk_lsp::hover::HoverAnalysis {
            index: &r.index,
            snapshots: &snapshots,
            locals: &r.locals,
            expr_types: &r.expr_types,
            tys: &r.ty_intern,
            rel,
            offset,
            capability_paths: &r.capability_paths,
            project_root: &root,
            doc_scope: &r.doc_scope,
            boundary_info: &r.boundary_info,
            context_count: bynk_ide::wire_contract::real_context_count(
                &r.boundary_info,
                &r.unit_sources,
            ),
            analytics: &r.analytics,
        }),
        doc: Some((text, offset)),
        path: None,
        files: None,
    })
}

#[test]
fn hover_on_a_placeholder_shows_its_field_and_where_it_sits() {
    let (r, text) = analysed();
    let path = Path::new("embeds/page.html");
    let note = |needle: &str| {
        // Inside the placeholder's name: past the `\(` that follows the needle's markup.
        let offset =
            text.find(needle).expect("placeholder present") + needle.find("\\(").unwrap() + 3;
        let indexed = hover_at(&r, path, &text, offset);
        bynk_ide::template_hover::with_placeholder_note(
            indexed,
            Some(path),
            Some((&text, offset)),
            true,
        )
        .expect("a hover")
    };
    // In element text: the field, and what element text takes.
    let h = note("<h1>\\(title)");
    assert!(h.contains("title: String"), "{h}");
    assert!(h.contains("A field of `PageFields`"), "{h}");
    assert!(h.contains("Element text: takes a scalar"), "{h}");
    // In an attribute: the context names the attribute.
    let h = note("alt=\"\\(alt)");
    assert!(h.contains("Attribute `alt` of `<img>`"), "{h}");
    // In the text of a `<textarea>`: raw text, never markup.
    let h = note("\">\\(note)");
    assert!(h.contains("Text of `<textarea>`"), "{h}");
}

#[test]
fn an_asset_placeholder_is_a_reference_to_its_asset_and_tokens_colour_only_placeholders() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bynk-tests/tests/fixtures/positive/3927_template_urls");
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let r = bynk_ide::diagnose_project(&root, &sources);
    let path = Path::new("embeds/links.html");
    let text = &r
        .files
        .iter()
        .find(|f| f.source_path == path)
        .expect("the template file is analysed")
        .text;
    let offset = text.find("\\(app)").expect("an asset placeholder") + 3;
    let (key, _) = r.index.symbol_at(path, offset).expect("a symbol");
    assert_eq!(
        (key.kind, key.name.as_str()),
        (bynk_check::index::SymbolKind::Asset, "app")
    );
    let (_, def) = bynk_lsp::index_queries::definition_at(&r.index, path, offset)
        .expect("the asset placeholder has a definition");
    assert!(
        def.path.ends_with("links.bynk") || def.path.to_string_lossy().ends_with(".bynk"),
        "{:?}",
        def.path
    );
    // Semantic tokens in the template file are the placeholders' names, and nothing else.
    let tokens = bynk_lsp::index_queries::semantic_tokens(&r.index, &[], &[], path, text, None);
    let placeholders = text.matches("\\(").count();
    assert!(!tokens.is_empty());
    assert!(
        tokens.len() <= placeholders,
        "{} tokens for {placeholders} `\\(`",
        tokens.len()
    );
}

#[test]
fn a_refused_placeholder_is_not_a_reference() {
    // `3927_template_c7_code_loading_field`: a field named in a code-loading attribute.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bynk-tests/tests/fixtures/negative/3927_template_c7_code_loading_field");
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let r = bynk_ide::diagnose_project(&root, &sources);
    let path = Path::new("embeds/page.html");
    let text = &r
        .files
        .iter()
        .find(|f| f.source_path == path)
        .expect("analysed")
        .text;
    let at = text.find("\\(").expect("a placeholder") + 3;
    assert!(
        r.index.symbol_at(path, at).is_none(),
        "the checker refuses it (code_loading_not_asset), so it binds nothing"
    );
}

#[test]
fn an_asset_name_in_text_is_not_a_reference() {
    // `3927_template_unknown_placeholder_asset`: an asset's name in an ordinary context.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bynk-tests/tests/fixtures/negative/3927_template_unknown_placeholder_asset");
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let r = bynk_ide::diagnose_project(&root, &sources);
    let path = Path::new("embeds/page.html");
    let text = &r
        .files
        .iter()
        .find(|f| f.source_path == path)
        .expect("analysed")
        .text;
    let at = text.find("\\(").expect("a placeholder") + 3;
    assert!(
        r.index.symbol_at(path, at).is_none(),
        "the checker reports it as unknown, so renaming the asset must not reach it"
    );
}
