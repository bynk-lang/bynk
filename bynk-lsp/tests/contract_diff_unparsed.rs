//! #4987: `bynk/contractDiff` does not report a class in a file that fails to parse as removed.
//!
//! A real project is built (so the lock is the one `bynk build` writes), then the source is broken in
//! the ways an author breaks it while editing, and the round's diff and diagnostics are read as the
//! server hands them out. A recorded class whose declaration sits in a file that does not parse is an
//! `unknown` row ("the file declaring it does not parse"), with no `bynk.agent.class_removed`
//! diagnostic beside it; a class that really was removed stays removed, even beside an unrelated file
//! that fails to parse.

use std::collections::HashMap;
use std::path::PathBuf;

use bynk_driver::project::{BuildTarget, SchemaLock};
use bynk_lsp::contract_diff_request::{CdModel, LedgerState, to_wire};

const OTHER: &str = "commons shop.other\n\nfn f() -> Int { 1 }\n";
const INVOICES: &str = "commons billing.invoices\n\nfn f() -> Int { 1 }\n";

fn cart(store: &str, handler: &str) -> String {
    format!(
        "context shop.cart\n\nagent Cart {{\n  key id: String\n\n{store}\n\n  on call ping() -> Effect[Int] {{\n    {handler}\n  }}\n}}\n"
    )
}

struct Project {
    root: PathBuf,
    lock: String,
}

impl Project {
    /// A project with `shop/cart.bynk` (an agent `Cart`) and `shop/other.bynk`, built once for its lock.
    fn new(tag: &str) -> Self {
        let good = cart("  store owner: Cell[String]\n  store n: Cell[Int]", "1");
        Self::with_cart_files(tag, &[("shop/cart.bynk", &good)])
    }

