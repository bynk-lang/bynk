//! #5349: opening the source behind a first-party (`bynk.*`) symbol, driven through the real
//! `Backend`: definition, document links and hover, and the read-only treatment of the file
//! they open. The store is a directory of the test's own, named by `BYNK_HOME` for the whole
//! test binary (nothing else here reads it).

use super::tests::{backend_at, file_uri, scratch_project};
use super::*;

const SRC: &str = "commons demo.a\n\nuses bynk.html\nuses bynk.ordering\nuses bynk.url\n\nfn host(s: String) -> String {\n  match parse(s) {\n    Some(u) => u.host\n    None => \"\"\n  }\n}\n\nfn both(a: Int, b: Int) -> Ordering {\n  a.compare(b).then(b.compare(a))\n}\n\nfn safe(s: String) -> String {\n  escapeText(s)\n}\n";

/// Tests that read or change `BYNK_HOME` take turns: it is process-wide.
static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The store every test in this module shares: set once, before any request reads it.
fn store() -> PathBuf {
    static STORE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    STORE
        .get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("bynk-lsp-std-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            // SAFETY: set once, before the requests of any test in this module run.
            unsafe { std::env::set_var("BYNK_HOME", &dir) };
            dir
        })
        .clone()
}

fn pos_of(text: &str, needle: &str, nth_from_end: bool) -> Position {
    let at = if nth_from_end {
        text.rfind(needle)
    } else {
        text.find(needle)
    }
    .unwrap_or_else(|| panic!("`{needle}` in the source"));
    crate::position::offset_to_position(text, at + 1)
}

/// A project that uses three first-party units, analysed.
async fn project(tag: &str) -> (super::tests::Scratch, Backend, Url) {
    let s = scratch_project(
        tag,
        &[
            ("bynk.toml", "[project]\nname=\"demo\"\n"),
            ("src/demo/a.bynk", SRC),
        ],
    );
    let backend = backend_at(&s.0).await;
    let uri = file_uri(&s.0, "src/demo/a.bynk");
    backend
        .did_open(DidOpenTextDocumentParams {
            text_document: TextDocumentItem {
                uri: uri.clone(),
                language_id: "bynk".into(),
                version: 1,
                text: SRC.into(),
            },
        })
        .await;
    backend.run_round().await;
    (s, backend, uri)
}

async fn definition(backend: &Backend, uri: &Url, position: Position) -> Option<Location> {
    let found = backend
        .goto_definition(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                position,
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await
        .unwrap();
    match found {
        Some(GotoDefinitionResponse::Scalar(location)) => Some(location),
        None => None,
        other => panic!("a single location, got {other:?}"),
    }
}

/// The line `location` points at, in the file it names.
fn line_at(location: &Location) -> String {
    let text = std::fs::read_to_string(location.uri.to_file_path().unwrap()).unwrap();
    text.lines()
        .nth(location.range.start.line as usize)
        .unwrap()
        .to_string()
}

/// Definition on `parse` (after `uses bynk.url`), `Ordering.then` and `escapeText` opens the
/// materialised file at the declaration: written under the store's `std/<version>/`, read-only,
/// with the embedded text.
#[tokio::test]
async fn definition_opens_the_materialised_source_at_the_declaration() {
    let _guard = ENV.lock().await;
    let home = store();
    let (_s, backend, uri) = project("fp_def").await;
    for (needle, file, declaration) in [
        ("parse(s)", "bynk/url.bynk", "fn parse("),
        ("then(", "bynk/ordering.bynk", "fn Ordering.then("),
        ("escapeText(s)", "bynk/html.bynk", "fn escapeText("),
    ] {
        let location = definition(&backend, &uri, pos_of(SRC, needle, false))
            .await
            .unwrap_or_else(|| panic!("`{needle}` has a definition"));
        let path = location.uri.to_file_path().unwrap();
        assert!(path.starts_with(home.join("std")), "{path:?}");
        assert!(path.ends_with(file), "{path:?}");
        assert!(
            line_at(&location).contains(declaration),
            "{}",
            line_at(&location)
        );
        assert!(std::fs::metadata(&path).unwrap().permissions().readonly());
        let unit = bynk_check::firstparty::UNITS
            .iter()
            .find(|u| u.identity_path == file)
            .unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), unit.source);
    }
    // A field of a first-party record is a declaration too.
    let field = definition(&backend, &uri, pos_of(SRC, "host\n", false)).await;
    assert!(
        field.is_some_and(|l| line_at(&l).contains("host: String")),
        "`Url.host` opens its field"
    );
}

