use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bynk_ide::ProjectDiagnostics;

fn setup_project(test_name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "bynk-lsp-type-model-fixture-{test_name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).expect("create test root");
    for (rel, contents) in files {
        let p = root.join("src").join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(&p, contents).expect("write file");
    }
    root.join("src")
}

fn diagnose(root: &Path) -> ProjectDiagnostics {
    let sources = bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(
        root.to_path_buf(),
    ));
    bynk_ide::diagnose_project(root, &sources)
}

fn snapshots(diag: &ProjectDiagnostics) -> HashMap<PathBuf, String> {
    diag.files
        .iter()
        .map(|file| (file.source_path.clone(), file.text.clone()))
        .collect()
}

#[test]
fn project_type_model_covers_generics_recursion_cross_unit_store_and_lock() {
    let root = setup_project(
        "domain",
        &[
            (
                "catalog.bynk",
                "commons shop.catalog\n\ntype Line = { sku: String }\n",
            ),
            (
                "orders.bynk",
                r#"context shop.orders

uses shop.catalog

type OrderId = String
type Age = Int where Positive
type Box[T] = { value: T }
type State = | Placed(line: Line) | Cancelled
type Token = opaque String
type Order = {
  id: OrderId,
  lines: List[Line],
  next: Option[Order],
  box: Box[Line],
}

event CartChanged = { order: Order }

agent Cart {
  key id: String
  store order: Cell[Order]

  on call ping() -> Effect[Int] { 1 }
}
"#,
            ),
        ],
    );
    let diag = diagnose(&root);
    let snaps = snapshots(&diag);
    let mut diff = diag.contract_diff.clone();
    diff.locked_events
        .insert("shop.orders.CartChanged".to_string());
    let model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &snaps,
        &diag.type_info,
        &diag.boundary_info,
        &diff,
    );

    let order = model
        .types
        .iter()
        .find(|ty| ty.id == "shop.orders.Order")
        .expect("Order type");
    assert_eq!(order.kind, "record");
    assert!(!order.event);
    assert!(
        order
            .fields
            .iter()
            .any(|field| field.name == "lines" && field.type_text == "List[Line]")
    );
    assert!(order.references.contains(&"shop.orders.Order".to_string()));
    assert!(
        order
            .references
            .contains(&"shop.orders.OrderId".to_string())
    );
    assert!(order.references.contains(&"shop.catalog.Line".to_string()));
    assert!(order.references.contains(&"shop.orders.Box".to_string()));

    let age = model
        .types
        .iter()
        .find(|ty| ty.id == "shop.orders.Age")
        .expect("Age type");
    assert_eq!(age.kind, "refined");

    let alias = model
        .types
        .iter()
        .find(|ty| ty.id == "shop.orders.OrderId")
        .expect("alias type");
    assert_eq!(alias.kind, "alias");

    let state = model
        .types
        .iter()
        .find(|ty| ty.id == "shop.orders.State")
        .expect("sum type");
    assert_eq!(state.kind, "sum");
    assert!(
        state
            .variants
            .iter()
            .any(|variant| variant.name == "Placed")
    );

    let token = model
        .types
        .iter()
        .find(|ty| ty.id == "shop.orders.Token")
        .expect("opaque type");
    assert_eq!(token.kind, "opaque");

    let cart = model
        .types
        .iter()
        .find(|ty| ty.id == "shop.orders.Order")
        .expect("stored Order type");
    assert_eq!(
        cart.boundary.store,
        vec!["shop.orders.Cart.order".to_string()]
    );

    let event = model
        .types
        .iter()
        .find(|ty| ty.id == "shop.orders.CartChanged")
        .expect("event type");
    assert_eq!(event.kind, "record");
    assert!(event.event);
    assert_eq!(event.boundary.locked, Some("event"));
    assert!(event.boundary.wire);

    assert_eq!(
        model.units,
        vec!["shop.catalog".to_string(), "shop.orders".to_string()]
    );
}

/// The `bynk.schema.lock` `bynk build` writes for the two units of
/// [`LOCKED_UNITS`], so the lock's membership reaches the model the way it does in the editor: the
/// LSP pre-reads the file and hands it to the analysis.
const REAL_LOCK: &str = r#"version = 2

