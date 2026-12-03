//! #4538: one JSON Schema derivation for a wire model, shared by `bynk openapi` and
//! `Ai.generateValue[T]`'s request schema.
//!
//! It renders what [`crate::wire`] resolves (a type's [`WireType`], a generic's [`WireInst`], an
//! occurrence's [`WireRef`]) as JSON Schema, in the shape a tagged or plain-JSON route writes. The
//! caller decides how a named type is published and where: a [`Names`] gives each wire name the
//! definition it is published under, a [`Defs`] collects the definitions, and the reference prefix
//! says where a definition lives (`#/components/schemas/` in an OpenAPI document, `#/$defs/` in a
//! schema sent to a model).

use std::collections::HashMap;
use std::sync::Arc;

use crate::wire::{
    self, CollectionKind, WireBody, WireField, WireInst, WireModel, WireRef, WireType,
};
use bynk_syntax::ast::{BaseType, PredBound, PredKind, TypeDecl, TypeRef};
use serde_json::{Map, Value, json};

pub mod plain;
pub mod wire_names;

/// The definitions of named types, collected while a schema is derived.
pub trait Defs {
    /// Whether `name` has a definition, or has one reserved.
    fn contains(&self, name: &str) -> bool;
    /// Define `name`.
    fn set(&mut self, name: String, schema: Value);
}

/// Define `name` once: a second request for the same name is the same type.
fn put_once(defs: &mut dyn Defs, name: String, schema: Value) {
    if !defs.contains(&name) {
        defs.set(name, schema);
    }
}

/// The name a wire name is published under (`Page_Item`, or `orders.Money` when two units each
/// declare a `Money`).
pub trait Names {
    fn of(&self, wire_name: &str) -> String;
}

/// What the schema is for. The shape of a value is the same either way; what differs is what is
/// said about it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flavour {
    /// A published document (`bynk openapi`): prose, `x-bynk-*` extensions, and every refinement
    /// the schema language can state.
    Published,
    /// What a model is asked for (`Ai.generateValue[T]`): no prose or extensions, a closed object
    /// with every property required, a `Duration` as a whole number of milliseconds, and only the
    /// structural bounds of a refinement (a length, a range). A pattern, a date and a cron
    /// schedule are checked by the decoder, which reads the reply, and the schema does not repeat
    /// them. A `Duration` is an integer here and a number in a published document: the decoder
    /// reads whole milliseconds, and an integer is the stricter schema a model can be held to.
    Model,
}

/// Renders one model's types as JSON Schema.
#[derive(Clone, Copy)]
pub struct Deriver<'a> {
    pub types: &'a HashMap<String, Arc<TypeDecl>>,
    pub model: &'a WireModel,
    pub names: &'a dyn Names,
    /// Where a definition lives: what a `$ref` starts with.
    pub ref_prefix: &'a str,
    /// #2858: the `Option`s, sums, maps and `Instant`s are written as plain JSON.
    pub plain: bool,
    pub flavour: Flavour,
}

