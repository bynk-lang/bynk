//! #5191: every structural type string a real lock records parses with `bynk_check::struct_ty` and
//! renders back byte for byte.
//!
//! The strings are `canon_storage_type`'s: names erased, recursion closed by `@N`, fields and variants
//! sorted by wire name. The project below stores a value of every shape the renderer produces, so a
//! change to the renderer that the parser does not follow fails here.

use std::fs;
use std::path::PathBuf;

use bynk_check::struct_ty;
use bynk_driver::project::{BuildTarget, SchemaLock};

const SOURCE: &str = r#"context shop

type Status = enum { Open, Closed }
type Shape = | Circle(radius: Float) | Rect(w: Int, h: Int) | Dot
type Line = { sku: String, qty: Int }
type Node = { value: Int, next: Option[Node] }
type Tree = | Leaf(n: Int) | Branch(left: Tree, right: Tree)
type Page[T] = { items: List[T], total: Int }
type Quantity = Int where Positive
type Handle = opaque String
@discriminator("type")
type Tagged = | Text(body: String) | Num(n: Int)
type Wire = { @name("x-id") id: String, n: Int }

agent Cart {
  key id: String

  store status: Cell[Status] = Open
  store shape: Cell[Shape] = Dot
  store line: Cell[Line] = Line { sku: "a", qty: 1 }
  store node: Cell[Option[Node]] = None
  store tree: Cell[Tree] = Leaf(1)
  store page: Cell[Page[Line]] = Page { items: [], total: 0 }
  store nick: Cell[Option[String]] = None
  store tags: Cell[List[String]] = []
  store uniq: Cell[Set[Int]] = Set.empty()
  store marks: Cell[Map[Int, String]] = Map.empty()
  store res: Cell[Result[Int, String]] = Ok(1)
  store qty: Cell[Quantity] = 1
  store handle: Cell[Option[Handle]] = None
  store nested: Cell[List[Option[Map[String, Line]]]] = []
  store tagged: Cell[Tagged] = Text("")
  store wire: Cell[Wire] = Wire { id: "a", n: 1 }
  store byId: Map[Int, Line]
  store byShape: Map[String, Shape]
  store seen: Set[String]

  on call who() -> Effect[String] {
    "x"
  }
}
"#;

#[test]
fn every_structural_type_string_a_lock_records_round_trips() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("struct-ty-round-trip");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("bynk.toml"),
        "[project]\nname = \"struct-ty\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
    fs::write(root.join("src/shop.bynk"), SOURCE).unwrap();

    let out = super::e2e::compile_fixture_with(
        &root,
        BuildTarget::Bundle,
        Some(SchemaLock::On { existing: None }),
    )
    .unwrap_or_else(|f| {
        let codes: Vec<String> = f
            .errors
            .iter()
            .map(|e| format!("{}: {}", e.error.category, e.error.message))
            .collect();
        panic!("the project does not compile: {codes:#?}")
    });
    let lock = out.schema_lock.expect("a lock was written");
    let registry = bynk_project::schema_registry::parse(Some(&lock), std::path::Path::new(""))
        .expect("the lock parses");

    let mut checked = 0;
    for (class, entry) in registry.agents() {
        for shape in &entry.shapes {
            for field in &shape.fields {
                let parsed = struct_ty::parse_list(&field.ty).unwrap_or_else(|e| {
                    panic!(
                        "{class} v{} `{}`: `{}`: {e}",
                        shape.version, field.name, field.ty
                    )
                });
                let rendered: Vec<String> = parsed.iter().map(|t| t.render()).collect();
                assert_eq!(
                    rendered.join(", "),
                    field.ty,
                    "{class} v{} `{}` renders back as recorded",
                    shape.version,
                    field.name
                );
                checked += 1;
            }
        }
    }
    assert!(
        checked >= 19,
        "the project's fields were all read ({checked})"
    );
}
