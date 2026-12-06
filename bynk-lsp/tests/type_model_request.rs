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

fn slice_range(text: &str, range: tower_lsp::lsp_types::Range) -> &str {
    let offset = |pos: tower_lsp::lsp_types::Position| -> usize {
        let mut line_start = 0usize;
        for (idx, line) in text.split('\n').enumerate() {
            if idx == pos.line as usize {
                let mut utf16 = 0u32;
                for (byte_idx, ch) in line.char_indices() {
                    if utf16 == pos.character {
                        return line_start + byte_idx;
                    }
                    utf16 += ch.len_utf16() as u32;
                }
                return line_start + line.len();
            }
            line_start += line.len() + 1;
        }
        text.len()
    };
    &text[offset(range.start)..offset(range.end)]
}

/// #5037 & #5044: per-field targets carry multiplicity and generic `argOf` relationships,
/// aliases/renames resolve through scope, type parameters are excluded from targets and listed
/// in declaration order with their bounds in `typeParams`.
#[test]
fn field_targets_multiplicity_and_generic_type_params() {
    let root = setup_project(
        "targets-generics",
        &[
            (
                "catalog.bynk",
                r#"commons shop.catalog

type Line = { sku: String }
type Tag = String
type Status = | Open | Shut
"#,
            ),
            (
                "orders.bynk",
                r#"context shop.orders

uses shop.catalog as Cat
uses shop.catalog { Status as Stat }

type OrderId = String
type Box[T] = { value: T }
type Keyed[K: Eq, V] = { key: K, val: V }
type Lines = List[Cat.Line] where MaxLength(100)
type Order = {
  id: OrderId,
  lines: List[Cat.Line],
  namedLines: Lines,
  next: Option[Order],
  tags: Set[Cat.Tag],
  byId: Map[OrderId, Cat.Line],
  listOfMaps: List[Map[OrderId, Cat.Line]],
  nestedMap: Map[OrderId, Map[Cat.Tag, Cat.Line]],
  mapOfLists: Map[OrderId, List[Cat.Line]],
  listOfOptions: List[Option[Cat.Line]],
  box: Box[Cat.Line],
  boxes: List[Box[Cat.Line]],
  boxOfMany: Box[List[Cat.Line]],
  status: Stat,
  note: String,
}
type EventKind =
  | Placed(line: Cat.Line, extras: List[Cat.Line])
  | Cancelled
"#,
            ),
        ],
    );
    let diag = diagnose(&root);
    let snaps = snapshots(&diag);
    let model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &snaps,
        &diag.type_info,
        &diag.boundary_info,
        &diag.contract_diff,
    );
    let wire = bynk_lsp::type_model_request::to_wire(&model, &root, &snaps);
    let json = serde_json::to_value(&wire).expect("serialise");

    // #5044: typeParams in declaration order with bounds; empty for non-generic types.
    let keyed = type_of(&model, "shop.orders.Keyed");
    assert_eq!(
        keyed.type_params,
        vec![
            bynk_ide::types::TypeParamInfo {
                name: "K".to_string(),
                bounds: vec!["Eq".to_string()],
            },
            bynk_ide::types::TypeParamInfo {
                name: "V".to_string(),
                bounds: vec![],
            },
        ]
    );
    let order = type_of(&model, "shop.orders.Order");
    assert!(order.type_params.is_empty());

    let keyed_json = json["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "shop.orders.Keyed")
        .unwrap();
    assert_eq!(
        keyed_json["typeParams"],
        serde_json::json!([
            { "name": "K", "bounds": ["Eq"] },
            { "name": "V", "bounds": [] }
        ])
    );
    let order_json = json["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "shop.orders.Order")
        .unwrap();
    assert_eq!(order_json["typeParams"], serde_json::json!([]));

    // #5037: per-field targets & multiplicity on record fields.
    let targets_of = |field_name: &str| {
        order_json["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == field_name)
            .unwrap()["targets"]
            .clone()
    };
    assert_eq!(
        targets_of("id"),
        serde_json::json!([{ "id": "shop.orders.OrderId", "multiplicity": "one" }])
    );
    assert_eq!(
        targets_of("lines"),
        serde_json::json!([{ "id": "shop.catalog.Line", "multiplicity": "many" }])
    );
    assert_eq!(
        targets_of("namedLines"),
        serde_json::json!([{ "id": "shop.orders.Lines", "multiplicity": "one" }])
    );
    assert_eq!(
        targets_of("next"),
        serde_json::json!([{ "id": "shop.orders.Order", "multiplicity": "option" }])
    );
    assert_eq!(
        targets_of("tags"),
        serde_json::json!([{ "id": "shop.catalog.Tag", "multiplicity": "set" }])
    );
    assert_eq!(
        targets_of("byId"),
        serde_json::json!([
            { "id": "shop.orders.OrderId", "multiplicity": "mapKey" },
            { "id": "shop.catalog.Line", "multiplicity": "mapValue" }
        ])
    );
    assert_eq!(
        targets_of("listOfMaps"),
        serde_json::json!([
            { "id": "shop.orders.OrderId", "multiplicity": "mapKey" },
            { "id": "shop.catalog.Line", "multiplicity": "mapValue" }
        ])
    );
    assert_eq!(
        targets_of("nestedMap"),
        serde_json::json!([
            { "id": "shop.orders.OrderId", "multiplicity": "mapKey" },
            { "id": "shop.catalog.Tag", "multiplicity": "mapKey" },
            { "id": "shop.catalog.Line", "multiplicity": "mapValue" }
        ])
    );
    assert_eq!(
        targets_of("mapOfLists"),
        serde_json::json!([
            { "id": "shop.orders.OrderId", "multiplicity": "mapKey" },
            { "id": "shop.catalog.Line", "multiplicity": "mapValue" }
        ])
    );
    assert_eq!(
        targets_of("listOfOptions"),
        serde_json::json!([
            { "id": "shop.catalog.Line", "multiplicity": "many" }
        ])
    );
    assert_eq!(
        targets_of("box"),
        serde_json::json!([
            { "id": "shop.orders.Box", "multiplicity": "one" },
            { "id": "shop.catalog.Line", "multiplicity": "one", "argOf": "shop.orders.Box" }
        ])
    );
    assert_eq!(
        targets_of("boxes"),
        serde_json::json!([
            { "id": "shop.orders.Box", "multiplicity": "many" },
            { "id": "shop.catalog.Line", "multiplicity": "one", "argOf": "shop.orders.Box" }
        ])
    );
    assert_eq!(
        targets_of("boxOfMany"),
        serde_json::json!([
            { "id": "shop.orders.Box", "multiplicity": "one" },
            { "id": "shop.catalog.Line", "multiplicity": "many", "argOf": "shop.orders.Box" }
        ])
    );
    assert_eq!(
        targets_of("status"),
        serde_json::json!([{ "id": "shop.catalog.Status", "multiplicity": "one" }])
    );
    assert_eq!(targets_of("note"), serde_json::json!([]));

    // Type parameter fields have no targets.
    let box_json = json["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "shop.orders.Box")
        .unwrap();
    assert_eq!(box_json["fields"][0]["targets"], serde_json::json!([]));

    // Variant payload fields carry targets too.
    let event_kind = json["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "shop.orders.EventKind")
        .unwrap();
    let placed = event_kind["variants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "Placed")
        .unwrap();
    assert_eq!(
        placed["fields"][0]["targets"],
        serde_json::json!([{ "id": "shop.catalog.Line", "multiplicity": "one" }])
    );
    assert_eq!(
        placed["fields"][1]["targets"],
        serde_json::json!([{ "id": "shop.catalog.Line", "multiplicity": "many" }])
    );
}

/// #5039, #5040, #5042: unit kinds (`commons`/`context`/`adapter`), one entry per refinement
/// predicate + inline field `where`, and exact `loc` ranges on fields, variants and payloads.
#[test]
fn unit_kinds_split_refinements_and_member_source_ranges() {
    let root = setup_project(
        "kinds-refinements-locs",
        &[
            (
                "catalog.bynk",
                r#"commons shop.catalog

type Slug = String where MinLength(3) && MaxLength(20)
type Line = {
  sku: String where MinLength(1) && MaxLength(32),
  qty: Int,
}
"#,
            ),
            (
                "orders.bynk",
                r#"context shop.orders

uses shop.catalog

type State =
  | Placed(line: Line, note: String)
  | Cancelled
"#,
            ),
            (
                "adapter.bynk",
                r#"adapter shop.widgets

binding "./widgets.binding.ts"

exports transparent { Widget }

type Widget = enum { Big, Small }
"#,
            ),
        ],
    );
    let diag = diagnose(&root);
    let snaps = snapshots(&diag);
    let model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &snaps,
        &diag.type_info,
        &diag.boundary_info,
        &diag.contract_diff,
    );
    let wire = bynk_lsp::type_model_request::to_wire(&model, &root, &snaps);
    let json = serde_json::to_value(&wire).expect("serialise");

    // #5039: unitKinds covers commons, context and adapter while keeping `units` intact.
    assert_eq!(
        json["unitKinds"],
        serde_json::json!({
            "shop.catalog": "commons",
            "shop.orders": "context",
            "shop.widgets": "adapter",
        })
    );
    assert_eq!(
        wire.units,
        vec![
            "shop.catalog".to_string(),
            "shop.orders".to_string(),
            "shop.widgets".to_string(),
        ]
    );

    // #5040: predicates are split one per entry on both refined types and record fields.
    let slug = type_of(&model, "shop.catalog.Slug");
    assert_eq!(
        slug.refines.as_ref().unwrap().predicates,
        vec!["MinLength(3)".to_string(), "MaxLength(20)".to_string()]
    );
    let line_json = json["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "shop.catalog.Line")
        .unwrap();
    let sku_json = &line_json["fields"][0];
    let qty_json = &line_json["fields"][1];
    assert_eq!(
        sku_json["where"],
        serde_json::json!(["MinLength(1)", "MaxLength(32)"])
    );
    assert!(
        qty_json.get("where").is_none(),
        "unrefined fields omit `where`: {qty_json}"
    );

    // #5042: every field, variant and variant payload field has a `loc` range inside its type's
    // `extent` that slices the exact identifier in the file.
    for ty in json["types"].as_array().unwrap() {
        let uri = tower_lsp::lsp_types::Url::parse(ty["loc"]["uri"].as_str().unwrap()).unwrap();
        let file = uri.to_file_path().unwrap();
        let text = snaps
            .iter()
            .find(|(rel, _)| root.join(rel) == file)
            .map(|(_, t)| t.as_str())
            .unwrap();
        let extent: tower_lsp::lsp_types::Range =
            serde_json::from_value(ty["extent"]["range"].clone()).unwrap();
        let check_member = |name: &str, range_val: &serde_json::Value| {
            let range: tower_lsp::lsp_types::Range =
                serde_json::from_value(range_val.clone()).unwrap();
            assert!(
                (extent.start.line, extent.start.character)
                    <= (range.start.line, range.start.character)
                    && (range.end.line, range.end.character)
                        <= (extent.end.line, extent.end.character),
                "{name} loc {range:?} lies outside extent {extent:?}"
            );
            assert_eq!(slice_range(text, range), name);
        };
        for field in ty["fields"].as_array().unwrap() {
            check_member(field["name"].as_str().unwrap(), &field["loc"]);
        }
        for variant in ty["variants"].as_array().unwrap() {
            check_member(variant["name"].as_str().unwrap(), &variant["loc"]);
            for field in variant["fields"].as_array().unwrap() {
                check_member(field["name"].as_str().unwrap(), &field["loc"]);
            }
        }
    }
}

/// #5041: boundary provenance reports the service handlers and events putting a type on the wire
/// (`wireRoots`) and the locked events and agents pinning it (`lockedBy`).
#[test]
fn boundary_provenance_reports_wire_roots_and_locked_by() {
    let root = setup_project(
        "boundary-provenance",
        &[
            (
                "catalog.bynk",
                "commons shop.catalog\n\ntype Line = { sku: String }\n",
            ),
            (
                "orders.bynk",
                r#"context shop.orders

uses shop.catalog

type Order = { id: String, line: Line }
type Draft = { n: Int }
type Unreached = { n: Int }

event CartChanged = { order: Order }

agent Cart {
  key id: String
  store order: Cell[Order]
  store draft: Cell[Draft]

  on call ping() -> Effect[Int] { 1 }
}

service api from http {
  on GET("/order") () -> Effect[HttpResult[Order]] by Visitor {
    Ok(Order { id: "a", line: Line { sku: "s" } })
  }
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
    diff.locked_agents.insert("shop.orders.Cart".to_string());

    let model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &snaps,
        &diag.type_info,
        &diag.boundary_info,
        &diff,
    );
    let wire = bynk_lsp::type_model_request::to_wire(&model, &root, &snaps);
    let json = serde_json::to_value(&wire).expect("serialise");

    let boundary_of = |id: &str| {
        json["types"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == id)
            .unwrap()["boundary"]
            .clone()
    };

    // Line is reached through Order by both CartChanged and GET /order, and locked by both
    // CartChanged (event) and Cart (agent).
    let line_boundary = boundary_of("shop.catalog.Line");
    assert_eq!(line_boundary["wire"], true);
    let wire_roots = line_boundary["wireRoots"].as_array().unwrap();
    assert_eq!(wire_roots.len(), 2, "{wire_roots:?}");
    assert_eq!(
        wire_roots[0],
        serde_json::json!({ "kind": "event", "event": "shop.orders.CartChanged" })
    );
    assert_eq!(wire_roots[1]["kind"], "handler");
    assert_eq!(wire_roots[1]["context"], "shop.orders");
    assert_eq!(wire_roots[1]["service"], "api");
    assert_eq!(wire_roots[1]["handler"], "GET /order");
    assert!(
        wire_roots[1]["loc"]["uri"]
            .as_str()
            .is_some_and(|u| u.ends_with("orders.bynk")),
        "handler root includes its source location: {}",
        wire_roots[1]
    );

    assert_eq!(line_boundary["locked"], "event");
    assert_eq!(
        line_boundary["lockedBy"],
        serde_json::json!([
            { "kind": "event", "id": "shop.orders.CartChanged" },
            { "kind": "agent", "id": "shop.orders.Cart" }
        ])
    );

    // Draft is only stored in locked agent Cart, not on the wire.
    let draft_boundary = boundary_of("shop.orders.Draft");
    assert_eq!(draft_boundary["wire"], false);
    assert!(draft_boundary.get("wireRoots").is_none());
    assert_eq!(draft_boundary["locked"], "agent");
    assert_eq!(
        draft_boundary["lockedBy"],
        serde_json::json!([{ "kind": "agent", "id": "shop.orders.Cart" }])
    );

    // Unreached has no wireRoots or lockedBy.
    let unreached_boundary = boundary_of("shop.orders.Unreached");
    assert_eq!(unreached_boundary["wire"], false);
    assert!(unreached_boundary.get("wireRoots").is_none());
    assert!(unreached_boundary.get("lockedBy").is_none());
}

/// #5043: refined-collection element types flow into `references` and boundary closures,
/// external package and unresolved names are kept apart from project ids in `external`, and
/// dropped types are reported in `omitted`.
#[test]
fn refined_collection_refs_external_names_and_omitted_types() {
    let ws = std::env::temp_dir().join(format!("bynk-lsp-type-model-5043-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ws);
    let write = |rel: &str, contents: &str| {
        let p = ws.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, contents).unwrap();
    };
    write(
        "packages/money/bynk.toml",
        "[package]\nname = \"acme/money\"\nexports = [\"currency\"]\n",
    );
    write(
        "packages/money/src/currency.bynk",
        "commons currency\n\ntype Money = { cents: Int }\n",
    );
    write(
        "shop/bynk.toml",
        "[project]\nname = \"shop\"\n\n[dependencies]\nmoney = { package = \"acme/money\", path = \"../packages/money\" }\n",
    );
    write(
        "shop/src/catalog.bynk",
        "commons shop.catalog\n\ntype Line = { sku: String }\n",
    );
    write(
        "shop/src/orders.bynk",
        r#"context shop.orders

uses shop.catalog
uses money.currency
consumes bynk { SseEvent }

type Lines = List[Line] where MaxLength(100)
type Priced = { total: Money, ev: SseEvent, bad: Oops }

agent Cart {
  key id: String
  store lines: Cell[Lines]

  on call ping() -> Effect[Int] { 1 }
}
"#,
    );

    let root = ws.join("shop");
    let roots = bynk_ide::AnalysisRoots::Project(root.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let snaps = snapshots(&diag);
    let mut diff = diag.contract_diff.clone();
    diff.locked_agents.insert("shop.orders.Cart".to_string());

    let model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &snaps,
        &diag.type_info,
        &diag.boundary_info,
        &diff,
    );

    // Dependency package unit is not emitted as one of the project's units or omitted types.
    assert_eq!(
        model.units,
        vec!["shop.catalog".to_string(), "shop.orders".to_string()]
    );
    assert!(model.omitted.is_empty(), "{:?}", model.omitted);

    // Refined collection carries its element type in references, targets, and boundary closures.
    let lines = type_of(&model, "shop.orders.Lines");
    assert_eq!(lines.references, vec!["shop.catalog.Line".to_string()]);
    assert_eq!(
        lines.refines.as_ref().unwrap().targets,
        vec![bynk_ide::types::TypeTarget {
            id: "shop.catalog.Line".to_string(),
            multiplicity: "many",
            arg_of: None,
        }]
    );
    let line = type_of(&model, "shop.catalog.Line");
    assert_eq!(
        line.boundary.store,
        vec!["shop.orders.Cart.lines".to_string()]
    );
    assert_eq!(line.boundary.locked, Some("agent"));
    assert_eq!(
        line.boundary.locked_by,
        vec![bynk_ide::types::LockedRoot::Agent {
            id: "shop.orders.Cart".to_string(),
        }]
    );

    // Package type and unresolved name are kept apart in `external`, not mixed into `references`.
    let wire = bynk_lsp::type_model_request::to_wire(&model, &root, &snaps);
    let json = serde_json::to_value(&wire).expect("serialise");
    let priced = json["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "shop.orders.Priced")
        .unwrap();
    assert_eq!(priced["references"], serde_json::json!([]));
    assert_eq!(
        priced["external"],
        serde_json::json!([
            { "name": "Money", "package": "acme/money", "unit": "currency" },
            { "name": "Oops", "unresolved": true },
            { "name": "SseEvent", "package": "bynk", "unit": "bynk" }
        ])
    );

    // Dropped types are reported in `omitted` both from `type_model` (missing snapshot) and from
    // `to_wire` (unmappable location).
    let partial_snaps: HashMap<PathBuf, String> = snaps
        .iter()
        .filter(|(p, _)| !p.ends_with("catalog.bynk"))
        .map(|(p, s)| (p.clone(), s.clone()))
        .collect();
    let partial_model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &partial_snaps,
        &diag.type_info,
        &diag.boundary_info,
        &diff,
    );
    assert_eq!(
        partial_model.omitted,
        vec![bynk_ide::types::OmittedType {
            id: "shop.catalog.Line".to_string(),
            reason: "missing_location",
        }]
    );

    let wire_dropped = bynk_lsp::type_model_request::to_wire(&model, &root, &partial_snaps);
    let dropped_json = serde_json::to_value(&wire_dropped).expect("serialise");
    assert_eq!(
        dropped_json["omitted"],
        serde_json::json!([{ "id": "shop.catalog.Line", "reason": "unmapped_location" }])
    );
}

/// Strips the project's own `file://` prefix from every `uri`, so the language server's answer
/// reads like the wasm module's, whose `uri` is the file's key.
fn with_keyed_uris(value: &mut serde_json::Value, prefix: &str) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                match inner {
                    serde_json::Value::String(uri) if key == "uri" => {
                        *uri = uri.strip_prefix(prefix).unwrap_or(uri).to_string();
                    }
                    _ => with_keyed_uris(inner, prefix),
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                with_keyed_uris(item, prefix);
            }
        }
        _ => {}
    }
}

/// A project laid out on disk at `files`' project-relative paths (a `bynk.toml` among them when it
/// has one), and the same project in memory, as the wasm module takes it.
fn on_disk_and_in_memory(
    test_name: &str,
    files: &[(&str, &str)],
    lock: Option<&str>,
) -> (PathBuf, HashMap<PathBuf, String>) {
    let root = std::env::temp_dir().join(format!(
        "bynk-lsp-type-model-parity-{test_name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let mut in_memory = HashMap::new();
    for (rel, text) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create dir");
        std::fs::write(&path, text).expect("write file");
        in_memory.insert(PathBuf::from(rel), (*text).to_string());
    }
    if let Some(lock) = lock {
        in_memory.insert(PathBuf::from("bynk.schema.lock"), lock.to_string());
    }
    (root, in_memory)
}

/// #5088: `bynk-wasm`'s export answers with what `bynk/typeModel` does for the same project: the
/// language server's analysis round over the project on disk, against the wasm module's over the
/// same files in memory. Returns the wire JSON.
fn assert_wasm_parity(
    test_name: &str,
    files: &[(&str, &str)],
    lock: Option<&str>,
) -> serde_json::Value {
    let (project_root, in_memory) = on_disk_and_in_memory(test_name, files, lock);

    let roots = bynk_ide::AnalysisRoots::Project(project_root.clone());
    let content = bynk_testkit::read_project_sources(&roots);
    let schema_lock = match lock {
        Some(text) => bynk_ide::SchemaLock::On {
            existing: Some(text.to_string()),
        },
        None => bynk_ide::SchemaLock::Off,
    };
    let diag = bynk_ide::diagnose_project_with(&roots, &content, &schema_lock);
    let snaps = snapshots(&diag);
    let model = bynk_ide::types::type_model(
        &diag.unit_sources,
        &snaps,
        &diag.type_info,
        &diag.boundary_info,
        &diag.contract_diff,
    );
    let mut from_lsp = serde_json::to_value(bynk_lsp::type_model_request::to_wire(
        &model,
        &project_root,
        &snaps,
    ))
    .expect("lsp wire");
    let prefix = format!(
        "{}/",
        tower_lsp::lsp_types::Url::from_file_path(&project_root).expect("file url")
    );
    with_keyed_uris(&mut from_lsp, &prefix);

    let from_wasm =
        serde_json::to_value(bynk_wasm::type_model_project(&in_memory).expect("wasm type model"))
            .expect("wasm wire");

    assert!(
        from_wasm["types"].as_array().is_some_and(|t| t.len() >= 3),
        "the fixture should declare several types: {from_wasm}"
    );
    assert_eq!(from_lsp, from_wasm, "{test_name}");
    from_wasm
}

const PARITY_CATALOG: &str =
    "commons shop.catalog\n\ntype Line = { sku: String, note: String where MaxLength(40) }\n";

const PARITY_ORDERS: &str = r#"context shop.orders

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
  mood: String, // naïve 🙂 text
}

event CartChanged = { order: Order }

agent Cart {
  key id: String
  store order: Cell[Order]

  on call ping() -> Effect[Int] { 1 }
}
"#;

/// The conventional `src/` layout, with no manifest.
#[test]
fn the_wasm_export_and_the_request_give_the_same_json() {
    let json = assert_wasm_parity(
        "conventional",
        &[
            ("src/catalog.bynk", PARITY_CATALOG),
            ("src/orders.bynk", PARITY_ORDERS),
        ],
        None,
    );
    assert!(
        json["types"][0]["loc"]["uri"]
            .as_str()
            .is_some_and(|uri| uri.starts_with("src/"))
    );
}

/// A flat layout: `.bynk` files at the project root, with no `src/` and no manifest.
#[test]
fn the_wasm_export_matches_the_request_for_a_flat_root() {
    let json = assert_wasm_parity(
        "flat",
        &[
            ("catalog.bynk", PARITY_CATALOG),
            ("orders.bynk", PARITY_ORDERS),
        ],
        None,
    );
    assert_eq!(json["types"][0]["loc"]["uri"], "catalog.bynk");
}

/// A manifest with several `[paths] include` entries: each file lands under its own tree.
#[test]
fn the_wasm_export_matches_the_request_for_several_includes() {
    let json = assert_wasm_parity(
        "includes",
        &[
            (
                "bynk.toml",
                "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\", \"shared\"]\n",
            ),
            ("shared/catalog.bynk", PARITY_CATALOG),
            ("src/orders.bynk", PARITY_ORDERS),
        ],
        None,
    );
    let uris: Vec<&str> = json["types"]
        .as_array()
        .expect("types")
        .iter()
        .filter_map(|t| t["loc"]["uri"].as_str())
        .collect();
    assert!(uris.contains(&"shared/catalog.bynk"), "{uris:?}");
    assert!(uris.contains(&"src/orders.bynk"), "{uris:?}");
}

/// A project with a `bynk.schema.lock`: the in-memory map carries it, so `locked` and `lockedBy`
/// appear as they do for the language server.
#[test]
fn the_wasm_export_matches_the_request_under_a_schema_lock() {
    let files: Vec<(String, &str)> = LOCKED_UNITS
        .iter()
        .map(|(rel, text)| (format!("src/{rel}"), *text))
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(rel, text)| (rel.as_str(), *text))
        .collect();
    let json = assert_wasm_parity("locked", &files, Some(REAL_LOCK));
    let locked: Vec<&str> = json["types"]
        .as_array()
        .expect("types")
        .iter()
        .filter_map(|t| t["boundary"]["locked"].as_str())
        .collect();
    assert!(
        locked.contains(&"event") && locked.contains(&"agent"),
        "{locked:?}"
    );
}
