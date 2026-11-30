//! #3688: `bynk/boundaryUses` — which boundary entries reach a type, changed or not, end to end
//! against real analysed projects and a real `bynk.schema.lock` (read as the server hands it to
//! the analysis) and deploy ledger text. The request is exercised through its lowering
//! (`boundary_uses_request::to_wire`), as `architecture_request.rs` exercises its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bynk_check::analysis::{ContractDiff, LockState};
use bynk_ide::boundary_uses::{BoundaryUses, ServiceUse, boundary_uses};
use bynk_lsp::boundary_uses_request::{self, WireBoundaryUses};
use bynk_lsp::contract_diff_request::LedgerState;

/// The `bynk.schema.lock` `bynk build` writes for [`CATALOG`] and [`ORDERS`].
const LOCK: &str = r#"version = 2

[events."shop.orders.OrderPlaced"]
schema = 1

[[events."shop.orders.OrderPlaced".fields]]
name = "choice"
type = "Choice"
default = false

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "choice"
type = "|"

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "choice|Pick"
type = "variant"

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "choice|Pick.line"
type = "{}"

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "choice|Pick.line.sku"
type = "String"

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "choice|Skip"
type = "variant"

[[events."shop.orders.OrderPlaced".fields]]
name = "line"
type = "Line"
default = false

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "line"
type = "{}"

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "line.sku"
type = "String"

[[events."shop.orders.OrderPlaced".fields]]
name = "note"
type = "Option[Line]"
default = false

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "note"
type = "Option"

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "note?"
type = "{}"

[[events."shop.orders.OrderPlaced".fields.paths]]
path = "note?.sku"
type = "String"

[[events."shop.orders.OrderPlaced".fields]]
name = "qty"
type = "Qty"
default = false

[events."shop.orders.Pinged"]
schema = 1

[[events."shop.orders.Pinged".fields]]
name = "n"
type = "Int"
default = false

[agents."shop.orders.Cart"]
version = 1
floor = 1

[[agents."shop.orders.Cart".shapes]]
version = 1
additive = false

[[agents."shop.orders.Cart".shapes.fields]]
name = "lines"
kind = "Map"
type = "String, {sku: String}"
refinement = "String, {sku: String}"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "lines#0"
type = "String"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "lines#1"
type = "{}"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "lines#1.sku"
type = "String"

[[agents."shop.orders.Cart".shapes.fields]]
name = "tree"
kind = "Cell"
type = "Option[{children: List[@1], value: {sku: String}}]"
refinement = "Option[{children: List[@1], value: {sku: String}}]"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "tree"
type = "Option"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "tree?"
type = "{}"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "tree?.children"
type = "List"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "tree?.children[]"
type = "@1"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "tree?.value"
type = "{}"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "tree?.value.sku"
type = "String"
"#;

const CATALOG: &str =
    "commons shop.catalog\n\ntype Line = { sku: String }\ntype Qty = Int where Positive\n";

const ORDERS: &str = r#"context shop.orders

uses shop.catalog

type Choice = | Pick(line: Line) | Skip
type Tree = { value: Line, children: List[Tree] }
type Order = { id: String, lines: List[Line], note: Option[Line], qty: Qty }

event OrderPlaced = { line: Line, note: Option[Line], choice: Choice, qty: Qty }
event Pinged = { n: Int }

agent Cart {
  key id: String
  store lines: Map[String, Line]
  store tree: Cell[Option[Tree]]

  on call ping() -> Effect[Int] { 1 }
}

service place {
  on call(order: Order) -> Effect[Line] by Caller {
    Effect.pure(Line { sku: "s" })
  }
}
"#;

fn setup(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "bynk-lsp-boundary-uses-{test}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).expect("create test root");
    for (rel, contents) in files {
        std::fs::write(root.join("src").join(rel), contents).expect("write file");
    }
    root.join("src")
}

struct Round {
    uses: BoundaryUses,
    diff: ContractDiff,
    snaps: HashMap<PathBuf, String>,
    index: bynk_check::index::ProjectIndex,
    root: PathBuf,
}

