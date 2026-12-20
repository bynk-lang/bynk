//! #5191: checking the value a typed `seed` writes against a stored field's structural type.
//!
//! The lock records each field's type structurally (`StructTy`: names erased, refinements stripped),
//! so a case has no type to name the value by; it writes the *literal* the stored JSON would hold:
//!
//! | stored type | written as |
//! |---|---|
//! | `String` `Int` `Float` `Bool` | the literal (`-1` for a negative number) |
//! | `Option[T]` / `Result[T, E]` | `None`, `Some(v)` / `Ok(v)`, `Err(e)` |
//! | `List[T]` | `[a, b]`, or `List.empty()` |
//! | `Set[T]` | `Set.of([a, b])`, or `Set.empty()` |
//! | `Map[K, V]` | `Map.of([{ key: k, value: v }])` (an entry is `MapEntry { … }` too), or `Map.empty()` |
//! | a record | `{ field: value, … }`, every field by its wire name |
//! | a sum | `Variant` (no payload) or `Variant { field: value, … }`, by the variant's wire name |
//!
//! A bare variant name is resolved against the expected sum, never against the scope, so it wins over
//! a binding of the same name. Anything computed (a name, a call, an operator, an interpolation) is
//! `bynk.test.seed_not_a_literal`: the value is read at compile time, and the lock says what it is.
//! A leaf the case cannot write a literal of (`Duration`, `Instant`, `Bytes`, `Decimal`, `()`, a type
//! the lock holds only by name) is `bynk.test.seed_unsupported_type`.

use bynk_syntax::ast::{BaseType, ExprKind, UnaryOp};

use crate::struct_ty::{StructTy, Variant};

use super::*;

/// Why a seed cannot write a value of this type, if some leaf of it has no literal.
pub(super) fn unsupported_leaf(ty: &StructTy) -> Option<String> {
    match ty {
        StructTy::Base(BaseType::String | BaseType::Int | BaseType::Float | BaseType::Bool) => None,
        StructTy::Base(b) => Some(format!("a `{}`", b.name())),
        StructTy::Unit => Some("a `()`".to_string()),
        StructTy::Named(n) => Some(format!("`{n}`, which the lock records by name only")),
        StructTy::Back(_) => None,
        StructTy::List(t) | StructTy::Set(t) | StructTy::Option(t) => unsupported_leaf(t),
        StructTy::Result(a, b) | StructTy::Map(a, b) => {
            unsupported_leaf(a).or_else(|| unsupported_leaf(b))
        }
        StructTy::Record(fields) => fields.iter().find_map(|(_, t)| unsupported_leaf(t)),
        StructTy::Sum { variants, .. } => variants
            .iter()
            .flat_map(|v| v.payload.iter())
            .find_map(|(_, t)| unsupported_leaf(t)),
        StructTy::Generic(head, _) => unsupported_leaf(head),
    }
}

/// Check one value against its stored type, recording on each variant node the discriminator the
/// emitter writes it under.
pub(super) fn check_value(expr: &Expr, ty: &StructTy, ctx: &mut Ctx) {
    Walk { stack: Vec::new() }.value(expr, ty, ctx);
}

struct Walk<'a> {
    /// The records and sums being checked, innermost last: what a `@N` points back into.
    stack: Vec<&'a StructTy>,
}

