//! #4979: the analysis (the language server's path) attributes the event-schema registry errors to
//! the file that declares the event, as the build pipeline does, rather than reporting them with
//! no source file.

const LOCK: &str = include_str!(
    "../../bynk-tests/tests/fixtures/explain/bynk.event.schema_version_mismatch/bad/bynk.schema.lock"
);
const ORDER: &str = include_str!(
    "../../bynk-tests/tests/fixtures/explain/bynk.event.schema_version_mismatch/bad/src/commerce/order.bynk"
);

#[test]
fn a_schema_version_mismatch_lands_in_the_declaring_file() {
    let root = std::env::temp_dir().join(format!("bynk-lsp-registry-attr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let src = root.join("src");
    std::fs::create_dir_all(src.join("commerce")).expect("create test root");
    std::fs::write(src.join("commerce/order.bynk"), ORDER).expect("write file");

    let roots = bynk_ide::AnalysisRoots::SingleTree(src);
    let sources = bynk_testkit::read_project_sources(&roots);
    let lock = bynk_ide::SchemaLock::On {
        existing: Some(LOCK.to_string()),
    };
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &lock);
    let code = "bynk.event.schema_version_mismatch";

    assert!(
        diag.unattributed.iter().all(|d| d.error.category != code),
        "{code} must not be left unattributed: {:?}",
        diag.unattributed
    );
    let file = diag
        .files
        .iter()
        .find(|f| f.diagnostics.iter().any(|d| d.error.category == code))
        .unwrap_or_else(|| panic!("{code} must be reported on a file"));
    assert!(
        file.source_path.ends_with("order.bynk"),
        "{:?}",
        file.source_path
    );
    let _ = std::fs::remove_dir_all(&root);
}
