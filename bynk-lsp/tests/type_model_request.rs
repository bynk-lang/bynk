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
    assert_eq!(event.boundary.locked, Some("event"));
    assert!(event.boundary.wire);

    assert_eq!(
        model.units,
        vec!["shop.catalog".to_string(), "shop.orders".to_string()]
    );
}