impl Deriver<'_> {
    /// A reference to the definition of the named type.
    fn component_ref(&self, name: &str) -> Value {
        json!({ "$ref": format!("{}{}", self.ref_prefix, self.names.of(name)) })
    }

    /// The schema for one occurrence of a type.
    pub fn ref_schema(&self, defs: &mut dyn Defs, r: &WireRef) -> Value {
        match r {
            // #3974: a plain route writes an `Instant` as an RFC 3339 string.
            WireRef::Base {
                base: BaseType::Instant,
                ..
            } if self.plain => plain::instant_schema(),
            WireRef::Base { base, .. } => Value::Object(base_schema(*base)),
            WireRef::Bytes => Value::Object(base_schema(BaseType::Bytes)),
            WireRef::Decimal => Value::Object(base_schema(BaseType::Decimal)),
            WireRef::Named { name } => {
                if let Some(t) = self.model.types.iter().find(|t| &t.name == name) {
                    let n = self.names.of(name);
                    // Reserve before rendering so a self-referential type ends.
                    if !defs.contains(&n) {
                        defs.set(n.clone(), Value::Null);
                        let v = self.type_schema(defs, t);
                        defs.set(n, v);
                    }
                }
                self.component_ref(name)
            }
            WireRef::Inst { key } => self.inst_schema(defs, key),
            WireRef::Unit => json!({ "type": "null" }),
            WireRef::Unchecked { .. } => json!({}),
        }
    }

    pub fn type_schema(&self, defs: &mut dyn Defs, t: &WireType) -> Value {
        let doc = self
            .types
            .get(&t.name)
            .and_then(|d| d.documentation.as_ref())
            .map(|d| d.text.trim().to_string());
        let mut s = match &t.body {
            WireBody::Scalar(sc) => {
                let mut s = base_schema(sc.base);
                if sc.opaque {
                    s.insert("x-bynk-opaque".into(), json!(true));
                }
                let counted = if sc.base == BaseType::Bytes {
                    Counted::Octets
                } else {
                    Counted::Chars
                };
                refine_counted(&mut s, &sc.predicates, self.flavour, counted);
                s
            }
            // #3806: the collection's instantiation under the bound, counted in its own unit.
            WireBody::Collection(c) => {
                let mut s = match self.ref_schema(defs, &c.shape) {
                    Value::Object(m) => m,
                    other => Map::from_iter([("allOf".to_string(), json!([other]))]),
                };
                refine_counted(
                    &mut s,
                    &c.predicates,
                    self.flavour,
                    counted_of(Some(c.kind)),
                );
                s
            }
            WireBody::Record { fields } => {
                let mut props = Map::new();
                let mut required = Vec::new();
                for f in fields {
                    let mut fs = match self.ref_schema(defs, &f.shape) {
                        Value::Object(m) => m,
                        other => Map::from_iter([("allOf".to_string(), json!([other]))]),
                    };
                    self.refine_field(&mut fs, f);
                    props.insert(f.key.clone(), Value::Object(fs));
                    if f.default.is_none() {
                        required.push(json!(f.key));
                    }
                }
                let mut s = Map::new();
                s.insert("type".into(), json!("object"));
                s.insert("properties".into(), Value::Object(props));
                s.insert("required".into(), Value::Array(required));
                s
            }
            // #3974: a plain route writes a payload-less sum as its variant's name.
            WireBody::Sum(sum) if self.plain && plain::enum_schema(sum).is_some() => {
                plain::enum_schema(sum).unwrap_or_default()
            }
            WireBody::Sum(sum) => {
                let variants: Vec<Value> = sum
                    .variants
                    .iter()
                    .map(|v| {
                        let fields: Vec<(String, Value, bool)> = v
                            .payload
                            .iter()
                            .map(|f| {
                                let mut fs = match self.ref_schema(defs, &f.shape) {
                                    Value::Object(m) => m,
                                    other => {
                                        Map::from_iter([("allOf".to_string(), json!([other]))])
                                    }
                                };
                                refine(&mut fs, &f.predicates, self.flavour);
                                (f.key.clone(), Value::Object(fs), f.default.is_none())
                            })
                            .collect();
                        variant_schema(&sum.wire_discriminant, &v.wire_name, fields)
                    })
                    .collect();
                Map::from_iter([("oneOf".to_string(), Value::Array(variants))])
            }
        };
        if let Some(doc) = doc {
            let d = match s.remove("description") {
                Some(Value::String(r)) => format!("{doc}\n\n{r}"),
                _ => doc,
            };
            s.insert("description".into(), json!(d));
        }
        Value::Object(s)
    }

    /// #1969, #3806: a record field's inline refinement on its schema. A bound on a collection
    /// counts the wire array (or, on a plain route, the object's keys), in the collection's own unit.
    fn refine_field(&self, fs: &mut Map<String, Value>, f: &WireField) {
        match &f.collection {
            Some(shape) => self.refine_collection_field(fs, &f.predicates, shape),
            // #3806, slice 5: a `Bytes` field's bound counts octets, written as the base64 string's
            // derived length beside the octet bound in `x-bynk-refinements`.
            None if f.octets => {
                // A named `Bytes` type is a `$ref`, which takes no keywords of its own.
                if fs.contains_key("$ref") {
                    let reference = Value::Object(std::mem::take(fs));
                    fs.insert("type".into(), json!("string"));
                    fs.insert("allOf".into(), json!([reference]));
                }
                refine_counted(fs, &f.predicates, self.flavour, Counted::Octets);
            }
            None => refine(fs, &f.predicates, self.flavour),
        }
    }

    /// #3806: the length bound `preds` on a field of the collection type `shape` (a `List`, `Set`
    /// or `Map`) whose schema is `fs`.
    fn refine_collection_field(
        &self,
        fs: &mut Map<String, Value>,
        preds: &[PredKind],
        shape: &TypeRef,
    ) {
        let kind = CollectionKind::of(shape);
        // A named collection is a `$ref`, which takes no keywords of its own: the bound sits beside it.
        if fs.contains_key("$ref") {
            let reference = Value::Object(std::mem::take(fs));
            let plain_object = self.plain
                && matches!(shape, TypeRef::Map(k, ..) if plain::is_string_key(self.types, k));
            fs.insert(
                "type".into(),
                json!(if plain_object { "object" } else { "array" }),
            );
            fs.insert("allOf".into(), json!([reference]));
        }
        refine_counted(fs, preds, self.flavour, counted_of(kind));
    }

    fn inst_schema(&self, defs: &mut dyn Defs, key: &str) -> Value {
        let Some(inst) = self
            .model
            .instantiations
            .iter()
            .find(|i| i.ts_name() == key)
        else {
            return json!({});
        };
        let shape = |t: &TypeRef| wire::wire_ref(t, self.types);
        match inst {
            WireInst::ListInst { elem } => {
                json!({ "type": "array", "items": self.ref_schema(defs, &shape(elem)) })
            }
            // K6a (#2596): a JSON array, insertion-ordered, without duplicates.
            WireInst::SetInst { elem } => json!({
                "type": "array",
                "items": self.ref_schema(defs, &shape(elem)),
                "uniqueItems": true,
            }),
            // #3974: a plain route writes a `String`-keyed map as a JSON object.
            WireInst::MapInst { key, val }
                if self.plain && plain::is_string_key(self.types, key) =>
            {
                json!({
                    "type": "object",
                    "additionalProperties": self.ref_schema(defs, &shape(val)),
                })
            }
            // Entries array, insertion-ordered: `[[k, v], …]`.
            WireInst::MapInst { key, val } => json!({
                "type": "array",
                "items": {
                    "type": "array",
                    "prefixItems": [
                        self.ref_schema(defs, &shape(key)),
                        self.ref_schema(defs, &shape(val)),
                    ],
                    "minItems": 2,
                    "maxItems": 2,
                },
            }),
            WireInst::OptionInst { inner } => {
                let v = self.ref_schema(defs, &shape(inner));
                // #2858: a plain route writes `Some(u)` as `u` and `None` as `null`.
                if self.plain {
                    return json!({ "anyOf": [v, { "type": "null" }] });
                }
                json!({ "oneOf": [
                    variant_schema(wire::WIRE_DISCRIMINANT, "Some", vec![("value".into(), v, true)]),
                    variant_schema(wire::WIRE_DISCRIMINANT, "None", vec![]),
                ]})
            }
            WireInst::ResultInst { ok, err } => {
                let o = self.ref_schema(defs, &shape(ok));
                let e = self.ref_schema(defs, &shape(err));
                json!({ "oneOf": [
                    variant_schema(wire::WIRE_DISCRIMINANT, "Ok", vec![("value".into(), o, true)]),
                    variant_schema(wire::WIRE_DISCRIMINANT, "Err", vec![("error".into(), e, true)]),
                ]})
            }
            WireInst::RecordInst { name, args } => {
                let n = self.names.of(key);
                if let Some(fields) = wire::record_inst_fields(name, args, self.types) {
                    // #2607 (Decision I): a defaulted field of a generic record
                    // is optional at every instantiation, as in a plain one.
                    let defaulted: std::collections::HashSet<&str> =
                        match self.types.get(name.as_str()).map(|d| &d.body) {
                            Some(bynk_syntax::ast::TypeBody::Record(r)) => r
                                .fields
                                .iter()
                                .filter(|f| f.init.is_some())
                                .map(|f| f.name.name.as_str())
                                .collect(),
                            _ => std::collections::HashSet::new(),
                        };
                    let mut props = Map::new();
                    let mut required = Vec::new();
                    // #3806: the declaration's inline bound on a collection field holds at every
                    // instantiation, as its default does.
                    let declared_fields = match self.types.get(name.as_str()).map(|d| &d.body) {
                        Some(bynk_syntax::ast::TypeBody::Record(r)) => Some(&r.fields),
                        _ => None,
                    };
                    for (fname, ty) in &fields {
                        let key = wire_names::record_field_key(self.types, name, fname);
                        let mut fs = match self.ref_schema(defs, &shape(ty)) {
                            Value::Object(m) => m,
                            other => Map::from_iter([("allOf".to_string(), json!([other]))]),
                        };
                        if let Some(f) =
                            declared_fields.and_then(|fs| fs.iter().find(|f| f.name.name == *fname))
                        {
                            let preds = wire::field_predicates(f);
                            if let Some(collection) = wire::collection_of_type(ty, self.types) {
                                self.refine_collection_field(&mut fs, &preds, &collection);
                            } else if f.refinement.is_some() && wire::bytes_of_type(ty, self.types)
                            {
                                // #3806, slice 5: a bounded `Bytes` field counts octets at every
                                // instantiation.
                                if fs.contains_key("$ref") {
                                    let reference = Value::Object(std::mem::take(&mut fs));
                                    fs.insert("type".into(), json!("string"));
                                    fs.insert("allOf".into(), json!([reference]));
                                }
                                refine_counted(&mut fs, &preds, self.flavour, Counted::Octets);
                            }
                        }
                        props.insert(key.clone(), Value::Object(fs));
                        if !defaulted.contains(fname.as_str()) {
                            required.push(json!(key));
                        }
                    }
                    put_once(
                        defs,
                        n.clone(),
                        json!({ "type": "object", "properties": props, "required": required }),
                    );
                }
                json!({ "$ref": format!("{}{n}", self.ref_prefix) })
            }
            WireInst::SumInst { name, args } => {
                let n = self.names.of(key);
                if let Some(variants) = wire::sum_inst_variants(name, args, self.types) {
                    let names = wire_names::SumNames::of(self.types, name);
                    let vs: Vec<Value> = variants
                        .iter()
                        .map(|(vname, fields)| {
                            let fields =
                                names.payload(vname, fields, |t| self.ref_schema(defs, &shape(t)));
                            variant_schema(&names.discriminator, &names.variant_name(vname), fields)
                        })
                        .collect();
                    put_once(defs, n.clone(), json!({ "oneOf": vs }));
                }
                json!({ "$ref": format!("{}{n}", self.ref_prefix) })
            }
        }
    }
}