impl<'a> Walk<'a> {
    fn value(&mut self, expr: &Expr, ty: &'a StructTy, ctx: &mut Ctx) {
        if let ExprKind::Paren(inner) = &expr.kind {
            return self.value(inner, ty, ctx);
        }
        if !literal_form(expr, ty) {
            ctx.errors.push(
                CompileError::new(
                    "bynk.test.seed_not_a_literal",
                    expr.span,
                    format!(
                        "a typed `seed` takes a literal value, and {} is computed",
                        found(expr)
                    ),
                )
                .with_note(format!(
                    "write out the value the field stores, a `{}`, as a literal",
                    describe(ty)
                )),
            );
            return;
        }
        match ty {
            StructTy::Base(b) => self.base(expr, *b, ctx),
            StructTy::Option(t) => match &expr.kind {
                ExprKind::None => {}
                ExprKind::Some(v) => self.value(v, t, ctx),
                _ => mismatch(expr, ty, ctx),
            },
            StructTy::Result(t, e) => match &expr.kind {
                ExprKind::Ok(v) => self.value(v, t, ctx),
                ExprKind::Err(v) => self.value(v, e, ctx),
                _ => mismatch(expr, ty, ctx),
            },
            StructTy::List(t) => match collection_args(expr, "List") {
                Some(Elements::Empty) => {}
                None => match &expr.kind {
                    ExprKind::ListLit(items, ..) => {
                        items.iter().for_each(|i| self.value(i, t, ctx))
                    }
                    _ => mismatch(expr, ty, ctx),
                },
                Some(_) => mismatch(expr, ty, ctx),
            },
            StructTy::Set(t) => match collection_args(expr, "Set") {
                Some(Elements::Empty) => {}
                Some(Elements::Of(items)) => items.iter().for_each(|i| self.value(i, t, ctx)),
                None => mismatch(expr, ty, ctx),
            },
            StructTy::Map(k, v) => match collection_args(expr, "Map") {
                Some(Elements::Empty) => {}
                Some(Elements::Of(items)) => items.iter().for_each(|i| self.entry(i, k, v, ctx)),
                None => mismatch(expr, ty, ctx),
            },
            StructTy::Record(fields) => match &expr.kind {
                ExprKind::AnonRecord {
                    fields: written, ..
                } => {
                    self.stack.push(ty);
                    self.fields(expr, written, fields, "the record", ctx);
                    self.stack.pop();
                }
                _ => mismatch(expr, ty, ctx),
            },
            StructTy::Sum {
                discriminator,
                variants,
            } => self.sum(expr, ty, discriminator.as_deref(), variants, ctx),
            StructTy::Back(n) => match self.stack.len().checked_sub(*n).filter(|_| *n > 0) {
                Some(at) => {
                    // The enclosing type is checked afresh, from where it stood: what is inside it
                    // numbers its own back-references from there.
                    let target: &'a StructTy = self.stack[at];
                    let inner = self.stack.split_off(at);
                    self.value(expr, target, ctx);
                    self.stack.truncate(at);
                    self.stack.extend(inner);
                }
                None => unsupported(expr, "a recursive type the lock does not close", ctx),
            },
            StructTy::Generic(head, _) => self.value(expr, head, ctx),
            StructTy::Unit | StructTy::Named(_) => {
                if let Some(why) = unsupported_leaf(ty) {
                    unsupported(expr, &why, ctx);
                }
            }
        }
    }

    fn base(&mut self, expr: &Expr, base: BaseType, ctx: &mut Ctx) {
        let ok = match base {
            BaseType::String => matches!(expr.kind, ExprKind::StrLit(..)),
            BaseType::Bool => matches!(expr.kind, ExprKind::BoolLit(_)),
            BaseType::Int => number(expr, false),
            BaseType::Float => number(expr, true),
            other => {
                unsupported(expr, &format!("a `{}`", other.name()), ctx);
                return;
            }
        };
        if !ok {
            mismatch(expr, &StructTy::Base(base), ctx);
        }
    }