[events."shop.orders.CartChanged"]
schema = 1

[[events."shop.orders.CartChanged".fields]]
name = "order"
type = "Order"
default = false

[[events."shop.orders.CartChanged".fields.paths]]
path = "order"
type = "{}"

[[events."shop.orders.CartChanged".fields.paths]]
path = "order.id"
type = "String"

[[events."shop.orders.CartChanged".fields.paths]]
path = "order.line"
type = "{}"

[[events."shop.orders.CartChanged".fields.paths]]
path = "order.line.sku"
type = "String"

[agents."shop.orders.Cart"]
version = 1
floor = 1

[[agents."shop.orders.Cart".shapes]]
version = 1
additive = false

[[agents."shop.orders.Cart".shapes.fields]]
name = "draft"
kind = "Cell"
type = "{n: Int}"
refinement = "{n: Int}"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "draft"
type = "{}"

[[agents."shop.orders.Cart".shapes.fields.paths]]
path = "draft.n"
type = "Int"
"#;

const LOCKED_UNITS: [(&str, &str); 3] = [
    (
        "lonely.bynk",
        "commons shop.lonely\n\ntype Orphan = { n: Int }\n",
    ),
    (
        "catalog.bynk",
        "commons shop.catalog\n\ntype Line = { sku: String }\n",
    ),
    (
        "orders.bynk",
        r#"context shop.orders

uses shop.catalog

type Age = Int where Positive
type Note = String where MaxLength(10)
type Order = { id: String, line: Line }
type Draft = { n: Int }
type Unused = { n: Int }

event CartChanged = { order: Order }

agent Cart {
  key id: String
  store draft: Cell[Draft]

  on call ping() -> Effect[Int] { 1 }
}
"#,
    ),
];

fn type_of<'a>(
    model: &'a bynk_ide::types::TypeModel,
    id: &str,
) -> &'a bynk_ide::types::DeclaredType {
    model
        .types
        .iter()
        .find(|ty| ty.id == id)
        .unwrap_or_else(|| panic!("type {id} in the model"))
}

fn model_under_lock(
    test_name: &str,
    lock: Option<&str>,
) -> (
    bynk_ide::types::TypeModel,
    HashMap<PathBuf, String>,
    PathBuf,
) {
    let root = setup_project(test_name, &LOCKED_UNITS);
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let schema_lock = bynk_ide::SchemaLock::On {
        existing: lock.map(str::to_string),
    };
    let diag = bynk_ide::diagnose_project_with(
        &bynk_ide::AnalysisRoots::SingleTree(root.clone()),
        &sources,
        &schema_lock,
    );
    let snaps = snapshots(&diag);
    let model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &snaps,
        &diag.type_info,
        &diag.boundary_info,
        &diag.contract_diff,
    );
    (model, snaps, root)
}

/// #3785: lock membership comes from a real `bynk.schema.lock` handed to the analysis, not from a
/// table built by hand, and the flags are transitive: a type nested in a locked event's payload
/// (`Order`, and `Line` in it) is `locked: "event"`, an agent's stored type is `locked: "agent"`
/// and lists the field it is stored in, and with no lock at all nothing is locked.
#[test]
fn lock_membership_comes_from_a_real_schema_lock_and_reaches_nested_types() {
    let (model, _, _) = model_under_lock("locked", Some(REAL_LOCK));
    for id in [
        "shop.orders.CartChanged",
        "shop.orders.Order",
        "shop.catalog.Line",
    ] {
        assert_eq!(type_of(&model, id).boundary.locked, Some("event"), "{id}");
    }
    let draft = type_of(&model, "shop.orders.Draft");
    assert_eq!(draft.boundary.locked, Some("agent"));
    assert_eq!(
        draft.boundary.store,
        vec!["shop.orders.Cart.draft".to_string()]
    );
    assert!(
        type_of(&model, "shop.orders.Order")
            .boundary
            .store
            .is_empty()
    );
    assert_eq!(type_of(&model, "shop.orders.Unused").boundary.locked, None);

    let (unlocked, _, _) = model_under_lock("unlocked", None);
    for id in [
        "shop.orders.CartChanged",
        "shop.orders.Order",
        "shop.orders.Draft",
    ] {
        assert_eq!(type_of(&unlocked, id).boundary.locked, None, "{id}");
    }
}

