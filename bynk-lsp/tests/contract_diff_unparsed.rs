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
        Self::with_manifest(tag, cart_files, "")
    }

    /// [`Self::with_cart_files`] with `extra` appended to `bynk.toml`.
    fn with_manifest(tag: &str, cart_files: &[(&str, &str)], extra: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("bynk-4987-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/shop")).unwrap();
        std::fs::create_dir_all(dir.join("src/billing")).unwrap();
        std::fs::write(
            dir.join("bynk.toml"),
            format!("[project]\nname = \"shop\"\n{extra}"),
        )
        .unwrap();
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
        self.round_with_ledger(files, None)
    }

    /// [`Self::round`] with a `bynk.deploy.lock` text as the ledger read.
    fn round_with_ledger(&self, files: &[(&str, &str)], ledger: Option<&str>) -> Round {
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
            ledger.map_or((LedgerState::Absent, None), |l| {
                (LedgerState::Read, Some(l))
            }),
            &self.root,
            &diag.index,
            &snapshots,
        );
        Round {
            categories,
            model,
            contract_diff: diag.contract_diff,
            snapshots,
            root: self.root.clone(),
        }
    }

    /// Write the lock the project was built with, for a request that reads it from disk.
    fn write_lock(&self) {
        std::fs::write(self.root.join("bynk.schema.lock"), &self.lock).unwrap();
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
    contract_diff: bynk_check::analysis::ContractDiff,
    snapshots: HashMap<PathBuf, String>,
    root: PathBuf,
}

impl Round {
    /// `bynk/agentShape`'s answer for a name no parsed declaration was found for.
    fn unparsed_shape(&self, key: &str) -> Option<bynk_lsp::agent_shape_request::WireAgentShape> {
        bynk_lsp::agent_shape_request::unparsed_answer(
            key,
            &self.contract_diff,
            &self.root,
            &self.snapshots,
        )
    }

