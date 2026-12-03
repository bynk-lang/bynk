//! #4099: the JSON Schema of a type, for `Ai.generateValue[T]`.
//!
//! The compiler writes `T`'s schema into the request, so the model is asked for the shape the reply
//! is then decoded as. It is the shape a plain-JSON route writes (#3974): an `enum` is a string, an
//! `Option` is the value or `null`, a `String`-keyed `Map` is an object and an `Instant` is RFC 3339
//! text; a sum with payloads is an object with `"kind"` beside the payload fields. The ordinary
//! decoder reads all of those, and checks the refinements the schema can only state.
//!
//! #4538: the derivation is [`crate::json_schema`]'s, the one `bynk openapi` publishes with, in its
//! [`Flavour::Model`](crate::json_schema::Flavour::Model). A named type the type uses more than
//! once is defined once under `$defs`, so a schema that reuses a type no longer grows with every
//! use. What stays here is what is a diagnostic and not a derivation: which types have no schema
//! (a recursive one, a generic application) and the field that says so, the size a call may send,
//! and the object a request wraps a non-record in.
//!
//! The schema is a string of compact JSON with its keys in a fixed (alphabetical) order, so it is
//! the same on every build.

use std::collections::HashMap;
use std::sync::Arc;

use bynk_syntax::ast::{BaseType, TypeBody, TypeDecl, TypeRef};
use serde_json::{Value, json};

/// Why a type has no schema, and where in it: `path` is the type then the fields down to it
/// (`Triage.tags`), as the diagnostic names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaError {
    pub path: String,
    pub reason: String,
}

type Types = HashMap<String, Arc<TypeDecl>>;

/// The most a schema may be (the schema is sent on every call, and a platform bounds what it
/// takes). A type is written in place where it is used once and defined once where it is shared,
/// so this is reached by a type that is large, not by one that is reused; the limit is a
/// diagnostic and not a surprise from the platform.
pub const MAX_SCHEMA_BYTES: usize = 32 * 1024;

/// The schema of `t` as compact JSON, or why it has none. `root` names the type in a message.
pub fn schema_of(t: &TypeRef, root: &str, types: &Types) -> Result<String, SchemaError> {
    let (schema, _) = derive(t, root, types)?;
    Ok(schema)
}

/// `t`'s schema as JSON text, and as the `Value` it is written from. Refused when `t` has none or
/// the text is past [`MAX_SCHEMA_BYTES`].
fn derive(t: &TypeRef, root: &str, types: &Types) -> Result<(String, Value), SchemaError> {
    check(t, root, types, &mut Walk::default())?;
    let model = crate::json_schema::model_schema(t, types);
    let mut value = model.root;
    if !model.defs.is_empty()
        && let Value::Object(m) = &mut value
    {
        m.insert(
            "$defs".to_string(),
            Value::Object(model.defs.into_iter().collect()),
        );
    }
    let out = value.to_string();
    if out.len() > MAX_SCHEMA_BYTES {
        return fail(
            root,
            format!(
                "its schema is {} bytes, past the {MAX_SCHEMA_BYTES} a call sends",
                out.len()
            ),
        );
    }
    Ok((out, value))
}

/// What a call to `Ai.generateValue[T]` sends: `schema` is the one to give the model, and
/// `wrapped` says it is `T`'s schema inside `{"value": …}`, which the call unwraps. A model's JSON
/// mode answers with an object, so a type that is not a record (an enum, a number, an `Option`, a
/// list, a sum) is asked for as the one field of one.
pub struct RequestSchema {
    pub schema: String,
    pub wrapped: bool,
}