    /// One `{ key: k, value: v }` entry of a `Map.of([...])`.
    fn entry(&mut self, entry: &Expr, k: &'a StructTy, v: &'a StructTy, ctx: &mut Ctx) {
        let (ExprKind::AnonRecord { fields, .. } | ExprKind::RecordConstruction { fields, .. }) =
            &entry.kind
        else {
            ctx.errors.push(CompileError::new(
                "bynk.types.type_mismatch",
                entry.span,
                format!(
                    "a map entry is `{{ key: …, value: … }}`, but this is {}",
                    found(entry)
                ),
            ));
            return;
        };
        let mut seen: Vec<&str> = Vec::new();
        for f in fields {
            let name = f.name.name.as_str();
            let Some(value) = &f.value else { continue };
            let want = match name {
                "key" => k,
                "value" => v,
                _ => {
                    unknown_field(f, "a map entry", &["key", "value"], ctx);
                    continue;
                }
            };
            if seen.contains(&name) {
                duplicate(f, ctx);
                continue;
            }
            seen.push(name);
            self.value(value, want, ctx);
        }
        for want in ["key", "value"] {
            if !seen.contains(&want) {
                missing(entry, want, "the map entry", ctx);
            }
        }
    }

    /// The fields of a record or of a variant's payload.
    fn fields(
        &mut self,
        at: &Expr,
        written: &[FieldInit],
        shape: &'a [(String, StructTy)],
        what: &str,
        ctx: &mut Ctx,
    ) {
        let have: Vec<&str> = shape.iter().map(|(n, _)| n.as_str()).collect();
        let mut seen: Vec<&str> = Vec::new();
        for f in written {
            let name = f.name.name.as_str();
            let Some(value) = &f.value else { continue };
            match shape.iter().find(|(n, _)| n == name) {
                None => unknown_field(f, what, &have, ctx),
                Some(_) if seen.contains(&name) => duplicate(f, ctx),
                Some((_, ty)) => {
                    seen.push(name);
                    self.value(value, ty, ctx);
                }
            }
        }
        for want in have {
            if !seen.contains(&want) {
                missing(at, want, what, ctx);
            }
        }
    }

    fn sum(
        &mut self,
        expr: &Expr,
        ty: &'a StructTy,
        discriminator: Option<&str>,
        variants: &'a [Variant],
        ctx: &mut Ctx,
    ) {
        let (name, written) = match &expr.kind {
            ExprKind::Ident(id) => (id.name.as_str(), None),
            ExprKind::RecordConstruction {
                type_name, fields, ..
            } => (type_name.name.as_str(), Some(fields.as_slice())),
            ExprKind::Call { name, .. } => (name.name.as_str(), None),
            _ => return mismatch(expr, ty, ctx),
        };
        let Some(variant) = variants.iter().find(|v| v.name == name) else {
            let have: Vec<&str> = variants.iter().map(|v| v.name.as_str()).collect();
            ctx.errors.push(
                CompileError::new(
                    "bynk.test.seed_unknown_variant",
                    expr.span,
                    format!("the stored type has no variant `{name}`"),
                )
                .with_note(format!("its variants are: {}", have.join(", "))),
            );
            return;
        };
        ctx.callees.insert(
            expr.id,
            Callee::SeedVariant {
                discriminator: discriminator.map(str::to_string),
            },
        );
        match (&expr.kind, written) {
            (ExprKind::Call { .. }, _) => ctx.errors.push(
                CompileError::new(
                    "bynk.types.type_mismatch",
                    expr.span,
                    format!("write the payload of `{name}` by name, not by position"),
                )
                .with_note(payload_note(variant)),
            ),
            (_, None) if !variant.payload.is_empty() => ctx.errors.push(
                CompileError::new(
                    "bynk.test.seed_missing_field",
                    expr.span,
                    format!("the variant `{name}` carries a payload"),
                )
                .with_note(payload_note(variant)),
            ),
            (_, None) => {}
            (_, Some(fields)) => {
                self.stack.push(ty);
                self.fields(
                    expr,
                    fields,
                    &variant.payload,
                    &format!("the variant `{name}`"),
                    ctx,
                );
                self.stack.pop();
            }
        }
    }
}

/// `Variant { a: …, b: … }`, the spelling the note recommends.
fn payload_note(variant: &Variant) -> String {
    if variant.payload.is_empty() {
        format!("`{}` carries no payload: write it bare", variant.name)
    } else {
        let fields: Vec<String> = variant
            .payload
            .iter()
            .map(|(n, _)| format!("{n}: …"))
            .collect();
        format!("write `{} {{ {} }}`", variant.name, fields.join(", "))
    }
}