/// #3785: a refined type reports its base and its predicates, and a commons type no context uses is
/// not on the wire.
#[test]
fn a_refined_type_reports_its_base_and_predicates_and_an_unused_commons_type_is_not_on_the_wire() {
    let (model, _, _) = model_under_lock("refined", Some(REAL_LOCK));
    let age = type_of(&model, "shop.orders.Age");
    assert_eq!(age.kind, "refined");
    let info = age
        .refines
        .as_ref()
        .expect("a refined type carries its base");
    assert_eq!(info.base, "Int");
    assert_eq!(info.predicates, vec!["Positive".to_string()]);

    let note = type_of(&model, "shop.orders.Note");
    let info = note
        .refines
        .as_ref()
        .expect("a refined type carries its base");
    assert_eq!(info.base, "String");
    assert_eq!(info.predicates, vec!["MaxLength(10)".to_string()]);

    assert!(type_of(&model, "shop.orders.CartChanged").boundary.wire);
    // A commons no context `uses` is on no contract.
    assert!(!type_of(&model, "shop.lonely.Orphan").boundary.wire);
}

/// The text's `(line, character)` is a real position: the line exists and the character is within it.
fn in_text(text: &str, pos: tower_lsp::lsp_types::Position) -> bool {
    let lines: Vec<&str> = text.split('\n').collect();
    let Some(line) = lines.get(pos.line as usize) else {
        return false;
    };
    (pos.character as usize) <= line.encode_utf16().count()
}

/// #3785: the wire form (`bynk/typeModel`'s result, serialised) gives every type a `loc` and an
/// `extent` that lie in the text of the file their URI names, the `loc` inside the `extent`, so
/// click-to-code never lands on a bogus location.
#[test]
fn the_wire_form_locates_each_declaration_inside_its_own_file() {
    let (model, snaps, root) = model_under_lock("wire", Some(REAL_LOCK));
    let wire = bynk_lsp::type_model_request::to_wire(&model, &root, &snaps);
    // Nothing is dropped for want of a location.
    assert_eq!(wire.types.len(), model.types.len());
    assert!(!wire.types.is_empty());
    let json = serde_json::to_value(&wire).expect("serialise");
    for ty in json["types"].as_array().expect("types") {
        let id = ty["id"].as_str().expect("id");
        let path = |loc: &str| -> PathBuf {
            let uri = tower_lsp::lsp_types::Url::parse(
                ty[loc]["uri"].as_str().expect("a location has a uri"),
            )
            .expect("a url");
            uri.to_file_path().expect("a file url")
        };
        for which in ["loc", "extent"] {
            let file = path(which);
            let text = snaps
                .iter()
                .find(|(rel, _)| root.join(rel) == file)
                .map(|(_, text)| text)
                .unwrap_or_else(|| panic!("{id}: {which} names a file of the project"));
            let range: tower_lsp::lsp_types::Range =
                serde_json::from_value(ty[which]["range"].clone()).expect("a range");
            assert!(
                in_text(text, range.start),
                "{id}: {which} starts in the file"
            );
            assert!(in_text(text, range.end), "{id}: {which} ends in the file");
            assert!(
                (range.start.line, range.start.character) < (range.end.line, range.end.character),
                "{id}: {which} is not empty"
            );
        }
        let (loc, extent): (tower_lsp::lsp_types::Range, tower_lsp::lsp_types::Range) = (
            serde_json::from_value(ty["loc"]["range"].clone()).expect("a range"),
            serde_json::from_value(ty["extent"]["range"].clone()).expect("a range"),
        );
        assert!(
            (extent.start.line, extent.start.character) <= (loc.start.line, loc.start.character)
                && (loc.end.line, loc.end.character) <= (extent.end.line, extent.end.character),
            "{id}: the name lies inside the declaration"
        );
        assert_eq!(path("loc"), path("extent"), "{id}: both in one file");
    }
    let order = json["types"]
        .as_array()
        .expect("types")
        .iter()
        .find(|ty| ty["id"] == "shop.orders.Order")
        .expect("Order");
    assert_eq!(order["kind"], "record");
    assert!(order.get("event").is_none());
    assert!(
        order["loc"]["uri"]
            .as_str()
            .is_some_and(|u| u.ends_with("orders.bynk"))
    );
    // `Order` is the 7th line (0-based 6) of `orders.bynk`.
    assert_eq!(order["loc"]["range"]["start"]["line"], 6);
    let event = json["types"]
        .as_array()
        .expect("types")
        .iter()
        .find(|ty| ty["id"] == "shop.orders.CartChanged")
        .expect("CartChanged event");
    assert_eq!(event["kind"], "record");
    assert_eq!(event["event"], true);
}