/// One sum variant: an object whose `kind` is the variant's name and whose
/// payload fields sit beside it.
fn variant_schema(discriminant: &str, name: &str, fields: Vec<(String, Value, bool)>) -> Value {
    let mut props = Map::new();
    props.insert(discriminant.to_string(), json!({ "const": name }));
    let mut required = vec![json!(discriminant)];
    for (f, schema, req) in fields {
        props.insert(f.clone(), schema);
        if req {
            required.push(json!(f));
        }
    }
    json!({ "type": "object", "properties": props, "required": required })
}

fn base_schema(b: BaseType) -> Map<String, Value> {
    let v = match b {
        BaseType::Int => json!({ "type": "integer" }),
        BaseType::Float => json!({ "type": "number" }),
        BaseType::Bool => json!({ "type": "boolean" }),
        BaseType::String => json!({ "type": "string" }),
        BaseType::Bytes => json!({ "type": "string", "contentEncoding": "base64" }),
        BaseType::Instant => json!({ "type": "integer", "x-bynk-base": "Instant" }),
        // #2622: a `Decimal` is a plain decimal string (`"1.20"`) - no
        // exponent, no leading `+`.
        BaseType::Decimal => json!({
            "type": "string",
            "pattern": "^-?[0-9]+(\\.[0-9]+)?$",
            "x-bynk-base": "Decimal",
        }),
        BaseType::Duration => json!({ "type": "number", "x-bynk-base": "Duration" }),
    };
    match v {
        Value::Object(m) => m,
        _ => unreachable!(),
    }
}

/// Apply `preds` to a schema (Decision A): the JSON Schema equivalent of each,
/// the predicates as written in `x-bynk-refinements`, and a description.
fn refine(s: &mut Map<String, Value>, preds: &[PredKind], flavour: Flavour) {
    refine_counted(s, preds, flavour, Counted::Chars);
}

/// What a collection of `kind` counts: a `Map`'s entries, a `List`'s or `Set`'s elements.
fn counted_of(kind: Option<CollectionKind>) -> Counted {
    match kind {
        Some(CollectionKind::Map) => Counted::Entries,
        _ => Counted::Elements,
    }
}

/// #3806: what a length predicate counts, which decides its JSON Schema keywords and its prose: a
/// `String`'s characters (`minLength`), a `List`'s or `Set`'s elements (`minItems`), a `Map`'s
/// entries (`minItems` on the entries array, `minProperties` on a plain route's object).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Counted {
    Chars,
    Elements,
    Entries,
    /// #3806, slice 5: a `Bytes`'s octets. The schema is the base64 string, so the keywords are the
    /// string's `minLength` and `maxLength`, and what they carry is derived: `n` octets are exactly
    /// `4 * ceil(n / 3)` characters. That is a necessary condition only (eight characters can encode
    /// six octets, past a bound of four), so the octet bound itself is stated in
    /// `x-bynk-refinements` and the check enforces it.
    Octets,
}

