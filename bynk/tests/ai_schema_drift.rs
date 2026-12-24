//! #4099, #4538: the JSON Schema `Ai.generateValue[T]` gives a model and the one `bynk openapi`
//! publishes for a plain-JSON route (#3974) are one derivation (`bynk_check::json_schema`) in two
//! flavours, and this is the identity check on it. A table of types (records, enums, sums, lists,
//! `Option`, maps, `Instant`, refined bases, a `Duration`) is compiled once, published, and the
//! published schema is put through the model's flavour (`json_schema::model_flavour`); it must be
//! the schema the model is given, byte for byte once both are parsed. Nothing is normalised here:
//! what differs between the flavours is `json_schema`'s to say, in one place.
//!
//! A table type that uses a refinement the model's schema does not state (a pattern, a date, a cron
//! schedule) would publish more than the model is asked for, so the table has none.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use bynk_syntax::ast::{CommonsItem, Ident, SourceUnit, TypeDecl, TypeRef};
use serde_json::Value;

const TYPES: &str = r#"
type Severity = enum { Low, Medium, High }

type Summary = String where MaxLength(200)

type Qty = Int where InRange(1, 100)

type Ratio = Float where InRange(0.0, 1.0)

type Shape =
  | Circle(radius: Ratio)
  | Rect(width: Qty, height: Qty)

type Triage = {
  severity: Severity,
  summary: Summary,
  tags: List[String],
  owner: Option[String],
  score: Int where InRange(0, 10),
}

type Counts = { byTag: Map[String, Int], at: Instant }

type Drawing = { shapes: List[Shape], title: Option[Summary] }

type Pos = Int where Positive

type Count = Int where NonNegative

type Wait = Duration where InRange(1.second, 1.day)

type Mixed =
  | Circle(radius: Ratio)
  | Dot

type Misc = {
  data: Bytes,
  price: Decimal,
  wait: Duration,
  flags: Set[String],
  outcome: Result[Int, String],
  shape: Mixed,
}
"#;

/// The types the table puts through both derivations.
const NAMES: &[&str] = &[
    "Severity", "Summary", "Qty", "Ratio", "Shape", "Triage", "Counts", "Drawing", "Pos", "Count",
    "Wait", "Mixed", "Misc",
];

fn scratch() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ai-schema-drift");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

/// The project: the table, and one plain-JSON route per type that answers with what it was sent, so
/// each is published (a plain route's request body is rendered tagged, so the plain copy is
/// `<Type>.plain`).
fn project() -> PathBuf {
    let dir = scratch();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"drift\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let mut routes = String::new();
    for (i, name) in NAMES.iter().enumerate() {
        routes.push_str(&format!(
            "  @limit(maxBody: 4096)\n  on POST(\"/t{i}\") (body: {name}) -> Effect[HttpResult[{name}]] by Visitor {{ Ok(body) }}\n"
        ));
    }
    let src = format!(
        "context drift\n{TYPES}\nservice api from http {{\n  json {{ options: plain }}\n{routes}}}\n"
    );
    std::fs::write(dir.join("src/drift.bynk"), src).unwrap();
    dir
}

fn published(dir: &PathBuf) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .arg("openapi")
        .arg(dir)
        .output()
        .expect("run bynk openapi");
    assert!(
        out.status.success(),
        "bynk openapi failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON")
}

/// `bynk-check`'s own schema for each type of the table.
fn ai_schemas() -> BTreeMap<String, Value> {
    let source = format!("commons drift\n{TYPES}\n");
    let tokens = bynk_syntax::lexer::tokenize(&source).expect("lexes");
    let (unit, errors) = bynk_syntax::parser::parse_unit_with_recovery(&tokens, &source);
    assert!(errors.is_empty(), "{errors:?}");
    let Some(SourceUnit::Commons(c)) = unit else {
        panic!("a commons")
    };
    let types: std::collections::HashMap<String, Arc<TypeDecl>> = c
        .items
        .iter()
        .filter_map(|i| {
            if let CommonsItem::Type(t) = i {
                Some((t.name.name.clone(), Arc::new(t.clone())))
            } else {
                None
            }
        })
        .collect();
    NAMES
        .iter()
        .map(|name| {
            let t = TypeRef::Named(Ident {
                name: (*name).to_string(),
                span: bynk_syntax::span::Span::default(),
            });
            let text = bynk_check::ai_schema::schema_of(&t, name, &types)
                .unwrap_or_else(|e| panic!("{name} has no schema: {e:?}"));
            ((*name).to_string(), serde_json::from_str(&text).unwrap())
        })
        .collect()
}

/// The published schema with its `$ref`s resolved in place.
fn inline(v: &Value, components: &Value) -> Value {
    match v {
        Value::Object(m) => {
            if let Some(Value::String(r)) = m.get("$ref") {
                let name = r.rsplit('/').next().unwrap();
                return inline(&components[name], components);
            }
            Value::Object(
                m.iter()
                    .map(|(k, v)| (k.clone(), inline(v, components)))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| inline(v, components)).collect()),
        other @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => {
            other.clone()
        }
    }
}

#[test]
fn the_models_schema_is_the_published_one_in_the_models_flavour() {
    let dir = project();
    let doc = published(&dir);
    let components = &doc["components"]["schemas"];
    let mine = ai_schemas();
    let mut differences = Vec::new();
    for name in NAMES {
        let plain = format!("{name}.plain");
        let schema = if components.get(&plain).is_some() {
            &components[plain.as_str()]
        } else {
            &components[*name]
        };
        let mut published = inline(schema, components);
        bynk_check::json_schema::model_flavour(&mut published);
        // The model's schema keeps a type used more than once under `$defs`; write it out so the
        // two are compared as the shape a reply has.
        let mut model = mine[*name].clone();
        let defs = model
            .as_object_mut()
            .and_then(|m| m.remove("$defs"))
            .unwrap_or(Value::Null);
        let model = inline(&model, &defs);
        if published != model {
            differences.push(format!(
                "{name}:\n  published: {published}\n  model:     {model}"
            ));
        }
    }
    assert!(
        differences.is_empty(),
        "the two flavours of the wire shape disagree:\n{}",
        differences.join("\n")
    );
}
