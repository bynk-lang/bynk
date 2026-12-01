//! #4726 (typed HTML, slice 5): completion inside a hole of an `html"…"` fragment offers only the
//! locals the hole's context accepts, by the checker's own rule: scalars and `Html` in element
//! text, scalars but never `Html` in an attribute, `Href` alone in a whole-URL attribute. The
//! context is read from the text, as the buffer a keystroke leaves has no record of its hole.

use bynk_check::fragment_holes::hole_site_at;
use bynk_ide::template_hover::locals_for_hole;
use std::path::Path;

const SRC: &str = "commons t.page\n\nuses bynk.html\n\ntype Title = String where NonEmpty\n\ntype Item = {\n\tname: String,\n}\n\nfn page(name: String, count: Int, title: Title, body: Html, link: Href, item: Item, tags: List[String]) -> Html {\n\thtml\"<p>\\(name)</p><img alt=\\\"\\(name)\\\"><a href=\\\"\\(name)\\\">x</a><a href=\\\"/o/\\(name)\\\">y</a><textarea>\\(name)</textarea><script type=\\\"application/json\\\">\\(name)</script>\"\n}\n";

fn project() -> (bynk_ide::ProjectDiagnostics, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("bynk-hole-completion-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("t")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"holes\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.html.typed\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("t/page.bynk"), SRC).unwrap();
    let root = dir.canonicalize().unwrap();
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    (bynk_ide::diagnose_project(&root, &sources), root)
}

/// The locals offered with the cursor right after the `\(` that precedes `needle`, by name.
fn offered(r: &bynk_ide::ProjectDiagnostics, text: &str, needle: &str) -> Option<Vec<String>> {
    let offset = text.find(needle).expect("needle present") + needle.find("\\(").unwrap() + 2;
    let site = hole_site_at(text, offset)?;
    let file = r
        .files
        .iter()
        .find(|f| f.source_path.ends_with("page.bynk"))
        .expect("the file");
    let locals = r.locals.get(&file.source_path).expect("locals");
    let mut names: Vec<String> = locals_for_hole(
        &site,
        bynk_check::locals::locals_at(locals, offset),
        &r.index,
    )
    .into_iter()
    .map(|b| b.name.clone())
    .collect();
    names.sort();
    Some(names)
}

#[test]
fn every_context_class_offers_what_it_accepts() {
    let (r, root) = project();
    let text = SRC;
    let at = |needle: &str| {
        offered(&r, text, needle).unwrap_or_else(|| panic!("a hole site at {needle}"))
    };
    // Element text (C1): every scalar, a refinement of one, and `Html`: never `Href`, a record
    // or a list.
    assert_eq!(at("<p>\\(name)"), ["body", "count", "name", "title"]);
    // An attribute (C3): scalars, a refinement of one, and never `Html`.
    assert_eq!(at("alt=\\\"\\(name)"), ["count", "name", "title"]);
    // A whole-URL attribute (C5): only `Href`.
    assert_eq!(at("<a href=\\\"\\(name)"), ["link"]);
    // After a safe literal prefix (C5): a scalar, percent-encoded, and not `Href`.
    assert_eq!(at("/o/\\(name)"), ["count", "name", "title"]);
    // `<textarea>` (C2, text that is not markup): scalars, never `Html`.
    assert_eq!(at("<textarea>\\(name)"), ["count", "name", "title"]);
    // A JSON data block (C9): a value with a JSON codec, which `Html` and `Href` are not.
    let json = at("application/json\\\">\\(name)");
    assert!(json.contains(&"item".to_string()), "{json:?}");
    assert!(json.contains(&"tags".to_string()), "{json:?}");
    assert!(!json.contains(&"body".to_string()), "{json:?}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_name_being_typed_is_still_a_hole() {
    let text = "uses bynk.html\nfn f() -> Html {\n\thtml\"<a href=\\\"\\(li\\\">x</a>\"\n}\n";
    let offset = text.find("\\(li").unwrap() + 4;
    assert!(hole_site_at(text, offset).is_some());
}

#[test]
fn a_refused_place_offers_every_local() {
    // An event-handler attribute is refused, so nothing narrows the names (as in a template).
    let text = "fn f(a: String, b: Html) -> Html {\n\thtml\"<button onclick=\\\"go(\\(a))\\\">x</button>\"\n}\n";
    let offset = text.find("\\(a)").unwrap() + 2;
    let site = hole_site_at(text, offset).expect("a hole");
    assert_eq!(site.context, None);
    assert!(site.accepts(&bynk_check::templates::FieldKind::Html));
}

#[test]
fn text_that_is_not_a_fragment_hole_is_not_filtered() {
    // An ordinary string's `\(`, a `\\(` that is text, and a hole outside any `html"…"` are not
    // fragment holes: ordinary completion stands.
    for text in [
        "fn f(a: String) -> String {\n\t\"hi \\(a)\"\n}\n",
        "fn f() -> Html {\n\thtml\"<p>\\\\(a)</p>\"\n}\n",
        "fn f(a: String) -> String {\n\ta\n}\n",
    ] {
        let at = text.find("\\(").map_or(text.len(), |i| i + 2);
        assert!(hole_site_at(text, at.min(text.len())).is_none(), "{text}");
    }
    let _ = Path::new(".");
}

#[test]
fn a_nested_fragment_judges_the_hole_it_is_in() {
    // The inner fragment's hole is in an attribute; the outer's, around it, is in text.
    let text = "fn f(x: String) -> Html {\n\thtml\"<ul>\\(Html.join([html\"<li class=\\\"\\(x)\\\">y</li>\"]))</ul>\"\n}\n";
    let inner = text.find("class=\\\"\\(x)").unwrap() + "class=\\\"\\(".len();
    let site = hole_site_at(text, inner).expect("the inner hole");
    assert!(
        matches!(
            site.context,
            Some(bynk_check::html_template::Context::Attr { .. })
        ),
        "{:?}",
        site.context
    );
    let outer = text.find("<ul>\\(").unwrap() + "<ul>\\(".len();
    let site = hole_site_at(text, outer).expect("the outer hole");
    assert_eq!(site.context, Some(bynk_check::html_template::Context::Text));
}