/// `uses bynk.url` and its siblings link to the unit's materialised file.
#[tokio::test]
async fn first_party_uses_have_document_links() {
    let _guard = ENV.lock().await;
    let home = store();
    let (_s, backend, uri) = project("fp_links").await;
    let links = backend
        .document_link(DocumentLinkParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await
        .unwrap()
        .expect("links");
    let targets: Vec<String> = links
        .iter()
        .filter_map(|l| l.target.as_ref()?.to_file_path().ok())
        .map(|p| {
            p.strip_prefix(home.join("std"))
                .unwrap()
                .components()
                .skip(1)
                .collect::<PathBuf>()
        })
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    for unit in ["bynk/html.bynk", "bynk/ordering.bynk", "bynk/url.bynk"] {
        assert!(targets.iter().any(|t| t == unit), "{unit} in {targets:?}");
    }
}

/// A first-party symbol's hover ends with "View source", a link to the file at the declaration's
/// line.
#[tokio::test]
async fn hover_ends_with_a_view_source_link() {
    let _guard = ENV.lock().await;
    let (_s, backend, uri) = project("fp_hover").await;
    let hover = backend
        .hover(HoverParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: pos_of(SRC, "parse(s)", false),
            },
            work_done_progress_params: Default::default(),
        })
        .await
        .unwrap()
        .expect("hover");
    let HoverContents::Markup(m) = hover.contents else {
        panic!("markup")
    };
    let line = m.value.lines().last().unwrap();
    assert!(line.starts_with("[View source](<file://"), "{}", m.value);
    assert!(line.contains("/bynk/url.bynk#L33>)"), "{line}");
    assert!(
        m.value.contains("fn parse"),
        "the hover is otherwise as before: {}",
        m.value
    );
}