/// [`schema_of`] shaped for a request: a record as it is, anything else wrapped in an object.
pub fn request_schema(
    t: &TypeRef,
    root: &str,
    types: &Types,
) -> Result<RequestSchema, SchemaError> {
    let (schema, value) = derive(t, root, types)?;
    let record = value.get("type").and_then(Value::as_str) == Some("object")
        && value.get("properties").is_some();
    if record {
        return Ok(RequestSchema {
            schema,
            wrapped: false,
        });
    }
    // The wrapper holds the definitions, so the wrapped schema keeps its references.
    let mut inner = value;
    let defs = match &mut inner {
        Value::Object(m) => m.remove("$defs"),
        _ => None,
    };
    let mut wrapper = json!({
        "type": "object",
        "properties": { "value": inner },
        "required": ["value"],
        "additionalProperties": false,
    });
    if let (Some(defs), Value::Object(m)) = (defs, &mut wrapper) {
        m.insert("$defs".to_string(), defs);
    }
    let schema = wrapper.to_string();
    if schema.len() > MAX_SCHEMA_BYTES {
        return fail(
            root,
            format!(
                "its schema is {} bytes, past the {MAX_SCHEMA_BYTES} a call sends",
                schema.len()
            ),
        );
    }
    Ok(RequestSchema {
        schema,
        wrapped: true,
    })
}

fn fail<T>(path: &str, reason: impl Into<String>) -> Result<T, SchemaError> {
    Err(SchemaError {
        path: path.to_string(),
        reason: reason.into(),
    })
}

/// The walk's state: the types being walked, to catch a cycle, and the types already walked
/// and found sound, so a type shared by many others is walked once, not once per use.
#[derive(Default)]
struct Walk {
    stack: Vec<String>,
    done: std::collections::HashSet<String>,
}

/// Whether `t` has a schema: the walk down it that names the field with none. A type with no
/// schema is a recursive one, a generic one and a `Map` that is not keyed by a `String`, `()`, and
/// a type this unit cannot see.
fn check(t: &TypeRef, path: &str, types: &Types, walk: &mut Walk) -> Result<(), SchemaError> {
    match t {
        TypeRef::Base(..) => Ok(()),
        TypeRef::Option(inner, _) => check(inner, path, types, walk),
        TypeRef::List(inner, _) | TypeRef::Set(inner, _) => {
            check(inner, &format!("{path}[]"), types, walk)
        }
        TypeRef::Map(key, value, _) => {
            if !is_string_key(key, types) {
                return fail(
                    path,
                    "a `Map` is an object in JSON only when its key is a `String`",
                );
            }
            check(value, &format!("{path}{{}}"), types, walk)
        }
        TypeRef::Result(ok, err, _) => {
            check(ok, path, types, walk)?;
            check(err, path, types, walk)
        }
        TypeRef::Named(id) => check_named(&id.name, path, types, walk),
        TypeRef::Unit(_) => fail(path, "`()` has no value to ask for"),
        TypeRef::App { .. } => fail(
            path,
            "a generic type has no schema; use a type that is not generic",
        ),
        _ => fail(path, "this type has no JSON form"),
    }
}

fn is_string_key(key: &TypeRef, types: &Types) -> bool {
    match key {
        TypeRef::Base(BaseType::String, _) => true,
        TypeRef::Named(id) => types.get(&id.name).is_some_and(|d| {
            matches!(
                &d.body,
                TypeBody::Refined {
                    base: BaseType::String,
                    ..
                } | TypeBody::Opaque {
                    base: BaseType::String,
                    ..
                }
            )
        }),
        _ => false,
    }
}