    /// The same project with the `shop.cart` unit's files at `cart_files` (project-relative path →
    /// source), for a unit that spans several files.
    fn with_cart_files(tag: &str, cart_files: &[(&str, &str)]) -> Self {
        let dir = std::env::temp_dir().join(format!("bynk-4987-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/shop")).unwrap();
        std::fs::create_dir_all(dir.join("src/billing")).unwrap();
        std::fs::write(dir.join("bynk.toml"), "[project]\nname = \"shop\"\n").unwrap();
        for (path, src) in cart_files {
            let file = dir.join("src").join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, src).unwrap();
        }
        std::fs::write(dir.join("src/shop/other.bynk"), OTHER).unwrap();
        std::fs::write(dir.join("src/billing/invoices.bynk"), INVOICES).unwrap();
        let options = bynk_testkit::compile_options_single(dir.join("src"))
            .target(BuildTarget::Bundle)
            .schema_registry(SchemaLock::On { existing: None });
        let out = bynk_driver::project::compile_project(&options)
            .unwrap_or_else(|_| panic!("the project builds"));
        let lock = out.schema_lock.expect("a lock");
        Project {
            root: dir.canonicalize().unwrap(),
            lock,
        }
    }

    /// One round with `files` (project-relative path → source) as the editor's buffers: the diff, the
    /// diagnostics' categories and the wire model.
    fn round(&self, files: &[(&str, &str)]) -> Round {
        // The analysis reads every file from the overlay: the project's own files as they are, then the
        // buffers `files` names over them.
        let mut overlay: HashMap<PathBuf, String> = HashMap::from([
            (self.root.join("src/shop/other.bynk"), OTHER.to_string()),
            (
                self.root.join("src/billing/invoices.bynk"),
                INVOICES.to_string(),
            ),
        ]);
        for (p, s) in files {
            overlay.insert(self.root.join("src").join(p), (*s).to_string());
        }
        let diag = bynk_ide::diagnose_project_with(
            &bynk_ide::AnalysisRoots::Project(self.root.clone()),
            &overlay,
            &SchemaLock::On {
                existing: Some(self.lock.clone()),
            },
        );
        let categories = diag
            .files
            .iter()
            .flat_map(|f| f.diagnostics.iter())
            .chain(diag.unattributed.iter())
            .map(|d| d.error.category)
            .collect();
        let snapshots = diag
            .files
            .iter()
            .map(|f| (f.source_path.clone(), f.text.clone()))
            .collect();
        let model = to_wire(
            &diag.contract_diff,
            (LedgerState::Absent, None),
            &self.root,
            &diag.index,
            &snapshots,
        );
        Round { categories, model }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Round {
    categories: Vec<&'static str>,
    model: CdModel,
}

impl Round {
    fn removed_diagnostic(&self) -> bool {
        self.categories.contains(&"bynk.agent.class_removed")
    }

    /// The one change row for `Cart`, as `(class, detail)`.
    fn cart_row(&self) -> Option<(&'static str, String)> {
        let rows: Vec<_> = self
            .model
            .changes
            .iter()
            .filter(|c| c.name == "Cart")
            .collect();
        assert!(rows.len() <= 1, "one row at most: {rows:?}");
        rows.first().map(|c| (c.class, c.detail.clone()))
    }
}

const UNKNOWN: &str = "the file declaring it does not parse";
const REMOVED: &str = "recorded in the lock but no longer declared";

#[test]
fn a_migration_step_with_a_hole_is_unknown_not_removed() {
    let p = Project::new("hole");
    // The issue's case: the step the **Add migration** action writes has a `_` hole, so the file
    // does not parse and recovery skips the whole agent.
    let broken = cart(
        "  store owner: Cell[Int]\n  store n: Cell[Int]\n\n  migrate from 1 (old: CartV1) {\n    owner := _\n  }",
        "1",
    );
    let r = p.round(&[("shop/cart.bynk", &broken), ("shop/other.bynk", OTHER)]);
    assert_eq!(r.cart_row(), Some(("unknown", UNKNOWN.to_string())));
    assert!(!r.removed_diagnostic(), "{:?}", r.categories);
    let row = r.model.changes.iter().find(|c| c.name == "Cart").unwrap();
    assert_eq!(row.locked_version, 1);
    // It points at the file that does not parse (the unit's one file), at its start.
    let loc = row.loc.as_ref().expect("a location");
    assert!(
        loc.uri.path().ends_with("src/shop/cart.bynk"),
        "{:?}",
        loc.uri
    );
    assert_eq!((loc.range.start.line, loc.range.end.line), (0, 0));
    // Once the file parses again, the row is the ordinary one: this source is the lock's own.
    let good = cart("  store owner: Cell[String]\n  store n: Cell[Int]", "1");
    let r = p.round(&[("shop/cart.bynk", &good), ("shop/other.bynk", OTHER)]);
    assert_eq!(r.cart_row(), None);
    assert!(!r.removed_diagnostic());
}

#[test]
fn a_broken_store_line_or_handler_body_is_unknown_not_removed() {
    let p = Project::new("body");
    for (name, src) in [
        (
            "a broken store line",
            cart("  store owner: Cell[\n  store n: Cell[Int]", "1"),
        ),
        (
            "a broken handler body",
            cart("  store owner: Cell[String]\n  store n: Cell[Int]", "1 +"),
        ),
    ] {
        let r = p.round(&[("shop/cart.bynk", &src), ("shop/other.bynk", OTHER)]);
        assert_eq!(
            r.cart_row(),
            Some(("unknown", UNKNOWN.to_string())),
            "{name}"
        );
        assert!(!r.removed_diagnostic(), "{name}: {:?}", r.categories);
    }
}

#[test]
fn a_broken_unit_header_is_unknown_by_its_path() {
    let p = Project::new("header");
    // No unit is recovered from the file, so no declaration can be named; the path `shop/cart.bynk`
    // can declare `shop.cart`.
    let broken = cart("  store owner: Cell[String]\n  store n: Cell[Int]", "1")
        .replace("context shop.cart", "context shop.");
    let r = p.round(&[("shop/cart.bynk", &broken), ("shop/other.bynk", OTHER)]);
    assert_eq!(r.cart_row(), Some(("unknown", UNKNOWN.to_string())));
    assert!(!r.removed_diagnostic(), "{:?}", r.categories);
    let row = r.model.changes.iter().find(|c| c.name == "Cart").unwrap();
    let loc = row
        .loc
        .as_ref()
        .expect("the one file that could declare it");
    assert!(
        loc.uri.path().ends_with("src/shop/cart.bynk"),
        "{:?}",
        loc.uri
    );
}

#[test]
fn a_class_that_was_really_removed_stays_removed_beside_an_unrelated_unparsed_file() {
    let p = Project::new("removed");
    // `Cart` is gone from the source (the file declares no agent) and the project has a file that
    // fails to parse, at a path that cannot hold `shop.cart`.
    let no_agent = "context shop.cart\n\nfn ping() -> Int { 1 }\n";
    let invoices = "commons billing.invoices\n\nfn broken( -> Int { 1 }\n";
    let r = p.round(&[
        ("shop/cart.bynk", no_agent),
        ("shop/other.bynk", OTHER),
        ("billing/invoices.bynk", invoices),
    ]);
    assert!(
        r.categories.iter().any(|c| c.starts_with("bynk.parse.")),
        "the unrelated file does not parse: {:?}",
        r.categories
    );
    assert_eq!(r.cart_row(), Some(("breaking", REMOVED.to_string())));
    assert!(r.removed_diagnostic(), "{:?}", r.categories);
    // A broken header in that unrelated file is no different: its path cannot declare `shop.cart`.
    let header = "commons billing.\n\nfn f() -> Int { 1 }\n";
    let r = p.round(&[
        ("shop/cart.bynk", no_agent),
        ("shop/other.bynk", OTHER),
        ("billing/invoices.bynk", header),
    ]);
    assert_eq!(r.cart_row(), Some(("breaking", REMOVED.to_string())));
    assert!(r.removed_diagnostic(), "{:?}", r.categories);
}

#[test]
fn a_class_removed_from_a_unit_with_an_unrelated_syntax_error_stays_removed() {
    let p = Project::new("removed-own-unit");
    // The unit's own file declares no `Cart` and has a syntax error of its own: recovery skipped
    // a function, not the agent, so the class is really gone.
    let broken = "context shop.cart\n\nfn broken( -> Int { 1 }\n";
    let r = p.round(&[("shop/cart.bynk", broken), ("shop/other.bynk", OTHER)]);
    assert!(
        r.categories.iter().any(|c| c.starts_with("bynk.parse.")),
        "{:?}",
        r.categories
    );
    assert_eq!(r.cart_row(), Some(("breaking", REMOVED.to_string())));
    assert!(r.removed_diagnostic(), "{:?}", r.categories);
}

#[test]
fn a_multi_file_unit_points_at_its_broken_file() {
    // `shop.cart` is a directory unit: `shop/cart/agent.bynk` declares `Cart`, `shop/cart/helpers.bynk`
    // is its second file.
    let agent = cart("  store owner: Cell[String]\n  store n: Cell[Int]", "1");
    let helpers = "context shop.cart\n\nfn helper() -> Int { 1 }\n";
    let p = Project::with_cart_files(
        "two-files",
        &[
            ("shop/cart/agent.bynk", &agent),
            ("shop/cart/helpers.bynk", helpers),
        ],
    );
    // Only `agent.bynk` is broken, so only it can hold the declaration recovery skipped, and the row
    // points there.
    let broken = cart("  store owner: Cell[\n  store n: Cell[Int]", "1");
    let r = p.round(&[
        ("shop/cart/agent.bynk", &broken),
        ("shop/cart/helpers.bynk", helpers),
    ]);
    assert_eq!(r.cart_row(), Some(("unknown", UNKNOWN.to_string())));
    assert!(!r.removed_diagnostic(), "{:?}", r.categories);
    let row = r.model.changes.iter().find(|c| c.name == "Cart").unwrap();
    let loc = row.loc.as_ref().expect("the broken file");
    assert!(
        loc.uri.path().ends_with("src/shop/cart/agent.bynk"),
        "{:?}",
        loc.uri
    );
}