/// What a collection constructor was given.
enum Elements<'e> {
    Empty,
    Of(&'e [Expr]),
}

/// `Kind.empty()` or `Kind.of([...])`, read syntactically.
fn collection_args<'e>(expr: &'e Expr, kind: &str) -> Option<Elements<'e>> {
    let ExprKind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = &expr.kind
    else {
        return None;
    };
    if !matches!(&receiver.kind, ExprKind::Ident(id) if id.name == kind) {
        return None;
    }
    match (method.name.as_str(), args.as_slice()) {
        ("empty", []) => Some(Elements::Empty),
        ("of", [list]) => match &list.kind {
            ExprKind::ListLit(items, ..) => Some(Elements::Of(items)),
            _ => None,
        },
        _ => None,
    }
}

/// Whether the expression is one of the literal forms a seed value is written in, for this type.
fn literal_form(expr: &Expr, ty: &StructTy) -> bool {
    match &expr.kind {
        ExprKind::StrLit(..)
        | ExprKind::IntLit { .. }
        | ExprKind::FloatLit { .. }
        | ExprKind::BoolLit(_)
        | ExprKind::None
        | ExprKind::Some(_)
        | ExprKind::Ok(_)
        | ExprKind::Err(_)
        | ExprKind::ListLit(..)
        | ExprKind::AnonRecord { .. }
        | ExprKind::UnitLit
        | ExprKind::DecimalLit { .. }
        | ExprKind::DurationLit { .. } => true,
        ExprKind::UnaryOp(UnaryOp::Neg, inner) => number(inner, true) || number(inner, false),
        // A variant, bare or written by name, is a literal where a sum is expected.
        ExprKind::Ident(_) | ExprKind::RecordConstruction { .. } | ExprKind::Call { .. } => {
            sum_like(ty)
        }
        ExprKind::MethodCall { receiver, .. } => {
            ["List", "Set", "Map"]
                .iter()
                .any(|k| collection_args(expr, k).is_some())
                && matches!(&receiver.kind, ExprKind::Ident(_))
        }
        _ => false,
    }
}

/// Whether a value of this type is written as a variant.
fn sum_like(ty: &StructTy) -> bool {
    match ty {
        StructTy::Sum { .. } | StructTy::Back(_) => true,
        StructTy::Generic(head, _) => sum_like(head),
        _ => false,
    }
}

/// An integer literal (or, with `float`, a float literal), negated or not.
fn number(expr: &Expr, float: bool) -> bool {
    match &expr.kind {
        ExprKind::IntLit { .. } => !float,
        ExprKind::FloatLit { .. } => float,
        ExprKind::UnaryOp(UnaryOp::Neg, inner) => number(inner, float),
        _ => false,
    }
}

fn found(expr: &Expr) -> &'static str {
    match &expr.kind {
        ExprKind::StrLit(..) => "a string",
        ExprKind::IntLit { .. } | ExprKind::UnaryOp(..) => "an integer",
        ExprKind::FloatLit { .. } => "a float",
        ExprKind::BoolLit(_) => "a boolean",
        ExprKind::ListLit(..) => "a list",
        ExprKind::AnonRecord { .. } => "a record",
        ExprKind::None | ExprKind::Some(_) => "an option",
        ExprKind::Ok(_) | ExprKind::Err(_) => "a result",
        ExprKind::Ident(_) => "a name",
        ExprKind::Call { .. } | ExprKind::MethodCall { .. } => "a call",
        ExprKind::BinOp(..) => "an operation",
        ExprKind::InterpStr(_) => "an interpolated string",
        ExprKind::UnitLit => "`()`",
        ExprKind::RecordConstruction { .. } => "a variant",
        _ => "this expression",
    }
}