    /// The `services` row for `quote`, as `(status, live, current, loc path suffix)`.
    fn quote_row(&self) -> Option<&bynk_lsp::contract_diff_request::CdService> {
        let rows: Vec<_> = self
            .model
            .services
            .iter()
            .filter(|s| s.service == "quote")
            .collect();
        assert!(rows.len() <= 1, "one row at most: {rows:?}");
        rows.first().copied()
    }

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

// -- #5022: `services` rows --------------------------------------------------------------------

/// A `shop.cart` context providing one `on call` service, `quote`.
fn quoting(body: &str) -> String {
    format!(
        "context shop.cart\n\nservice quote {{\n  on call(x: Int) -> Effect[Int] by Caller {{\n    {body}\n  }}\n}}\n"
    )
}

/// What `bynk.deploy.lock` recorded for `shop.cart`'s Worker: `quote` live at a hash no source matches.
const LEDGER: &str = "version = 1\n[environments.default.workers.shop-cart]\ndeployed = true\n\
    [environments.default.workers.shop-cart.contracts]\nquote = \"aaaa\"\n";

fn quoted_project(tag: &str) -> Project {
    Project::with_cart_files(tag, &[("shop/cart.bynk", &quoting("Effect.pure(x)"))])
}

#[test]
fn a_service_in_a_declaration_that_does_not_parse_is_unknown_not_removed() {
    let p = quoted_project("svc-skipped");
    let good = quoting("Effect.pure(x)");
    let r = p.round_with_ledger(
        &[("shop/cart.bynk", &good), ("shop/other.bynk", OTHER)],
        Some(LEDGER),
    );
    // The ordinary row: the source parses, and its contract is not the recorded `aaaa`.
    assert_eq!(r.quote_row().map(|s| s.status), Some("changed"));

    // A broken handler body: recovery skips the whole service.
    let broken = quoting("1 +");
    let r = p.round_with_ledger(
        &[("shop/cart.bynk", &broken), ("shop/other.bynk", OTHER)],
        Some(LEDGER),
    );
    let row = r.quote_row().expect("a row for `quote`");
    assert_eq!(row.status, "unknown", "{row:?}");
    assert_eq!(row.live.as_deref(), Some("aaaa"));
    assert!(row.current.is_none() && row.compat.is_none());
    let loc = row.loc.as_ref().expect("the one file that does not parse");
    assert!(
        loc.uri.path().ends_with("src/shop/cart.bynk"),
        "{:?}",
        loc.uri
    );
}

#[test]
fn a_service_really_removed_stays_removed_beside_an_unrelated_unparsed_file() {
    let p = quoted_project("svc-removed");
    // `quote` is gone from the source; the file that fails to parse is `billing/invoices.bynk`, whose
    // path cannot hold `shop.cart`'s services.
    let no_service = "context shop.cart\n\nfn ping() -> Int { 1 }\n";
    let invoices = "commons billing.invoices\n\nfn broken( -> Int { 1 }\n";
    let r = p.round_with_ledger(
        &[
            ("shop/cart.bynk", no_service),
            ("shop/other.bynk", OTHER),
            ("billing/invoices.bynk", invoices),
        ],
        Some(LEDGER),
    );
    assert!(r.categories.iter().any(|c| c.starts_with("bynk.parse.")));
    let row = r.quote_row().expect("a row for `quote`");
    assert_eq!(row.status, "removed", "{row:?}");
    assert!(row.loc.is_none());
}

#[test]
fn a_service_whose_context_header_does_not_parse_is_unknown_by_its_worker() {
    let p = quoted_project("svc-header");
    // No unit is recovered from the file, so `shop.cart` is not a current context at all and its
    // Worker is one no context maps to; the file's path `shop/cart.bynk` could declare it.
    let broken = quoting("Effect.pure(x)").replace("context shop.cart", "context shop.");
    let r = p.round_with_ledger(
        &[("shop/cart.bynk", &broken), ("shop/other.bynk", OTHER)],
        Some(LEDGER),
    );
    let row = r.quote_row().expect("a row for `quote`");
    assert_eq!(row.status, "unknown", "{row:?}");
    let loc = row
        .loc
        .as_ref()
        .expect("the one file that could declare it");
    assert!(
        loc.uri.path().ends_with("src/shop/cart.bynk"),
        "{:?}",
        loc.uri
    );

    // The same Worker with an unrelated broken header elsewhere is removed.
    let none = "context shop.cart\n\nfn ping() -> Int { 1 }\n";
    let header = "commons billing.\n\nfn f() -> Int { 1 }\n";
    let r = p.round_with_ledger(
        &[
            ("shop/cart.bynk", none),
            ("shop/other.bynk", OTHER),
            ("billing/invoices.bynk", header),
        ],
        Some(LEDGER),
    );
    assert_eq!(r.quote_row().map(|s| s.status), Some("removed"));
}

// -- #5021: `bynk/agentShape` -------------------------------------------------------------------

#[test]
fn an_agent_in_a_declaration_that_does_not_parse_has_an_unknown_declared_shape() {
    let p = Project::new("shape-skipped");
    p.write_lock();
    // A broken handler body: recovery skips the whole agent, so no declaration can be read.
    let broken = cart("  store owner: Cell[String]\n  store n: Cell[Int]", "1 +");
    let r = p.round(&[("shop/cart.bynk", &broken), ("shop/other.bynk", OTHER)]);
    let shape = r.unparsed_shape("shop.cart.Cart").expect("an answer");
    assert_eq!(shape.declared_status, "unknown");
    assert!(shape.declared.is_empty());
    assert_eq!(shape.agent, "shop.cart.Cart");
    // The recorded half is still answered.
    let locked = shape.locked.as_ref().expect("the lock records the class");
    assert_eq!(locked.fields.len(), 2);
    let loc = shape
        .loc
        .as_ref()
        .expect("the one file that does not parse");
    assert!(
        loc.uri.path().ends_with("src/shop/cart.bynk"),
        "{:?}",
        loc.uri
    );

    // A broken unit header: the path rule.
    let header = cart("  store owner: Cell[String]\n  store n: Cell[Int]", "1")
        .replace("context shop.cart", "context shop.");
    let r = p.round(&[("shop/cart.bynk", &header), ("shop/other.bynk", OTHER)]);
    assert_eq!(
        r.unparsed_shape("shop.cart.Cart")
            .map(|s| s.declared_status),
        Some("unknown")
    );
}

#[test]
fn an_agent_no_parse_failure_accounts_for_has_no_unknown_answer() {
    let p = Project::new("shape-none");
    p.write_lock();
    // `Cart` really was removed; the file that does not parse is an unrelated one.
    let no_agent = "context shop.cart\n\nfn ping() -> Int { 1 }\n";
    let invoices = "commons billing.invoices\n\nfn broken( -> Int { 1 }\n";
    let r = p.round(&[
        ("shop/cart.bynk", no_agent),
        ("shop/other.bynk", OTHER),
        ("billing/invoices.bynk", invoices),
    ]);
    assert!(r.unparsed_shape("shop.cart.Cart").is_none());
    // A name the lock does not record has no answer either, even in a unit with a broken file.
    let broken = cart("  store owner: Cell[String]\n  store n: Cell[Int]", "1 +");
    let r = p.round(&[("shop/cart.bynk", &broken), ("shop/other.bynk", OTHER)]);
    assert!(r.unparsed_shape("shop.cart.Missing").is_none());
}

#[test]
fn a_worker_group_member_with_a_broken_header_hides_its_services_from_its_siblings_rows() {
    // `shop.cart` and `shop.pricing` share one Worker, `core`. Cart's unit header does not parse and
    // pricing still does, so cart's recorded `quote` is judged in pricing's loop: the file that could
    // be cart still makes it `unknown`, not `removed`.
    let pricing = "context shop.pricing\n\nservice price {\n  on call(x: Int) -> Effect[Int] by Caller {\n    Effect.pure(x)\n  }\n}\n";
    let p = Project::with_manifest(
        "svc-group",
        &[
            ("shop/cart.bynk", &quoting("Effect.pure(x)")),
            ("shop/pricing.bynk", pricing),
        ],
        "\n[deploy.workers.core]\ncontexts = [\"shop.cart\", \"shop.pricing\"]\n",
    );
    let ledger = "version = 1\n[environments.default.workers.core]\ndeployed = true\n\
        [environments.default.workers.core.contracts]\nquote = \"aaaa\"\nprice = \"bbbb\"\n";
    let broken = quoting("Effect.pure(x)").replace("context shop.cart", "context shop.");
    let r = p.round_with_ledger(
        &[
            ("shop/cart.bynk", &broken),
            ("shop/pricing.bynk", pricing),
            ("shop/other.bynk", OTHER),
        ],
        Some(ledger),
    );
    let row = r.quote_row().expect("a row for `quote`");
    assert_eq!(row.status, "unknown", "{row:?}");
    let loc = row.loc.as_ref().expect("the one file that could be cart");
    assert!(
        loc.uri.path().ends_with("src/shop/cart.bynk"),
        "{:?}",
        loc.uri
    );

    // Without the broken header, `quote` really is gone from the group.
    let none = "context shop.cart\n\nfn ping() -> Int { 1 }\n";
    let r = p.round_with_ledger(
        &[
            ("shop/cart.bynk", none),
            ("shop/pricing.bynk", pricing),
            ("shop/other.bynk", OTHER),
        ],
        Some(ledger),
    );
    // The Worker's record is judged once, as the group's: `quote` is one removal, not one per member.
    let rows: Vec<_> = r
        .model
        .services
        .iter()
        .filter(|s| s.service == "quote")
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].status, "removed");
    // Its owner is not in the record (a group's contracts are keyed by service name), so the row names
    // the Worker.
    assert_eq!(rows[0].context, "core");
    assert!(
        r.model
            .services
            .iter()
            .all(|s| s.service != "price" || s.status != "removed")
    );
}