impl Counted {
    /// The keywords a lower and an upper length bound are written under on `s`.
    fn keywords(self, s: &Map<String, Value>) -> (&'static str, &'static str) {
        match self {
            Self::Chars | Self::Octets => ("minLength", "maxLength"),
            Self::Elements => ("minItems", "maxItems"),
            Self::Entries if s.get("type").and_then(Value::as_str) == Some("object") => {
                ("minProperties", "maxProperties")
            }
            Self::Entries => ("minItems", "maxItems"),
        }
    }

    /// The keyword value a bound of `n` of this unit writes: `n` itself, but for octets the length
    /// of the base64 string that carries `n` of them.
    fn keyword_value(self, n: i64) -> f64 {
        match self {
            // Exact, and in `i128` so a user-written bound cannot overflow it (an `Int` literal is
            // at most 2^53 - 1, which it would not, but the arithmetic does not rely on that).
            Self::Octets => (4 * ((i128::from(n) + 2) / 3)) as f64,
            Self::Chars | Self::Elements | Self::Entries => n as f64,
        }
    }

    /// How the unit is named in prose.
    fn unit(self) -> &'static str {
        match self {
            Self::Chars => "characters",
            Self::Octets => "octets",
            Self::Elements => "elements",
            Self::Entries => "entries",
        }
    }
}

/// [`refine`] for a value whose length predicates count `counted`.
fn refine_counted(
    s: &mut Map<String, Value>,
    preds: &[PredKind],
    flavour: Flavour,
    counted: Counted,
) {
    if preds.is_empty() {
        return;
    }
    let (min_key, max_key) = counted.keywords(s);
    let mut patterns: Vec<String> = Vec::new();
    let mut omitted: Vec<String> = Vec::new();
    // #2622: a `Decimal` schema is a string, so its numeric predicates have no
    // `minimum`/`maximum` form; they stay in `x-bynk-refinements` and the prose.
    let decimal = s.get("x-bynk-base").and_then(Value::as_str) == Some("Decimal");
    for p in preds {
        match p {
            PredKind::Positive | PredKind::NonNegative | PredKind::InRange(..) if decimal => {}
            PredKind::InRangeD(..) => {}
            // #3948: a `Decimal` schema is a string, as above.
            PredKind::AtLeast(PredBound::Decimal(_)) | PredKind::AtMost(PredBound::Decimal(_)) => {}
            PredKind::AtLeast(b) => tighten_min(s, "minimum", bound_number(b)),
            PredKind::AtMost(b) => tighten_max(s, "maximum", bound_number(b)),
            // A `Duration` is a number of milliseconds on the wire.
            PredKind::InRangeDur(a, b) => {
                tighten_min(s, "minimum", a.millis as f64);
                tighten_max(s, "maximum", b.millis as f64);
            }
            PredKind::NonEmpty => tighten_min(s, min_key, counted.keyword_value(1)),
            // #2867: JSON Schema's `date` is RFC 3339 `full-date`, the rule
            // `IsoDate` enforces; validators that ignore `format` still see
            // the ten-character bound.
            PredKind::IsoDate | PredKind::Cron | PredKind::Matches(_)
                if flavour == Flavour::Model => {}
            PredKind::IsoDate => {
                s.insert("format".into(), Value::String("date".into()));
                tighten_min(s, "minLength", 10.0);
                tighten_max(s, "maxLength", 10.0);
            }
            // #3873: JSON Schema has no `format` for cron; `x-bynk-format` names it.
            // `* * * * *` is the shortest valid schedule, nine characters.
            PredKind::Cron => {
                s.insert("x-bynk-format".into(), Value::String("cron".into()));
                tighten_min(s, "minLength", 9.0);
            }
            PredKind::MinLength(n) => tighten_min(s, min_key, counted.keyword_value(*n)),
            PredKind::MaxLength(n) => tighten_max(s, max_key, counted.keyword_value(*n)),
            PredKind::Length(n) => {
                tighten_min(s, min_key, counted.keyword_value(*n));
                tighten_max(s, max_key, counted.keyword_value(*n));
            }
            PredKind::Positive => tighten_min(s, "exclusiveMinimum", 0.0),
            PredKind::NonNegative => tighten_min(s, "minimum", 0.0),
            PredKind::InRange(a, b) => {
                tighten_min(s, "minimum", a.value as f64);
                tighten_max(s, "maximum", b.value as f64);
            }
            PredKind::InRangeF(a, b) => {
                tighten_min(s, "minimum", a.value);
                tighten_max(s, "maximum", b.value);
            }
            // The codec anchors the whole value; JSON Schema's `pattern` searches.
            // #3950: JSON Schema's `pattern` has no flags, so a `(?i)`/`(?s)`
            // pattern is rewritten to say the same thing without them, or left
            // out (and said so below) when it cannot be: never published wrong.
            PredKind::Matches(p) => match json_schema_pattern(p) {
                Ok(pattern) => patterns.push(pattern),
                Err(why) => {
                    omitted.push(format!("the pattern `{p}` is not published, because {why}"))
                }
            },
        }
    }
    let mut it = patterns.into_iter();
    if let Some(first) = it.next() {
        s.insert("pattern".into(), json!(first));
    }
    let more: Vec<Value> = it.map(|p| json!({ "pattern": p })).collect();
    if !more.is_empty() {
        s.insert("allOf".into(), Value::Array(more));
    }

    let written: Vec<String> = preds.iter().map(render_pred).collect();
    let prose: Vec<String> = preds.iter().map(|p| pred_prose(p, counted)).collect();
    s.insert("x-bynk-refinements".into(), json!(written));
    let mut note = format!("Re-validated at the boundary: {}.", prose.join("; "));
    // #3806, slice 5: the schema keywords of a `Bytes` bound are derived from its octet bound, and
    // are necessary conditions only, so say where the exact one is enforced.
    if counted == Counted::Octets
        && preds.iter().any(|p| {
            matches!(
                p,
                PredKind::NonEmpty
                    | PredKind::MinLength(_)
                    | PredKind::MaxLength(_)
                    | PredKind::Length(_)
            )
        })
    {
        note.push_str(
            " The octet bound in `x-bynk-refinements` is exact, is the source of truth and is what the boundary enforces; `minLength` and `maxLength` are only the base64 string lengths it implies, necessary but not sufficient (a string within them can still encode more, or fewer, octets than the bound allows).",
        );
    }
    for why in &omitted {
        note.push_str(&format!(" Note: {why}."));
    }
    let d = match s.remove("description") {
        Some(Value::String(d)) => format!("{d}\n\n{note}"),
        _ => note,
    };
    s.insert("description".into(), json!(d));
}

fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

fn tighten_min(s: &mut Map<String, Value>, key: &str, n: f64) {
    let cur = s.get(key).and_then(Value::as_f64);
    if cur.is_none_or(|c| n > c) {
        s.insert(key.into(), num(n));
    }
}

fn tighten_max(s: &mut Map<String, Value>, key: &str, n: f64) {
    let cur = s.get(key).and_then(Value::as_f64);
    if cur.is_none_or(|c| n < c) {
        s.insert(key.into(), num(n));
    }
}

/// A one-sided bound as a JSON number: a `Duration` in milliseconds, its wire
/// form. (A `Decimal` bound is handled before this.)
fn bound_number(b: &PredBound) -> f64 {
    match b {
        PredBound::Int(a) => a.value as f64,
        PredBound::Float(a) => a.value,
        PredBound::Duration(a) => a.millis as f64,
        PredBound::Decimal(_) => 0.0,
    }
}

/// #3950: a `Matches` argument as a JSON Schema `pattern`. The schema language
/// has no flags, so a leading `(?i)` is written out (each ASCII letter becomes a
/// class, `a` as `[aA]`, a class gains the other case of its letters and ranges)
/// and `(?s)` turns each `.` into `[\s\S]`. `Err` carries why it cannot be
/// (a property or code-point escape, a non-ASCII letter, or a range across
/// cases), and the pattern is then left out.
pub(crate) fn json_schema_pattern(literal: &str) -> Result<String, &'static str> {
    let (pat, flags) = bynk_syntax::ast::leading_regex_flag_group(literal).unwrap_or((literal, ""));
    let (fold, dot_all) = (flags.contains('i'), flags.contains('s'));
    if !fold && !dot_all {
        return Ok(format!("^(?:{pat})$"));
    }
    let other_case = |c: char| {
        if c.is_ascii_lowercase() {
            c.to_ascii_uppercase()
        } else {
            c.to_ascii_lowercase()
        }
    };
    let chars: Vec<char> = pat.chars().collect();
    let mut out = String::new();
    let mut in_class = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                let next = chars.get(i + 1).copied().ok_or("it ends in a backslash")?;
                if fold && matches!(next, 'p' | 'P' | 'u' | 'x' | 'c' | 'k') {
                    return Err(
                        "it is case-insensitive and uses an escape with no case-insensitive form",
                    );
                }
                out.push('\\');
                out.push(next);
                i += 2;
                continue;
            }
            '[' if !in_class => {
                in_class = true;
                out.push('[');
                if chars.get(i + 1) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            '(' if !in_class
                && chars.get(i + 1) == Some(&'?')
                && chars.get(i + 2) == Some(&'<')
                && !matches!(chars.get(i + 3), Some('=') | Some('!')) =>
            {
                // A group's name is not text to fold.
                while i < chars.len() && chars[i] != '>' {
                    out.push(chars[i]);
                    i += 1;
                }
                out.push('>');
            }
            '.' if !in_class && dot_all => out.push_str("[\\s\\S]"),
            c if fold && c.is_alphabetic() => {
                if !c.is_ascii() {
                    return Err("it is case-insensitive and holds a non-ASCII letter");
                }
                let is_range = in_class
                    && chars.get(i + 1) == Some(&'-')
                    && chars.get(i + 2).is_some_and(|h| h.is_ascii_alphabetic());
                if is_range {
                    let hi = chars[i + 2];
                    if c.is_ascii_lowercase() != hi.is_ascii_lowercase() {
                        return Err("it is case-insensitive and holds a range across cases");
                    }
                    out.push_str(&format!("{c}-{hi}{}-{}", other_case(c), other_case(hi)));
                    i += 3;
                    continue;
                }
                if in_class {
                    out.push(c);
                    out.push(other_case(c));
                } else {
                    out.push_str(&format!("[{c}{}]", other_case(c)));
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    Ok(format!("^(?:{out})$"))
}

/// The predicate as written: `InRange(1, 100)`.
fn render_pred(p: &PredKind) -> String {
    match p {
        PredKind::Matches(re) => format!("Matches({re:?})"),
        PredKind::InRange(a, b) => format!("InRange({}, {})", a.value, b.value),
        PredKind::InRangeF(a, b) => format!("InRange({}, {})", a.lexeme, b.lexeme),
        PredKind::InRangeD(a, b) => format!("InRange({}, {})", a.lexeme, b.lexeme),
        PredKind::InRangeDur(a, b) => format!("InRange({}, {})", a.lexeme, b.lexeme),
        PredKind::AtLeast(b) => format!("AtLeast({})", b.lexeme()),
        PredKind::AtMost(b) => format!("AtMost({})", b.lexeme()),
        PredKind::MinLength(n) => format!("MinLength({n})"),
        PredKind::MaxLength(n) => format!("MaxLength({n})"),
        PredKind::Length(n) => format!("Length({n})"),
        PredKind::NonNegative => "NonNegative".into(),
        PredKind::Positive => "Positive".into(),
        PredKind::NonEmpty => "NonEmpty".into(),
        PredKind::IsoDate => "IsoDate".into(),
        PredKind::Cron => "Cron".into(),
    }
}

/// The codec's own wording for the predicate's failure
/// (`pred_condition_and_message`), so the prose matches what a rejected
/// request says.
fn pred_prose(p: &PredKind, counted: Counted) -> String {
    match p {
        PredKind::Matches(re) => format!("must match `{re}`"),
        PredKind::InRange(a, b) => format!("must be in range [{}, {}]", a.value, b.value),
        PredKind::InRangeF(a, b) => format!("must be in range [{}, {}]", a.lexeme, b.lexeme),
        PredKind::InRangeD(a, b) => format!("must be in range [{}, {}]", a.lexeme, b.lexeme),
        PredKind::InRangeDur(a, b) => format!("must be in range [{}, {}]", a.lexeme, b.lexeme),
        PredKind::AtLeast(b) => format!("must be at least {}", b.lexeme()),
        PredKind::AtMost(b) => format!("must be at most {}", b.lexeme()),
        // A string's prose is the original; a collection names what it counts.
        PredKind::MinLength(n) if counted != Counted::Chars => {
            format!("must have at least {n} {}", counted.unit())
        }
        PredKind::MaxLength(n) if counted != Counted::Chars => {
            format!("must have at most {n} {}", counted.unit())
        }
        PredKind::Length(n) if counted != Counted::Chars => {
            format!("must have exactly {n} {}", counted.unit())
        }
        PredKind::MinLength(n) => format!("length must be at least {n}"),
        PredKind::MaxLength(n) => format!("length must be at most {n}"),
        PredKind::Length(n) => format!("length must be exactly {n}"),
        PredKind::NonNegative => "must be non-negative".into(),
        PredKind::Positive => "must be positive".into(),
        PredKind::NonEmpty => "must be non-empty".into(),
        PredKind::IsoDate => "must be a calendar date (YYYY-MM-DD)".into(),
        PredKind::Cron => "must be a valid cron schedule".into(),
    }
}

// ---------------------------------------------------------------------
// The model's schema (#4538)
// ---------------------------------------------------------------------

/// The schema of a type as a model is asked for it: [`Flavour::Model`], with the named types
/// the type uses more than once defined once under `$defs` and the rest written in place.
pub struct ModelSchema {
    pub root: Value,
    /// The definitions `root` refers to as `#/$defs/<name>`; empty when no type is shared.
    pub defs: std::collections::BTreeMap<String, Value>,
}

/// The reference prefix of a model's schema.
pub const MODEL_REF_PREFIX: &str = "#/$defs/";

/// A name is its own definition's name.
struct Identity;

impl Names for Identity {
    fn of(&self, wire_name: &str) -> String {
        wire_name.to_string()
    }
}

#[derive(Default)]
struct DefMap(std::collections::BTreeMap<String, Value>);

impl Defs for DefMap {
    fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    fn set(&mut self, name: String, schema: Value) {
        self.0.insert(name, schema);
    }
}

/// Derive the schema of `t`, which the caller has checked has one (no recursion, no generic).
pub fn model_schema(t: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> ModelSchema {
    let services = HashMap::new();
    let agents = HashMap::new();
    let roots = [t.clone()];
    let names = wire::collect_boundary_types(types, &services, &agents, &roots);
    let insts = wire::collect_generic_instantiations(&services, &agents, &names, types, &roots);
    let model = wire::boundary_model(&names, types, insts, |_| wire::Provenance::Owned);
    let deriver = Deriver {
        types,
        model: &model,
        names: &Identity,
        ref_prefix: MODEL_REF_PREFIX,
        plain: true,
        flavour: Flavour::Model,
    };
    let mut defs = DefMap::default();
    let mut root = deriver.ref_schema(&mut defs, &wire::wire_ref(t, types));
    let mut defs = defs.0;
    // The root is written in place, not as a reference to itself.
    if let Some(name) = ref_name(&root)
        && let Some(def) = defs.remove(&name)
    {
        root = def;
    }
    // A type used once is written where it is used; only a shared one is a definition.
    while let Some(name) = defs
        .keys()
        .find(|n| {
            count_refs(&root, n) + defs.values().map(|d| count_refs(d, n)).sum::<usize>() <= 1
        })
        .cloned()
    {
        let def = defs.remove(&name).unwrap_or(Value::Null);
        inline_ref(&mut root, &name, &def);
        for d in defs.values_mut() {
            inline_ref(d, &name, &def);
        }
    }
    model_pass(&mut root);
    for d in defs.values_mut() {
        model_pass(d);
    }
    ModelSchema { root, defs }
}

/// The name of the definition `v` is a reference to, if it is one.
fn ref_name(v: &Value) -> Option<String> {
    let Value::Object(m) = v else { return None };
    if m.len() != 1 {
        return None;
    }
    m.get("$ref")?
        .as_str()?
        .strip_prefix(MODEL_REF_PREFIX)
        .map(str::to_string)
}

fn count_refs(v: &Value, name: &str) -> usize {
    if ref_name(v).as_deref() == Some(name) {
        return 1;
    }
    match v {
        Value::Object(m) => m.values().map(|c| count_refs(c, name)).sum(),
        Value::Array(a) => a.iter().map(|c| count_refs(c, name)).sum(),
        _ => 0,
    }
}

fn inline_ref(v: &mut Value, name: &str, def: &Value) {
    if ref_name(v).as_deref() == Some(name) {
        *v = def.clone();
        return;
    }
    match v {
        Value::Object(m) => m.values_mut().for_each(|c| inline_ref(c, name, def)),
        Value::Array(a) => a.iter_mut().for_each(|c| inline_ref(c, name, def)),
        _ => {}
    }
}

/// A published schema as a model is asked for it: `model_pass`, for a caller that holds a
/// document and wants to know what the model's schema of the same type is.
///
/// This is the structural half of [`Flavour::Model`]. The other half, a `Matches`, `IsoDate` or
/// `Cron` refinement's bounds, is left out by the derivation itself and cannot be taken out of a
/// finished schema, so the two agree only for a type with none of those.
pub fn model_flavour(v: &mut Value) {
    model_pass(v);
}

/// What [`Flavour::Model`] says about a schema, applied to it and everything inside it: no prose
/// or extension keywords, a `Duration` as an integer, and every object closed with all its
/// properties required (a field's key is never read as a keyword).
fn model_pass(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.get("x-bynk-base").and_then(Value::as_str) == Some("Duration") {
                m.insert("type".to_string(), json!("integer"));
            }
            m.retain(|k, _| k != "description" && !k.starts_with("x-bynk"));
            if let Some(Value::Object(props)) = m.get_mut("properties") {
                props.values_mut().for_each(model_pass);
                let required: Vec<Value> = props.keys().map(|k| json!(k)).collect();
                m.insert("required".to_string(), Value::Array(required));
                m.insert("additionalProperties".to_string(), json!(false));
            }
            for (k, child) in m.iter_mut() {
                if k != "properties" {
                    model_pass(child);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(model_pass),
        _ => {}
    }
}

#[cfg(test)]
mod pattern_tests {
    use super::json_schema_pattern;

    #[test]
    fn a_plain_pattern_is_anchored_as_written() {
        assert_eq!(json_schema_pattern("[a-z]+").unwrap(), "^(?:[a-z]+)$");
        // A property escape is published as is: no flag to lose.
        assert_eq!(json_schema_pattern(r"[\p{L}]+").unwrap(), r"^(?:[\p{L}]+)$");
    }

    #[test]
    fn a_case_insensitive_group_is_written_out() {
        assert_eq!(
            json_schema_pattern(r"(?i)[a-c]{3}-\d").unwrap(),
            r"^(?:[a-cA-C]{3}-\d)$"
        );
        assert_eq!(json_schema_pattern("(?i)ab").unwrap(), "^(?:[aA][bB])$");
        assert_eq!(json_schema_pattern("(?i)[xyz]").unwrap(), "^(?:[xXyYzZ])$");
    }

    #[test]
    fn a_dot_all_group_widens_the_dot() {
        assert_eq!(json_schema_pattern("(?s)a.b").unwrap(), r"^(?:a[\s\S]b)$");
    }

    #[test]
    fn a_pattern_that_cannot_be_folded_is_left_out() {
        assert!(json_schema_pattern(r"(?i)\p{L}+").is_err());
        assert!(json_schema_pattern("(?i)é").is_err());
        assert!(json_schema_pattern("(?i)[a-Z]").is_err());
    }
}

#[cfg(test)]
mod collection_tests {
    use super::*;
    use serde_json::json;

    /// The published (non-plain) schema of the type `root` in `src`, with the definitions it needs.
    fn published(
        src: &str,
        root: &str,
        plain: bool,
    ) -> (Value, std::collections::BTreeMap<String, Value>) {
        let source = format!("commons demo\n\n{src}\n");
        let tokens = bynk_syntax::lexer::tokenize(&source).expect("lexes");
        let (unit, errors) = bynk_syntax::parser::parse_unit_with_recovery(&tokens, &source);
        assert!(errors.is_empty(), "{errors:?}");
        let Some(bynk_syntax::ast::SourceUnit::Commons(c)) = unit else {
            panic!("a commons");
        };
        let types: HashMap<String, Arc<TypeDecl>> = c
            .items
            .iter()
            .filter_map(|i| match i {
                bynk_syntax::ast::CommonsItem::Type(t) => {
                    Some((t.name.name.clone(), Arc::new(t.clone())))
                }
                _ => None,
            })
            .collect();
        let t = TypeRef::Named(bynk_syntax::ast::Ident {
            name: root.to_string(),
            span: bynk_syntax::span::Span::default(),
        });
        let (services, agents) = (HashMap::new(), HashMap::new());
        let roots = [t.clone()];
        let names = wire::collect_boundary_types(&types, &services, &agents, &roots);
        let insts =
            wire::collect_generic_instantiations(&services, &agents, &names, &types, &roots);
        let model = wire::boundary_model(&names, &types, insts, |_| wire::Provenance::Owned);
        let deriver = Deriver {
            types: &types,
            model: &model,
            names: &Identity,
            ref_prefix: "#/components/schemas/",
            plain,
            flavour: Flavour::Published,
        };
        let mut defs = DefMap::default();
        let root = deriver.ref_schema(&mut defs, &wire::wire_ref(&t, &types));
        (root, defs.0)
    }

    /// #3806, slice 5: a `Bytes` bound is stated in octets in `x-bynk-refinements` and the prose, and
    /// the string keywords carry the base64 length it implies, `4 * ceil(n / 3)`: a necessary condition
    /// only, which the description says.
    #[test]
    fn a_bytes_bound_states_octets_and_derives_the_base64_length() {
        // 0, 1, 2, 3 and 4 octets are 0, 4, 4, 4 and 8 base64 characters.
        for (octets, chars) in [(0, 0), (1, 4), (2, 4), (3, 4), (4, 8), (6, 8), (7, 12)] {
            let (_, defs) = published(
                &format!(
                    "type Avatar = Bytes where MaxLength({octets})\ntype Card = {{ pic: Avatar }}"
                ),
                "Card",
                false,
            );
            let avatar = &defs["Avatar"];
            assert_eq!(avatar["type"], "string");
            assert_eq!(avatar["contentEncoding"], "base64");
            assert_eq!(avatar["maxLength"], chars, "{octets} octets");
            assert_eq!(
                avatar["x-bynk-refinements"],
                json!([format!("MaxLength({octets})")])
            );
            let note = avatar["description"].as_str().expect("a description");
            assert!(
                note.contains(&format!("must have at most {octets} octets")),
                "{note}"
            );
            assert!(note.contains("necessary but not sufficient"), "{note}");
        }
        let (_, defs) = published(
            "type Key = Bytes where Length(32)\ntype Floor = Bytes where NonEmpty\ntype Card = { key: Key, floor: Floor }",
            "Card",
            false,
        );
        let key = &defs["Key"];
        assert_eq!(
            (&key["minLength"], &key["maxLength"]),
            (&json!(44), &json!(44))
        );
        assert_eq!(defs["Floor"]["minLength"], 4);
        assert!(defs["Floor"].get("maxLength").is_none());
    }

    /// #3806, slice 5: the largest bound an `Int` literal can write (2^53 - 1) derives an exact, positive
    /// base64 length.
    #[test]
    fn a_huge_bytes_bound_derives_a_positive_length_without_overflow() {
        for bound in ["9007199254740991", "9007199254740990", "9007199254740989"] {
            let (_, defs) = published(
                &format!(
                    "type Avatar = Bytes where MaxLength({bound})\ntype Card = {{ pic: Avatar }}"
                ),
                "Card",
                false,
            );
            let derived = defs["Avatar"]["maxLength"].as_f64().expect("a number");
            let n: i128 = bound.parse().unwrap();
            assert_eq!(derived, (4 * ((n + 2) / 3)) as f64, "{bound}");
        }
    }

    /// #3806, slice 5: an inline `Bytes` bound, through a named `Bytes` type or written directly.
    #[test]
    fn an_inline_bytes_bound_is_octets_too() {
        let (_, defs) = published(
            "type Blob = Bytes\ntype Card = { raw: Bytes where MaxLength(3), named: Blob where MaxLength(6) }",
            "Card",
            false,
        );
        let card = &defs["Card"]["properties"];
        assert_eq!(card["raw"]["maxLength"], 4);
        assert_eq!(card["raw"]["x-bynk-refinements"], json!(["MaxLength(3)"]));
        assert_eq!(card["named"]["type"], "string");
        assert_eq!(card["named"]["maxLength"], 8);
        assert_eq!(
            card["named"]["allOf"][0]["$ref"],
            "#/components/schemas/Blob"
        );
    }

    /// #3806: a published schema counts a collection in its own unit and names the unit; a string's
    /// length keywords are never used for one.
    #[test]
    fn a_collection_bound_is_item_counts_with_its_unit_in_the_description() {
        let (_, ldefs) = published(
            "type Lines = List[Int] where NonEmpty && MaxLength(3)\ntype Cart = { lines: Lines }",
            "Cart",
            false,
        );
        let lines = &ldefs["Lines"];
        assert_eq!(lines["type"], "array");
        assert_eq!(lines["minItems"], 1);
        assert_eq!(lines["maxItems"], 3);
        assert_eq!(
            lines["x-bynk-refinements"],
            json!(["NonEmpty", "MaxLength(3)"])
        );
        let note = lines["description"].as_str().expect("a description");
        assert!(note.contains("must have at most 3 elements"), "{note}");
        assert!(lines.get("minLength").is_none() && lines.get("maxLength").is_none());

        let (_, ndefs) = published(
            "type Names = Set[String] where Length(2)\ntype Cart = { names: Names }",
            "Cart",
            false,
        );
        let names = &ndefs["Names"];
        assert_eq!(names["uniqueItems"], true);
        assert_eq!(
            (&names["minItems"], &names["maxItems"]),
            (&json!(2), &json!(2))
        );

        // A `Map` is an entries array on a published document and an object on a plain route.
        let counts_src = "type Counts = Map[String, Int] where MinLength(1) && MaxLength(4)\ntype Cart = { counts: Counts }";
        let (_, cdefs) = published(counts_src, "Cart", false);
        let counts = &cdefs["Counts"];
        assert_eq!(counts["type"], "array");
        assert_eq!(
            (&counts["minItems"], &counts["maxItems"]),
            (&json!(1), &json!(4))
        );
        assert!(
            counts["description"]
                .as_str()
                .unwrap()
                .contains("at most 4 entries")
        );
        let (_, pdefs) = published(counts_src, "Cart", true);
        let plain = &pdefs["Counts"];
        assert_eq!(plain["type"], "object");
        assert_eq!(
            (&plain["minProperties"], &plain["maxProperties"]),
            (&json!(1), &json!(4))
        );
        assert!(plain.get("minItems").is_none());
    }

    /// #3806: the bound a generic record declares on a collection field holds at every instantiation.
    #[test]
    fn a_generic_records_bounded_collection_field_is_bounded_at_every_instantiation() {
        let (root, defs) = published(
            "type Crate[T] = { more: List[T] where MaxLength(2), tag: T }\ntype Holder = { c: Crate[Int] }",
            "Holder",
            false,
        );
        let _ = root;
        let crate_def = defs
            .values()
            .find(|d| d["properties"].get("more").is_some())
            .expect("the instantiation");
        assert_eq!(crate_def["properties"]["more"]["maxItems"], 2);
        assert_eq!(crate_def["properties"]["more"]["type"], "array");
    }

    /// #3806: an inline bound on a field sits beside the field's schema; on a named collection it
    /// sits beside the `$ref`; an unbounded collection is written exactly as before.
    #[test]
    fn an_inline_bound_sits_beside_the_field_and_an_unbounded_list_is_unchanged() {
        let (_, defs) = published(
            "type Lines = List[Int]\n\
             type Named = List[Int] where MaxLength(9)\n\
             type Cart = { xs: List[Int] where MinLength(1), named: Named where MinLength(2), free: List[Int] }",
            "Cart",
            false,
        );
        let cart = &defs["Cart"]["properties"];
        assert_eq!(cart["xs"]["minItems"], 1);
        assert_eq!(cart["xs"]["type"], "array");
        // A named collection is a `$ref`; the field's own bound is beside it, in `allOf`.
        assert_eq!(cart["named"]["minItems"], 2);
        assert_eq!(
            cart["named"]["allOf"],
            json!([{ "$ref": "#/components/schemas/Named" }])
        );
        assert_eq!(
            cart["free"],
            json!({"type": "array", "items": {"type": "integer"}})
        );
    }
}
