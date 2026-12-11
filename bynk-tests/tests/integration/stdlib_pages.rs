//! #5349 (decision D): the Book's page for every first-party (`bynk.*`) unit, generated from the
//! sources `bynk-std` embeds, with a drift guard.
//!
//! Three artefacts are generated, all committed:
//! - `site/src/generated/stdlib/<unit>.json`: the unit's source, which the Astro
//!   `{{#stdlib-source <unit>}}` remark directive renders as a `bynk` code block;
//! - `site/src/content/docs/reference/stdlib/<slug>.md`: the page, whose declarations section is
//!   the documentation model the editor's "Show Documentation" view uses (signature and doc
//!   comment of each declaration, in source order), and whose source section is the directive;
//! - `site/src/content/docs/reference/stdlib/index.md`: the list of units.
//!
//! The test fails when a committed file disagrees with what `bynk-std` embeds, when a unit has no
//! page, or when a page has no unit. Regenerate with:
//!
//!     BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bynk_check::firstparty::{UNITS, Unit};

fn site() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../site/src")
}

/// A unit's page name: `bynk.url` is `bynk-url`.
fn slug(unit: &Unit) -> String {
    unit.name.replace('.', "-")
}

/// The first sentence of a unit's module doc, for the index.
fn lede(doc: Option<&str>) -> String {
    let Some(doc) = doc else {
        return String::new();
    };
    let para = doc
        .trim()
        .split("\n\n")
        .next()
        .unwrap_or("")
        .replace('\n', " ");
    match para.find(". ") {
        Some(i) => para[..=i].to_string(),
        None => para,
    }
}

fn unit_json(unit: &Unit) -> String {
    let kind = match unit.kind {
        bynk_std::UnitKind::Commons => "commons",
        bynk_std::UnitKind::Adapter => "adapter",
    };
    let mut out = serde_json::to_string_pretty(&serde_json::json!({
        "unit": unit.name,
        "kind": kind,
        "identity_path": unit.identity_path,
        "source": unit.source,
    }))
    .unwrap();
    out.push('\n');
    out
}

fn unit_page(unit: &Unit) -> String {
    let model = bynk_ide::documentation::documentation_model(unit.source)
        .unwrap_or_else(|| panic!("`{}` has a documentation model", unit.name));
    let mut page = format!(
        "---\ntitle: {name}\ndescription: The API and the Bynk source of the first-party `{name}` unit.\n---\n\n",
        name = unit.name
    );
    page.push_str(
        "<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with\n     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->\n\n",
    );
    if let Some(doc) = &model.unit_doc {
        page.push_str(doc.trim());
        page.push_str("\n\n");
    }
    page.push_str(&format!(
        "This is the {} `{}`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.\n\n",
        model.unit_kind, unit.name
    ));
    page.push_str("## Declarations\n\n");
    if model.entries.is_empty() {
        page.push_str("This unit declares nothing of its own.\n\n");
    }
    for entry in &model.entries {
        let level = if entry.depth == 0 { "###" } else { "####" };
        // A signature is a declaration without its body (`fn parse(s: String) -> Option[Url]`), or a
        // type that names its neighbours: not a program the doc-example gate can compile, so its
        // fence is marked `ignore`, as the Book marks any block that is not a whole program.
        let markdown = entry
            .markdown
            .trim()
            .replace("```bynk\n", "```bynk,ignore\n");
        page.push_str(&format!("{level} `{}`\n\n{markdown}\n\n", entry.name));
    }
    page.push_str(&format!(
        "## Source\n\n`{}`, as the toolchain embeds it:\n\n{{{{#stdlib-source {}}}}}\n",
        unit.identity_path, unit.name
    ));
    page
}

fn index_page() -> String {
    let mut page = String::from(
        "---\ntitle: Standard library\ndescription: The Bynk source and API of every first-party unit the toolchain ships.\n---\n\n<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with\n     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->\n\nThe first-party units ship with the toolchain, and each page below shows a unit's declarations with their doc comments, and its Bynk source. The source is the toolchain's own: it is what a `uses bynk.url` reads. [The first-party capabilities](/reference/bynk-capabilities/) are the other half of the surface, and say how to use them.\n\n| Unit | Kind | |\n|---|---|---|\n",
    );
    for unit in UNITS {
        let model = bynk_ide::documentation::documentation_model(unit.source)
            .unwrap_or_else(|| panic!("`{}` has a documentation model", unit.name));
        page.push_str(&format!(
            "| [`{}`](/reference/stdlib/{}/) | {} | {} |\n",
            unit.name,
            slug(unit),
            model.unit_kind,
            lede(model.unit_doc.as_deref()).replace('|', "\\|")
        ));
    }
    page
}

/// Every generated file, keyed by repository path under `site/src`.
fn generated() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for unit in UNITS {
        files.insert(
            format!("generated/stdlib/{}.json", unit.name),
            unit_json(unit),
        );
        files.insert(
            format!("content/docs/reference/stdlib/{}.md", slug(unit)),
            unit_page(unit),
        );
    }
    files.insert(
        "content/docs/reference/stdlib/index.md".into(),
        index_page(),
    );
    files
}

/// The generated files already on disk (the two directories this test owns).
fn committed(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for dir in ["generated/stdlib", "content/docs/reference/stdlib"] {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                found.push(format!("{dir}/{name}"));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn the_stdlib_pages_are_current() {
    let root = site();
    let want = generated();
    if std::env::var_os("BYNK_BLESS").is_some() {
        for stale in committed(&root) {
            if !want.contains_key(&stale) {
                let _ = std::fs::remove_file(root.join(stale));
            }
        }
        for (path, text) in &want {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        return;
    }
    let mut problems = Vec::new();
    for (path, text) in &want {
        match std::fs::read_to_string(root.join(path)) {
            Ok(have) if have == *text => {}
            Ok(_) => problems.push(format!("{path}: differs from bynk-std")),
            Err(_) => problems.push(format!("{path}: missing")),
        }
    }
    for path in committed(&root) {
        if !want.contains_key(&path) {
            problems.push(format!("{path}: no first-party unit has this page"));
        }
    }
    assert!(
        problems.is_empty(),
        "the generated standard-library pages are stale:\n  {}\nRegenerate with: BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::",
        problems.join("\n  ")
    );
}

/// Every first-party unit is documented: each has a page, and a unit's declarations include the
/// public ones a reader would look for.
#[test]
fn every_unit_has_a_page_with_its_declarations() {
    let pages = generated();
    for unit in UNITS {
        let page = &pages[&format!("content/docs/reference/stdlib/{}.md", slug(unit))];
        assert!(page.contains("## Source"), "{}", unit.name);
        assert!(page.contains(&format!("{{{{#stdlib-source {}}}}}", unit.name)));
    }
    let url = &pages["content/docs/reference/stdlib/bynk-url.md"];
    assert!(
        url.contains("### `parse`") && url.contains("fn parse("),
        "{url}"
    );
    let html = &pages["content/docs/reference/stdlib/bynk-html.md"];
    assert!(html.contains("### `escapeText`"), "{html}");
}