fn check_named(name: &str, path: &str, types: &Types, walk: &mut Walk) -> Result<(), SchemaError> {
    let Some(decl) = types.get(name) else {
        return fail(path, format!("`{name}` is not a type this unit can see"));
    };
    if walk.done.contains(name) {
        return Ok(());
    }
    if walk.stack.iter().any(|n| n == name) {
        return fail(
            path,
            format!("`{name}` contains itself, and a schema cannot say so"),
        );
    }
    if !decl.type_params.is_empty() {
        return fail(
            path,
            format!("`{name}` is generic, and a generic type has no schema"),
        );
    }
    walk.stack.push(name.to_string());
    let out = match &decl.body {
        TypeBody::Record(record) => record
            .fields
            .iter()
            .try_for_each(|f| check(&f.type_ref, &format!("{name}.{}", f.name.name), types, walk)),
        TypeBody::Sum(sum) => sum.variants.iter().try_for_each(|v| {
            v.payload.iter().try_for_each(|p| {
                check(
                    &p.type_ref,
                    &format!("{name}.{}.{}", v.name.name, p.name.name),
                    types,
                    walk,
                )
            })
        }),
        _ => Ok(()),
    };
    walk.stack.pop();
    if out.is_ok() {
        walk.done.insert(name.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn types_of(src: &str) -> Types {
        let source = format!("commons demo\n\n{src}\n");
        let tokens = bynk_syntax::lexer::tokenize(&source).expect("lexes");
        let (unit, errors) = bynk_syntax::parser::parse_unit_with_recovery(&tokens, &source);
        assert!(errors.is_empty(), "{errors:?}");
        let Some(bynk_syntax::ast::SourceUnit::Commons(c)) = unit else {
            panic!("a commons");
        };
        c.items
            .iter()
            .filter_map(|i| match i {
                bynk_syntax::ast::CommonsItem::Type(t) => {
                    Some((t.name.name.clone(), Arc::new(t.clone())))
                }
                _ => None,
            })
            .collect()
    }

    fn schema(src: &str, root: &str) -> Result<String, SchemaError> {
        let types = types_of(src);
        let t = TypeRef::Named(bynk_syntax::ast::Ident {
            name: root.to_string(),
            span: bynk_syntax::span::Span::default(),
        });
        schema_of(&t, root, &types)
    }

    const TRIAGE: &str = "type Severity = enum { Low, Medium, High }\n\
        type Summary = String where MaxLength(200)\n\
        type Triage = { severity: Severity, summary: Summary, tags: List[String], note: Option[String], score: Int where InRange(0, 10) }";

    fn parsed(src: &str, root: &str) -> Value {
        serde_json::from_str(&schema(src, root).expect("a schema")).expect("JSON")
    }

    #[test]
    fn a_record_is_an_object_with_its_fields_and_refinements() {
        let v = parsed(TRIAGE, "Triage");
        assert_eq!(v["type"], "object");
        assert_eq!(v["additionalProperties"], false);
        let p = &v["properties"];
        assert_eq!(
            p["severity"],
            json!({"type": "string", "enum": ["Low", "Medium", "High"]})
        );
        assert_eq!(p["summary"], json!({"type": "string", "maxLength": 200}));
        assert_eq!(
            p["score"],
            json!({"type": "integer", "minimum": 0, "maximum": 10})
        );
        assert_eq!(
            p["tags"],
            json!({"type": "array", "items": {"type": "string"}})
        );
        // `note` is an `Option`: nullable, and still required, as the plain writer has it.
        assert_eq!(
            p["note"],
            json!({"anyOf": [{"type": "string"}, {"type": "null"}]})
        );
        assert_eq!(
            v["required"],
            json!(["note", "score", "severity", "summary", "tags"])
        );
    }

    /// #3806: a length bound on a collection is an item count in the schema a model is held to,
    /// never a character count, and a `String`-keyed `Map` (an object here) counts its properties.
    #[test]
    fn a_collection_bound_is_written_as_item_and_property_counts() {
        let src = "type Tags = List[String] where MaxLength(3)\n\
            type Names = Set[String] where NonEmpty\n\
            type Counts = Map[String, Int] where Length(2)\n\
            type Cart = { tags: Tags, names: Names, counts: Counts, extra: List[Int] where MinLength(1) && MaxLength(4), free: List[Int] }";
        let v = parsed(src, "Cart");
        let p = &v["properties"];
        assert_eq!(p["tags"]["maxItems"], 3);
        assert_eq!(p["tags"]["type"], "array");
        assert_eq!(p["names"]["minItems"], 1);
        assert_eq!(p["names"]["uniqueItems"], true);
        assert_eq!(p["counts"]["minProperties"], 2);
        assert_eq!(p["counts"]["maxProperties"], 2);
        assert_eq!(p["counts"]["type"], "object");
        assert_eq!(p["extra"]["minItems"], 1);
        assert_eq!(p["extra"]["maxItems"], 4);
        // An unbounded list is written exactly as before.
        assert_eq!(
            p["free"],
            json!({"type": "array", "items": {"type": "integer"}})
        );
        // No length is ever a character count.
        let text = serde_json::to_string(&v).unwrap();
        assert!(
            !text.contains("minLength") && !text.contains("maxLength"),
            "{text}"
        );
    }

    #[test]
    fn a_sum_with_payloads_is_a_discriminated_one_of() {
        let v = parsed("type Shape =\n  | Circle(radius: Float)\n  | Dot", "Shape");
        let variants = v["oneOf"].as_array().expect("a oneOf");
        assert_eq!(variants.len(), 2);
        assert_eq!(
            variants[0]["properties"]["kind"],
            json!({"const": "Circle"})
        );
        assert_eq!(
            variants[0]["properties"]["radius"],
            json!({"type": "number"})
        );
        assert_eq!(variants[0]["required"], json!(["kind", "radius"]));
        assert_eq!(variants[1]["properties"]["kind"], json!({"const": "Dot"}));
    }

    #[test]
    fn a_recursive_type_has_no_schema_and_the_error_names_the_field() {
        let err = schema(
            "type Tree = { label: String, children: List[Tree] }",
            "Tree",
        )
        .expect_err("recursive");
        assert_eq!(err.path, "Tree.children[]");
        assert!(err.reason.contains("contains itself"), "{err:?}");
    }

    #[test]
    fn a_root_that_is_not_a_record_is_asked_for_inside_an_object() {
        let types = types_of(TRIAGE);
        let named = |n: &str| {
            TypeRef::Named(bynk_syntax::ast::Ident {
                name: n.to_string(),
                span: bynk_syntax::span::Span::default(),
            })
        };
        let record = request_schema(&named("Triage"), "Triage", &types).expect("a schema");
        assert!(!record.wrapped && record.schema.contains("\"properties\":{\"note\""));
        let en = request_schema(&named("Severity"), "Severity", &types).expect("a schema");
        assert!(en.wrapped, "{}", en.schema);
        assert_eq!(
            en.schema,
            "{\"additionalProperties\":false,\"properties\":{\"value\":{\"enum\":[\"Low\",\"Medium\",\"High\"],\"type\":\"string\"}},\"required\":[\"value\"],\"type\":\"object\"}"
        );
        assert!(
            request_schema(&named("Summary"), "Summary", &types)
                .unwrap()
                .wrapped
        );
    }

    #[test]
    fn a_map_without_a_string_key_has_no_schema() {
        let err = schema("type Grid = { cells: Map[Int, String] }", "Grid").expect_err("no schema");
        assert_eq!(err.path, "Grid.cells");
        assert!(err.reason.contains("key is a `String`"), "{err:?}");
    }

    #[test]
    fn a_generic_type_has_no_schema() {
        let declared = schema("type Page[T] = { items: List[T] }", "Page").expect_err("generic");
        assert!(declared.reason.contains("is generic"), "{declared:?}");
        let applied = schema(
            "type Page[T] = { items: List[T] }\ntype Box = { page: Page[Int] }",
            "Box",
        )
        .expect_err("a generic application");
        assert_eq!(applied.path, "Box.page");
        assert!(applied.reason.contains("generic"), "{applied:?}");
    }

    #[test]
    fn a_unit_field_has_no_schema() {
        let err = schema("type Ping = { ack: () }", "Ping").expect_err("unit");
        assert_eq!(err.path, "Ping.ack");
        assert!(err.reason.contains("`()`"), "{err:?}");
    }

    /// A type used more than once is defined once: a graph of shared subtypes, which written out in
    /// place doubles at every level (#4538), is a schema of a few definitions.
    #[test]
    fn a_shared_type_is_defined_once() {
        let mut src = String::from("type L0 = { a: String, b: String }\n");
        for i in 1..=14 {
            src.push_str(&format!("type L{i} = {{ x: L{}, y: L{} }}\n", i - 1, i - 1));
        }
        let v = parsed(&src, "L14");
        let defs = v["$defs"].as_object().expect("definitions");
        // L0..L13 are each used twice; L14 is the root and is written in place.
        assert_eq!(defs.len(), 14, "{:?}", defs.keys().collect::<Vec<_>>());
        assert_eq!(v["properties"]["x"], json!({"$ref": "#/$defs/L13"}));
        assert_eq!(defs["L1"]["properties"]["x"], json!({"$ref": "#/$defs/L0"}));
        assert!(schema(&src, "L14").unwrap().len() < MAX_SCHEMA_BYTES / 4);
    }

    /// The check walks a shared type once: a graph that doubles at every level is a few steps to
    /// check, not 2^depth of them.
    #[test]
    fn a_deep_shared_graph_is_checked_in_linear_time() {
        let mut src = String::from("type L0 = { a: String, b: String }\n");
        for i in 1..=40 {
            src.push_str(&format!("type L{i} = {{ x: L{}, y: L{} }}\n", i - 1, i - 1));
        }
        let v = parsed(&src, "L40");
        assert_eq!(v["$defs"].as_object().expect("definitions").len(), 40);
    }

    /// A sum is asked for under the names the decoder reads: its `@discriminator` and each
    /// variant's `@name`, and an enum under its variants' `@name`s (#4538).
    #[test]
    fn a_sum_and_an_enum_are_asked_for_under_their_wire_names() {
        let v = parsed(
            "@discriminator(\"type\")\ntype Event =\n  | @name(\"charge.succeeded\") Charged(amount: Int)\n  | Ping",
            "Event",
        );
        let variants = v["oneOf"].as_array().expect("a oneOf");
        assert_eq!(
            variants[0]["properties"]["type"],
            json!({"const": "charge.succeeded"})
        );
        assert!(variants[0]["properties"].get("kind").is_none(), "{v}");
        assert_eq!(variants[0]["required"], json!(["amount", "type"]));
        assert_eq!(variants[1]["properties"]["type"], json!({"const": "Ping"}));
        let e = parsed(
            "type Status = enum { @name(\"open\") Open, @name(\"shipped-out\") Shipped, Delivered }",
            "Status",
        );
        assert_eq!(e["enum"], json!(["open", "shipped-out", "Delivered"]));
    }

    /// A type used once is written in place, not defined.
    #[test]
    fn a_type_used_once_is_written_in_place() {
        let v = parsed(TRIAGE, "Triage");
        assert!(v.get("$defs").is_none(), "{v}");
        assert_eq!(v["properties"]["severity"]["enum"][0], "Low");
    }

    /// A type that is large is refused, with a size, and not left to the platform.
    #[test]
    fn a_type_that_is_too_large_is_refused() {
        let fields: Vec<String> = (0..1200)
            .map(|i| format!("field{i}: Int where InRange(0, 100)"))
            .collect();
        let src = format!("type Wide = {{ {} }}", fields.join(", "));
        let err = schema(&src, "Wide").expect_err("too large");
        assert!(err.reason.contains("bytes, past the"), "{err:?}");
        // A smaller one in the same shape is fine.
        let few: Vec<String> = (0..20).map(|i| format!("field{i}: Int")).collect();
        assert!(schema(&format!("type Narrow = {{ {} }}", few.join(", ")), "Narrow").is_ok());
    }

    #[test]
    fn the_schema_is_the_same_every_time() {
        assert_eq!(schema(TRIAGE, "Triage"), schema(TRIAGE, "Triage"));
    }
}