fn describe(ty: &StructTy) -> String {
    match ty {
        StructTy::Base(b) => b.name().to_string(),
        StructTy::Unit => "()".to_string(),
        StructTy::List(t) => format!("List[{}]", describe(t)),
        StructTy::Set(t) => format!("Set[{}]", describe(t)),
        StructTy::Option(t) => format!("Option[{}]", describe(t)),
        StructTy::Result(t, e) => format!("Result[{}, {}]", describe(t), describe(e)),
        StructTy::Map(k, v) => format!("Map[{}, {}]", describe(k), describe(v)),
        StructTy::Record(_) => "record".to_string(),
        StructTy::Sum { .. } => "sum".to_string(),
        StructTy::Back(_) | StructTy::Named(_) | StructTy::Generic(..) => "value".to_string(),
    }
}

fn mismatch(expr: &Expr, ty: &StructTy, ctx: &mut Ctx) {
    ctx.errors.push(CompileError::new(
        "bynk.types.type_mismatch",
        expr.span,
        format!("expected a `{}` here, found {}", describe(ty), found(expr)),
    ));
}

fn unsupported(expr: &Expr, why: &str, ctx: &mut Ctx) {
    ctx.errors.push(
        CompileError::new(
            "bynk.test.seed_unsupported_type",
            expr.span,
            format!("a typed `seed` cannot write {why}"),
        )
        .with_note("seed the whole record with `raw` instead"),
    );
}

fn unknown_field(f: &FieldInit, what: &str, have: &[&str], ctx: &mut Ctx) {
    ctx.errors.push(
        CompileError::new(
            "bynk.test.seed_unknown_field",
            f.name.span,
            format!("{what} has no field `{}`", f.name.name),
        )
        .with_note(format!("its fields are: {}", have.join(", "))),
    );
}

fn duplicate(f: &FieldInit, ctx: &mut Ctx) {
    ctx.errors.push(CompileError::new(
        "bynk.resolve.duplicate_field_init",
        f.name.span,
        format!("field `{}` is initialised more than once", f.name.name),
    ));
}

fn missing(at: &Expr, field: &str, what: &str, ctx: &mut Ctx) {
    ctx.errors.push(
        CompileError::new(
            "bynk.test.seed_missing_field",
            at.span,
            format!("{what} is missing the field `{field}`"),
        )
        .with_note(format!(
            "a typed seed writes every field; add `{field}: <value>`"
        )),
    );
}

/// The characters the lock's type strings cannot carry in a name (`struct_ty`'s terminators).
const STRUCTURAL: [char; 10] = [':', ',', '|', '(', ')', '[', ']', '{', '}', ' '];

/// A wire name or discriminator, reached from the agent's stored types as it is declared now, that
/// holds a structural character: the lock writes it unescaped, so a string holding one cannot be read
/// back as the shape it came from (`struct_ty`'s module doc). A seed of the agent is refused, and
/// points to `raw`. A name changed since the version the seed names is not caught here.
pub(super) fn ambiguous_wire_name(
    agent: &AgentDecl,
    types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut found = None;
    let mut refs: Vec<&TypeRef> = agent
        .store_fields
        .iter()
        .flat_map(|f| f.kind.args.iter())
        .collect();
    while let Some(t) = refs.pop() {
        match t {
            TypeRef::Named(id) => visit(&id.name, types, &mut seen, &mut refs, &mut found),
            TypeRef::App { name, args, .. } => {
                visit(&name.name, types, &mut seen, &mut refs, &mut found);
                refs.extend(args.iter());
            }
            TypeRef::Option(a, _) | TypeRef::List(a, _) | TypeRef::Set(a, _) => refs.push(a),
            TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
                refs.push(a);
                refs.push(b);
            }
            _ => {}
        }
        if found.is_some() {
            break;
        }
    }
    found
}