/// Analyse the project against `lock` (`None`: reconciliation off, no lock read) and ask for
/// `target`'s boundary uses.
fn round(test: &str, orders: &str, lock: Option<&str>, target: &str) -> Round {
    let root = setup(test, &[("catalog.bynk", CATALOG), ("orders.bynk", orders)]);
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let schema_lock = match lock {
        None => bynk_ide::SchemaLock::Off,
        Some(text) => bynk_ide::SchemaLock::On {
            existing: Some(text.to_string()),
        },
    };
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &schema_lock);
    let uses = boundary_uses(
        target,
        &diag.type_info,
        &diag.boundary_info,
        &diag.contract_diff,
    )
    .expect("the type is declared");
    Round {
        uses,
        diff: diag.contract_diff.clone(),
        snaps: diag
            .files
            .iter()
            .map(|f| (f.source_path.clone(), f.text.clone()))
            .collect(),
        index: diag.index.clone(),
        root,
    }
}

fn wire(r: &Round, ledger: (LedgerState, Option<&str>)) -> WireBoundaryUses {
    boundary_uses_request::to_wire(&r.uses, &r.diff, ledger, &r.root, &r.index, &r.snaps)
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// A type reached through an unchanged event, an agent's store and a service's parameter and
/// return, in the lock's own path syntax: under an `Option`, a `List`, a sum variant, a map value,
/// and a recursive type (the back-reference closes it, so `Line` is found once, not forever).
#[test]
fn a_type_is_found_under_option_list_variant_map_and_recursion_with_its_paths() {
    let r = round("paths", ORDERS, Some(LOCK), "shop.catalog.Line");

    let placed = r
        .uses
        .events
        .iter()
        .find(|e| e.name == "OrderPlaced")
        .unwrap();
    assert_eq!(
        sorted(placed.paths.clone()),
        strings(&["choice|Pick.line", "line", "note?"])
    );
    assert!(
        !r.uses.events.iter().any(|e| e.name == "Pinged"),
        "an event that does not reach the type is left out"
    );

    let cart = r.uses.agents.iter().find(|a| a.name == "Cart").unwrap();
    // A recursive type is found where it holds the type, not again through its back-reference.
    assert_eq!(
        sorted(cart.paths.clone()),
        strings(&["lines#1", "tree?.value"])
    );

    let place = r
        .uses
        .services
        .iter()
        .find(|s| s.service == "place")
        .unwrap();
    assert_eq!(
        sorted(place.positions.clone()),
        strings(&["param:order.lines[]", "param:order.note?", "return"])
    );
}

/// A refined type is found too, and a type no entry reaches has no uses.
#[test]
fn a_refined_type_is_found_and_an_unreached_type_has_no_uses() {
    let r = round("refined", ORDERS, Some(LOCK), "shop.catalog.Qty");
    let placed = r
        .uses
        .events
        .iter()
        .find(|e| e.name == "OrderPlaced")
        .unwrap();
    assert_eq!(placed.paths, strings(&["qty"]));
    assert_eq!(r.uses.services[0].positions, strings(&["param:order.qty"]));

    let none = round("none", ORDERS, Some(LOCK), "shop.orders.Tree");
    assert!(none.uses.events.is_empty());
    assert_eq!(none.uses.agents.len(), 1, "Cart stores a Tree");
    assert!(none.uses.services.is_empty());

    assert!(
        boundary_uses(
            "shop.nowhere.Gone",
            &HashMap::new(),
            &HashMap::new(),
            &ContractDiff::default()
        )
        .is_none(),
        "a type the project does not declare answers nothing"
    );
}

/// Standing against the lock: an entry the lock records and this source agrees with is
/// `unchanged` (and carries the recorded version), one whose shape differs is `changed`, and one
/// the lock does not record is `notLocked`; with no lock at all there is no standing.
#[test]
fn standing_against_the_lock_is_unchanged_changed_not_locked_or_absent() {
    let unchanged = round("unchanged", ORDERS, Some(LOCK), "shop.catalog.Line");
    let w = wire(&unchanged, (LedgerState::Absent, None));
    assert_eq!(w.lock, bynk_lsp::contract_diff_request::LockWire::Read);
    let placed = w.events.iter().find(|e| e.name == "OrderPlaced").unwrap();
    assert_eq!(placed.standing, Some("unchanged"));
    assert_eq!(placed.locked_version, Some(1));
    let cart = w.agents.iter().find(|a| a.name == "Cart").unwrap();
    assert_eq!(cart.standing, Some("unchanged"));
    assert_eq!(cart.locked_version, Some(1));

    // The source adds a field without a default: the entry differs from the lock.
    let changed_src = ORDERS.replace(
        "event OrderPlaced = { line: Line,",
        "event OrderPlaced = { extra: String, line: Line,",
    );
    let changed = round("changed", &changed_src, Some(LOCK), "shop.catalog.Line");
    let w = wire(&changed, (LedgerState::Absent, None));
    let placed = w.events.iter().find(|e| e.name == "OrderPlaced").unwrap();
    assert_eq!(placed.standing, Some("changed"));
    assert_eq!(placed.locked_version, Some(1));
    // Unchanged entries are still reported.
    let cart = w.agents.iter().find(|a| a.name == "Cart").unwrap();
    assert_eq!(cart.standing, Some("unchanged"));

    // A lock that records neither.
    let empty = round(
        "notlocked",
        ORDERS,
        Some("version = 2\n"),
        "shop.catalog.Line",
    );
    let w = wire(&empty, (LedgerState::Absent, None));
    assert!(w.events.iter().all(|e| e.standing == Some("notLocked")));
    assert!(w.agents.iter().all(|a| a.standing == Some("notLocked")));

    // No lock read: the entries are listed, with no standing to report.
    let absent = round("nolock", ORDERS, None, "shop.catalog.Line");
    let w = wire(&absent, (LedgerState::Absent, None));
    assert_eq!(absent.diff.lock, LockState::Absent);
    assert_eq!(w.lock, bynk_lsp::contract_diff_request::LockWire::Absent);
    assert!(!w.events.is_empty());
    assert!(w.events.iter().all(|e| e.standing.is_none()));
    assert!(w.events.iter().all(|e| e.locked_version.is_none()));

    // A lock that cannot be read.
    let bad = round("badlock", ORDERS, Some("not toml ["), "shop.catalog.Line");
    let w = wire(&bad, (LedgerState::Absent, None));
    assert_eq!(
        w.lock,
        bynk_lsp::contract_diff_request::LockWire::Unreadable
    );
    assert!(w.events.iter().all(|e| e.standing.is_none()));
}

const WORKER: &str = "shop-orders";

fn ledger_with(contracts: &str) -> String {
    format!(
        "version = 1\n[environments.production.workers.{WORKER}]\ndeployed = true\n{contracts}\n\
         [environments.staging.workers.other]\ndeployed = true\n"
    )
}

/// A service's standing in each environment of the deploy ledger: the live contract hash decides.
#[test]
fn a_services_deployed_standing_is_read_from_the_ledger_by_hash() {
    let r = round("ledger", ORDERS, Some(LOCK), "shop.catalog.Line");
    let hash = r.uses.services[0].hash.clone().expect("a provided hash");

    let same = ledger_with(&format!(
        "[environments.production.workers.{WORKER}.contracts]\nplace = \"{hash}\"\n"
    ));
    let w = wire(&r, (LedgerState::Read, Some(&same)));
    assert_eq!(w.ledger, LedgerState::Read);
    let deployed = &w.services[0].deployed;
    let standing = |env: &str| {
        deployed
            .iter()
            .find(|d| d.environment == env)
            .map(|d| d.standing)
    };
    assert_eq!(standing("production"), Some("unchanged"));
    // `staging` has no record of this Worker at all.
    assert_eq!(standing("staging"), Some("notDeployed"));

    let moved = ledger_with(&format!(
        "[environments.production.workers.{WORKER}.contracts]\nplace = \"0000\"\n"
    ));
    let w = wire(&r, (LedgerState::Read, Some(&moved)));
    assert_eq!(w.services[0].deployed[0].standing, "changed");

    // A Worker live without this service in its record: not deployed there yet.
    let other = ledger_with(&format!(
        "[environments.production.workers.{WORKER}.contracts]\nother = \"{hash}\"\n"
    ));
    let w = wire(&r, (LedgerState::Read, Some(&other)));
    assert_eq!(w.services[0].deployed[0].standing, "notDeployed");

    // A push that recorded no contracts says nothing: no row for that environment.
    let silent = ledger_with("");
    let w = wire(&r, (LedgerState::Read, Some(&silent)));
    assert!(
        !w.services[0]
            .deployed
            .iter()
            .any(|d| d.environment == "production")
    );
}

/// An absent, an unreadable and a pre-structure ledger: no ledger gives no deployed standing and
/// says why; a ledger from before contract structures were recorded (#3112, #2485) has hashes
/// only, and is read by hash alone, never guessed at.
#[test]
fn an_absent_unreadable_or_pre_structure_ledger_is_reported_as_it_is() {
    let r = round("ledgerstates", ORDERS, Some(LOCK), "shop.catalog.Line");
    let hash = r.uses.services[0].hash.clone().unwrap();

    let w = wire(&r, (LedgerState::Absent, None));
    assert_eq!(w.ledger, LedgerState::Absent);
    assert!(w.services[0].deployed.is_empty());
    // The entries still come back.
    assert!(!w.events.is_empty());

    let w = wire(&r, (LedgerState::Read, Some("this is = not [ a ledger")));
    assert_eq!(w.ledger, LedgerState::Unreadable);
    assert!(w.services[0].deployed.is_empty());

    // Hashes with no `shapes` table: the standing is the hash's alone.
    let old = format!(
        "version = 1\n[environments.production.workers.{WORKER}]\ndeployed = true\n\
         [environments.production.workers.{WORKER}.contracts]\nplace = \"{hash}\"\n"
    );
    let w = wire(&r, (LedgerState::Read, Some(&old)));
    assert_eq!(w.services[0].deployed[0].standing, "unchanged");
}

/// A Worker group's member is found by the group's key, not its own dashed name: the ledger keys
/// the Worker a context deploys as (`ProvidedContracts::worker`), which for a member is the group.
#[test]
fn a_group_members_standing_is_looked_up_by_the_workers_key() {
    let uses = BoundaryUses {
        ty: "shop.catalog.Line".to_string(),
        events: Vec::new(),
        agents: Vec::new(),
        services: vec![ServiceUse {
            context: "shop.orders".to_string(),
            service: "place".to_string(),
            positions: vec!["return".to_string()],
            worker: "core".to_string(),
            hash: Some("aaaa".to_string()),
        }],
    };
    let ledger = "version = 1\n\
        [environments.production.workers.core]\ndeployed = true\n\
        [environments.production.workers.core.contracts]\nplace = \"aaaa\"\n\
        [environments.production.workers.shop-orders]\ndeployed = true\n\
        [environments.production.workers.shop-orders.contracts]\nplace = \"bbbb\"\n";
    let w = boundary_uses_request::to_wire(
        &uses,
        &ContractDiff::default(),
        (LedgerState::Read, Some(ledger)),
        Path::new("/p"),
        &bynk_check::index::ProjectIndex::default(),
        &HashMap::new(),
    );
    // `core` matches; the context's own dashed name (a Worker that no longer exists) is not looked at.
    assert_eq!(w.services[0].deployed.len(), 1);
    assert_eq!(w.services[0].deployed[0].standing, "unchanged");
}

/// The request's params: a document and either a position or, instead, a qualified type name.
#[test]
fn the_params_take_a_position_or_a_type_name() {
    let by_name: boundary_uses_request::BoundaryUsesParams = serde_json::from_value(
        serde_json::json!({"textDocument": {"uri": "file:///p/a.bynk"}, "type": "shop.orders.Order"}),
    )
    .expect("by name");
    assert_eq!(by_name.type_name.as_deref(), Some("shop.orders.Order"));
    assert!(by_name.position.is_none());
    let by_position: boundary_uses_request::BoundaryUsesParams = serde_json::from_value(
        serde_json::json!({"textDocument": {"uri": "file:///p/a.bynk"}, "position": {"line": 12, "character": 8}}),
    )
    .expect("by position");
    assert_eq!(
        by_position.position.map(|p| (p.line, p.character)),
        Some((12, 8))
    );
    assert!(by_position.type_name.is_none());
}

/// Analyse a project of `base`, `catalog` (which uses `base`) and an `orders` context, no lock.
fn commons_chain(
    test: &str,
    orders: &str,
) -> (
    HashMap<String, bynk_check::analysis::UnitTypeInfo>,
    HashMap<String, bynk_ide::ContextBoundaryInfo>,
    ContractDiff,
) {
    let root = setup(
        test,
        &[
            (
                "base.bynk",
                "commons shop.base\n\ntype Sku = { code: String }\n",
            ),
            (
                "catalog.bynk",
                "commons shop.catalog\n\nuses shop.base\n\ntype Line = { sku: Sku }\n",
            ),
            ("orders.bynk", orders),
        ],
    );
    let roots = bynk_ide::AnalysisRoots::SingleTree(root);
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    (diag.type_info, diag.boundary_info, diag.contract_diff)
}

const PLACE: &str = "service place {\n  on call(line: Line) -> Effect[Line] by Caller {\n    Effect.pure(line)\n  }\n}\n";

/// A type reached through a second commons (`Sku`, inside the `Line` of a commons the context
/// uses, which the context never names) is found: names inside an expanded declaration are read
/// in the unit that declared it.
#[test]
fn a_type_reached_through_a_second_commons_is_found() {
    let orders = format!("context shop.orders\n\nuses shop.catalog\n\n{PLACE}");
    let (types, boundary, diff) = commons_chain("transitive", &orders);
    let uses = |ty: &str| boundary_uses(ty, &types, &boundary, &diff).expect("declared");
    assert_eq!(
        sorted(uses("shop.catalog.Line").services[0].positions.clone()),
        strings(&["param:line", "return"])
    );
    assert_eq!(
        sorted(uses("shop.base.Sku").services[0].positions.clone()),
        strings(&["param:line.sku", "return.sku"])
    );
}

/// A context that reads the commons under an alias (`C.Line`) still has the type found. (The
/// contract walk does not expand a qualified spelling, so a type nested inside it is not reached
/// through it; the type itself is matched by what the checker resolved the alias to.)
#[test]
fn a_type_read_under_an_alias_is_found() {
    let orders = format!(
        "context shop.orders\n\nuses shop.catalog as C\n\n{}",
        PLACE.replace("Line", "C.Line")
    );
    let (types, boundary, diff) = commons_chain("aliased", &orders);
    let uses = boundary_uses("shop.catalog.Line", &types, &boundary, &diff).expect("declared");
    assert_eq!(
        sorted(uses.services[0].positions.clone()),
        strings(&["param:line", "return"])
    );
}

/// A service the round has no contract hash or Worker for was never compared with anything, so it
/// has no deployed standing, rather than one that was never checked.
#[test]
fn a_service_with_no_hash_or_worker_has_no_deployed_standing() {
    let ledger = "version = 1\n[environments.production.workers.core]\ndeployed = true\n\
                  [environments.production.workers.core.contracts]\nplace = \"aaaa\"\n";
    for (worker, hash) in [("core", None), ("", Some("aaaa"))] {
        let uses = BoundaryUses {
            ty: "shop.catalog.Line".to_string(),
            events: Vec::new(),
            agents: Vec::new(),
            services: vec![ServiceUse {
                context: "shop.orders".to_string(),
                service: "place".to_string(),
                positions: vec!["return".to_string()],
                worker: worker.to_string(),
                hash: hash.map(str::to_string),
            }],
        };
        let w = boundary_uses_request::to_wire(
            &uses,
            &ContractDiff::default(),
            (LedgerState::Read, Some(ledger)),
            Path::new("/p"),
            &bynk_check::index::ProjectIndex::default(),
            &HashMap::new(),
        );
        assert!(w.services[0].deployed.is_empty(), "{worker:?} {hash:?}");
    }
}