/// A context whose handlers put `Order` on the wire; `Line` is nested inside it, and `Note` only
/// in `Unreached`, which no handler or event reaches. `Page[T]` is generic, with a type named `T`
/// declared in the project too, which its parameter must not resolve to.
const WIRE_UNITS: [(&str, &str); 4] = [
    (
        "billing.bynk",
        "commons shop.billing\n\nuses shop.catalog { Status as Stat }\n\ntype Invoice = { status: Stat }\n",
    ),
    ("t.bynk", "commons shop.t\n\ntype T = { stray: Int }\n"),
    (
        "catalog.bynk",
        "commons shop.catalog\n\ntype Line = { sku: String }\ntype Status = | Open | Shut\n",
    ),
    (
        "orders.bynk",
        r#"context shop.orders

uses shop.catalog as Cat
uses shop.t

type Order = { id: String, line: Cat.Line }
type Page[T] = { items: List[T], next: Option[Page[T]] }
type Unreached = { line: Cat.Line, note: String }

service api from http {
  on GET("/order") () -> Effect[HttpResult[Order]] by Visitor {
    Ok(Order { id: "a", line: Cat.Line { sku: "s" } })
  }
}
"#,
    ),
];

/// #3785: `wire` is "reaches a wire contract": what a handler's signature mentions and everything
/// nested in it (`Line` inside `Order`), not every type in the context's table.
#[test]
fn wire_is_what_a_handler_reaches_and_what_is_nested_in_it() {
    let root = setup_project("wire-reach", &WIRE_UNITS);
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let diag = bynk_ide::diagnose_project(&root, &sources);
    let model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &snapshots(&diag),
        &diag.type_info,
        &diag.boundary_info,
        &diag.contract_diff,
    );
    assert!(type_of(&model, "shop.orders.Order").boundary.wire);
    assert!(
        type_of(&model, "shop.catalog.Line").boundary.wire,
        "Line is nested in the wire-reached Order"
    );
    assert!(!type_of(&model, "shop.orders.Unreached").boundary.wire);
    assert!(!type_of(&model, "shop.catalog.Status").boundary.wire);
}

/// #3785: references resolve through the checker's own scope: an alias (`Cat.Line`) resolves to
/// the declaring type, and a generic parameter is no reference, even where the project declares a
/// type of the same name.
#[test]
fn references_resolve_aliases_and_leave_out_generic_parameters() {
    let root = setup_project("references", &WIRE_UNITS);
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let diag = bynk_ide::diagnose_project(&root, &sources);
    let model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &snapshots(&diag),
        &diag.type_info,
        &diag.boundary_info,
        &diag.contract_diff,
    );
    assert_eq!(
        type_of(&model, "shop.orders.Order").references,
        vec!["shop.catalog.Line".to_string()]
    );
    let page = type_of(&model, "shop.orders.Page");
    assert!(
        !page
            .references
            .iter()
            .any(|r| r == "T" || r.ends_with(".T")),
        "a type parameter is not a reference: {:?}",
        page.references
    );
    assert_eq!(page.references, vec!["shop.orders.Page".to_string()]);
    // A renamed import (`Status as Stat`) resolves to the type it renames.
    assert_eq!(
        type_of(&model, "shop.billing.Invoice").references,
        vec!["shop.catalog.Status".to_string()]
    );
}