fn visit<'t>(
    name: &str,
    types: &'t std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
    seen: &mut std::collections::HashSet<String>,
    refs: &mut Vec<&'t TypeRef>,
    found: &mut Option<String>,
) {
    let Some(decl) = types.get(name) else { return };
    if !seen.insert(name.to_string()) {
        return;
    }
    let bad = |n: &str| n.contains(STRUCTURAL);
    let mut check = |n: String, what: &str| {
        if found.is_none() && bad(&n) {
            *found = Some(format!("{what} `{n}` of `{name}`"));
        }
    };
    match &decl.body {
        TypeBody::Record(r) => {
            for f in &r.fields {
                check(
                    f.wire_name().unwrap_or_else(|| f.name.name.clone()),
                    "the field",
                );
                refs.push(&f.type_ref);
            }
        }
        TypeBody::Sum(s) => {
            if let Some(d) = decl.discriminator() {
                check(d, "the discriminator");
            }
            for v in &s.variants {
                check(
                    v.wire_name().unwrap_or_else(|| v.name.name.clone()),
                    "the variant",
                );
                for p in &v.payload {
                    check(
                        p.wire_name().unwrap_or_else(|| p.name.name.clone()),
                        "the field",
                    );
                    refs.push(&p.type_ref);
                }
            }
        }
        TypeBody::RefinedCollection { shape, .. } => refs.push(shape),
        TypeBody::Refined { .. } | TypeBody::Opaque { .. } => {}
    }
}

/// Whether the lock's `@N` back-references in a field of these declared types cannot be trusted to
/// count the records and sums the checker walks. The lock numbers `@N` over every named type its
/// renderer expands: a refined collection (`type Forest = List[Tree] where …`) counts, though it leaves no
/// mark in the string, and a generic's arguments are rendered outside its body. A recursive type through
/// either is refused rather than risk reading `@N` as the wrong type, and a seed of it is written with
/// `raw`. Returns the type that makes it so.
pub(super) fn numbering_unsafe(
    args: &[TypeRef],
    types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut refs: Vec<&TypeRef> = args.iter().collect();
    while let Some(t) = refs.pop() {
        match t {
            TypeRef::Named(id) => {
                let Some(decl) = types.get(&id.name) else {
                    continue;
                };
                if !seen.insert(id.name.clone()) {
                    continue;
                }
                match &decl.body {
                    TypeBody::Record(r) => refs.extend(r.fields.iter().map(|f| &f.type_ref)),
                    TypeBody::Sum(s) => refs.extend(
                        s.variants
                            .iter()
                            .flat_map(|v| v.payload.iter().map(|p| &p.type_ref)),
                    ),
                    TypeBody::RefinedCollection { .. } => {
                        return Some(format!("the refined collection `{}`", id.name));
                    }
                    TypeBody::Refined { .. } | TypeBody::Opaque { .. } => {}
                }
            }
            TypeRef::App { name, .. } => return Some(format!("the generic `{}`", name.name)),
            TypeRef::Option(a, _) | TypeRef::List(a, _) | TypeRef::Set(a, _) => refs.push(a),
            TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
                refs.push(a);
                refs.push(b);
            }
            _ => {}
        }
    }
    None
}

/// Whether a structural type holds a `@N` back-reference.
pub(super) fn has_back(ty: &StructTy) -> bool {
    match ty {
        StructTy::Back(_) => true,
        StructTy::Base(_) | StructTy::Unit | StructTy::Named(_) => false,
        StructTy::List(t) | StructTy::Set(t) | StructTy::Option(t) => has_back(t),
        StructTy::Result(a, b) | StructTy::Map(a, b) => has_back(a) || has_back(b),
        StructTy::Record(fs) => fs.iter().any(|(_, t)| has_back(t)),
        StructTy::Sum { variants, .. } => variants
            .iter()
            .flat_map(|v| v.payload.iter())
            .any(|(_, t)| has_back(t)),
        StructTy::Generic(h, args) => has_back(h) || args.iter().any(has_back),
    }
}