/// A first-party declaration is still no project symbol: rename is refused, references finds
/// nothing, workspace-symbol never lists it.
#[tokio::test]
async fn rename_references_and_workspace_symbol_never_surface_it() {
    let _guard = ENV.lock().await;
    let (_s, backend, uri) = project("fp_never").await;
    let at = pos_of(SRC, "parse(s)", false);
    let prepared = backend
        .prepare_rename(TextDocumentPositionParams {
            text_document: TextDocumentIdentifier { uri: uri.clone() },
            position: at,
        })
        .await;
    assert!(matches!(prepared, Ok(None) | Err(_)), "{prepared:?}");
    let renamed = backend
        .rename(RenameParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                position: at,
            },
            new_name: "read".into(),
            work_done_progress_params: Default::default(),
        })
        .await;
    assert!(matches!(renamed, Ok(None) | Err(_)), "{renamed:?}");
    let references = backend
        .references(ReferenceParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: at,
            },
            context: ReferenceContext {
                include_declaration: true,
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await
        .unwrap();
    assert!(references.is_none_or(|r| r.is_empty()), "no references");
    for query in ["parse", "escapeText", "then", "Url"] {
        let listed = backend
            .symbol(WorkspaceSymbolParams {
                query: query.into(),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
            .unwrap()
            .unwrap_or_default();
        assert!(
            listed
                .iter()
                .all(|s| !s.location.uri.path().contains("/std/")),
            "`{query}` lists a first-party symbol: {listed:?}"
        );
    }
}

/// A materialised file is read-only and not a project file: opening it gives no diagnostics (no
/// round is scheduled for it), and a reference in it can be followed into another unit.
#[tokio::test]
async fn a_materialised_file_has_no_diagnostics_and_follows_references() {
    let _guard = ENV.lock().await;
    let _ = store();
    let (_s, backend, uri) = project("fp_open").await;
    let location = definition(&backend, &uri, pos_of(SRC, "escapeText(s)", false))
        .await
        .unwrap();
    let html = location.uri.clone();
    let text = std::fs::read_to_string(html.to_file_path().unwrap()).unwrap();
    backend
        .did_open(DidOpenTextDocumentParams {
            text_document: TextDocumentItem {
                uri: html.clone(),
                language_id: "bynk".into(),
                version: 1,
                text: text.clone(),
            },
        })
        .await;
    {
        let state = backend.state.read().await;
        assert!(
            !state.single_file_generations.contains_key(&html),
            "no diagnostics are scheduled for a materialised source"
        );
    }
    // A name the unit declares itself resolves in the same file, a reference to another unit's
    // declaration opens that unit's file, and its own `uses` line opens the sibling.
    let here = definition(&backend, &html, pos_of(&text, "escapeText(s)", false)).await;
    assert!(here.is_some_and(|l| l.uri == html), "same-unit reference");
    let uses = text
        .lines()
        .position(|l| l.trim_start().starts_with("uses "))
        .expect("html uses a unit");
    let line = text.lines().nth(uses).unwrap();
    let col = line.find("bynk.").unwrap() as u32 + 1;
    let sibling = definition(&backend, &html, Position::new(uses as u32, col)).await;
    assert!(
        sibling.is_some_and(|l| l.uri != html && l.uri.path().contains("/std/")),
        "`{line}` opens the sibling unit"
    );
}

/// With no store directory that can be written, nothing changes from before: no definition, no
/// link, and the hover has no source line.
#[tokio::test]
async fn without_a_store_behaviour_is_as_before() {
    let _guard = ENV.lock().await;
    let home = store();
    let (_s, backend, uri) = project("fp_nostore").await;
    let blocker = std::env::temp_dir().join(format!("bynk-lsp-nostore-{}", std::process::id()));
    std::fs::write(&blocker, "a file, not a directory").unwrap();
    // SAFETY: the guard serialises every reader of the variable in this module.
    unsafe { std::env::set_var("BYNK_HOME", &blocker) };
    let found = definition(&backend, &uri, pos_of(SRC, "parse(s)", false)).await;
    let links = backend
        .document_link(DocumentLinkParams {
            text_document: TextDocumentIdentifier { uri: uri.clone() },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await
        .unwrap()
        .unwrap_or_default();
    let hover = backend
        .hover(HoverParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: pos_of(SRC, "parse(s)", false),
            },
            work_done_progress_params: Default::default(),
        })
        .await
        .unwrap();
    unsafe { std::env::set_var("BYNK_HOME", &home) };
    let _ = std::fs::remove_file(&blocker);
    assert!(found.is_none(), "no store, no location: {found:?}");
    assert!(
        links.iter().all(|l| l
            .target
            .as_ref()
            .is_none_or(|t| !t.path().contains("/std/"))),
        "no first-party link: {links:?}"
    );
    let HoverContents::Markup(m) = hover.expect("the hover itself is unchanged").contents else {
        panic!("markup")
    };
    assert!(!m.value.contains("View source"), "{}", m.value);
}

/// A diagnostic label in a first-party unit is `relatedInformation` pointing at the unit's
/// materialised source once the file exists, and a note (as before) when the unit is unknown.
#[tokio::test]
async fn a_label_in_a_first_party_unit_points_at_its_source() {
    let _guard = ENV.lock().await;
    let home = store();
    let url = bynk_check::firstparty::UNITS
        .iter()
        .find(|u| u.name == "bynk.url")
        .unwrap();
    let declared = url.source.find("fn parse(").unwrap() + 3;
    let span = bynk_syntax::span::Span::new(declared, declared + "parse".len());
    let text = "context app\n";
    let positions = crate::position::PositionMap::new(text);
    let uri = Url::parse("file:///z.bynk").unwrap();
    let diagnostic = |identity_path: &'static str| {
        let d = bynk_ide::Diagnostic {
            severity: bynk_syntax::Severity::Error,
            error: bynk_syntax::CompileError::new(
                "bynk.test",
                bynk_syntax::span::Span::new(0, 7),
                "msg",
            )
            .with_label(span, "declared here"),
            label_files: vec![bynk_ide::LabelFile::FirstParty {
                identity_path,
                source: url.source,
            }],
        };
        make_diagnostic(&d, &positions, &uri, &ProjectFiles::new())
    };

    let related = diagnostic("bynk/url.bynk")
        .related_information
        .expect("a related location");
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].message, "declared here");
    let path = related[0].location.uri.to_file_path().unwrap();
    assert!(path.starts_with(home.join("std")) && path.ends_with("bynk/url.bynk"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), url.source);
    let at = &related[0].location.range;
    let line = url.source.lines().nth(at.start.line as usize).unwrap();
    assert!(line.contains("fn parse("), "{line}");

    // An unknown unit has nothing to open: a note, as before.
    let unknown = diagnostic("bynk/nope.bynk");
    assert!(unknown.related_information.is_none());
    assert_eq!(unknown.message, "msg\n\nnote: declared here");
}
