//! Which types are `Ord`, and the checks that need it. Constrained generics
//! slice 1 (#2660; the model is the track's Q2/Q5 in
//! `design/archive/retired-tracks.md`).
//!
//! `Ord` is a declared, structural property. A type is `Ord` when it is one of:
//!
//! - `Int`, `Float`, `String`, `Duration`, `Instant` or `Bytes`, or a refined type
//!   over one of them (a refinement is visible everywhere, so it needs no
//!   declaration);
//! - `Option[T]` or `List[T]` with `T` `Ord`;
//! - a record, sum, enum or opaque type that declares `derives Ord`, and, when it
//!   is generic, whose type arguments are `Ord`;
//! - a type parameter declared `T: Ord` (checked separately: see
//!   `super::equality::require_ord_vars`).
//!
//! `Bool`, `Result`, `Map`, `Set`, functions and held resources are not `Ord`.
//!
//! `derives Ord` makes declaration order meaningful: a record orders by its fields
//! in declaration order, a sum by variant declaration order and then by payload.
//! That is why `Ord` is opt-in (Q2) while `Eq` is automatic.
//!
//! `Query`'s `sortBy`/`min`/`max` take any `Ord` key too (#2787); a `Query` is
//! evaluated in memory, so there is no storage path that needs a base-type key.

use std::collections::HashMap;
use std::sync::Arc;

use bynk_syntax::ast::{BaseType, Expr, FnDecl, FnName, Ident, TypeBody, TypeDecl, TypeRef};
use bynk_syntax::error::{Applicability, CompileError};
use bynk_syntax::span::Span;

use super::equality::{has_ord, require_ord_vars};
use super::{Ctx, NamedKind, Ty, TyId};

/// Why a type is not `Ord`: the first offending part found.
pub(crate) struct NotOrd {
    /// The offending part, as the author would write it.
    pub part: String,
    /// The user-declared type that lacks `derives Ord`, when that is the cause.
    pub decl: Option<Arc<TypeDecl>>,
}

/// Whether a base type is `Ord`.
fn base_is_ord(b: BaseType) -> bool {
    !matches!(b, BaseType::Bool)
}

/// The first part of `ty` that is not `Ord`, or `None` when `ty` is `Ord` all the
/// way down. A type variable counts as `Ord` here: whether the enclosing
/// function declared the bound is `require_ord_vars`'s question.
pub(crate) fn not_orderable(ty: TyId, ctx: &Ctx) -> Option<NotOrd> {
    let tys = ctx.tys;
    match &*tys.get(ty) {
        Ty::Base(b) if base_is_ord(*b) => None,
        Ty::Var(_) => None,
        Ty::Option(t) | Ty::List(t) => not_orderable(*t, ctx),
        Ty::Named {
            name, kind, args, ..
        } => {
            match kind {
                NamedKind::Refined(b) => {
                    if !base_is_ord(*b) {
                        return Some(NotOrd {
                            part: tys.display(ty),
                            decl: None,
                        });
                    }
                }
                // #3806: a refined collection orders only if it derives `Ord`, as a record does.
                NamedKind::Record
                | NamedKind::Sum
                | NamedKind::Opaque(_)
                | NamedKind::RefinedCollection => {
                    let decl = ctx.input.types.get(name);
                    if !decl.is_some_and(|d| has_ord(&d.derives)) {
                        return Some(NotOrd {
                            part: tys.display(ty),
                            decl: decl.cloned(),
                        });
                    }
                }
            }
            args.iter().find_map(|a| not_orderable(*a, ctx))
        }
        _ => Some(NotOrd {
            part: tys.display(ty),
            decl: None,
        }),
    }
}

/// What a use of `Ord` is for, which decides the diagnostic's wording and code.
pub(crate) enum OrdSite<'a> {
    /// A comparison operator (`<`, `<=`, `>`, `>=`).
    Operator(&'a str),
    /// A `List` or `Query` ordering kernel's key (`sortBy`, `min`, `max`).
    Key(&'a str),
    /// #3962: a keyless `List` ordering kernel (`sort()`, `min()`, `max()`), which
    /// orders the element itself.
    Element(&'a str),
    /// #3955: the receiver of `a.compare(b)`.
    Receiver(&'a str),
    /// A call to an `Ord`-bounded callee: `callee` requires `param: Ord`.
    Call { callee: &'a str, param: &'a str },
}

/// Check that `ty` can be ordered at `span`: every concrete part is `Ord`
/// ([`not_orderable`]) and every type parameter in it is declared `Ord`
/// (`require_ord_vars`). Reports and returns `false` otherwise.
pub(crate) fn check_ord(ctx: &mut Ctx, ty: TyId, span: Span, site: &OrdSite) -> bool {
    if let Some(blocker) = not_orderable(ty, ctx) {
        report_not_orderable(ctx, ty, span, site, blocker);
        return false;
    }
    let clause = match site {
        OrdSite::Operator(op) => format!("operator `{op}` orders values of this type"),
        OrdSite::Key(method) => format!("`{method}` orders by this key"),
        OrdSite::Element(method) => format!("`{method}` orders the elements"),
        OrdSite::Receiver(method) => format!("`{method}` orders its receiver"),
        OrdSite::Call { callee, param } => format!("`{callee}` requires `{param}: Ord`"),
    };
    require_ord_vars(ctx, ty, span, &clause)
}

fn report_not_orderable(ctx: &mut Ctx, ty: TyId, span: Span, site: &OrdSite, blocker: NotOrd) {
    let tys = ctx.tys;
    let shown = ty.display(tys);
    let (code, message) = match site {
        OrdSite::Operator(op) => (
            "bynk.types.not_orderable",
            format!("operator `{op}` needs an orderable type, but `{shown}` is not"),
        ),
        OrdSite::Key(method) => (
            "bynk.types.key_not_orderable",
            format!("`{method}` needs an orderable key, but the key function returns `{shown}`"),
        ),
        OrdSite::Element(method) => (
            "bynk.types.not_orderable",
            format!("`{method}` needs an orderable element type, but `{shown}` is not"),
        ),
        OrdSite::Receiver(method) => (
            "bynk.types.not_orderable",
            format!("`{method}` needs an orderable receiver, but `{shown}` is not"),
        ),
        OrdSite::Call { callee, param } => (
            "bynk.types.not_orderable",
            format!("`{callee}` requires `{param}: Ord`, but this call makes `{param}` `{shown}`"),
        ),
    };
    let mut err = CompileError::new(code, span, message);
    match &blocker.decl {
        Some(decl) => {
            err = err.with_note(format!(
                "`{}` does not declare `derives Ord`; declaring it orders the type by declaration order (fields, then variants), so reordering the declaration changes the order",
                decl.name.name
            ));
            // The edit lands in the declaring file; a suggestion for a type
            // declared elsewhere would render against the wrong source.
            if decl.span.file == span.file {
                let end = decl.span.end;
                err = err.with_suggestion(
                    format!("add `derives Ord` to `{}`", decl.name.name),
                    vec![(
                        Span::new_in(decl.span.file, end, end),
                        " derives Ord".to_string(),
                    )],
                    Applicability::MaybeIncorrect,
                );
            }
        }
        None => {
            err = err.with_note(format!(
                "`{}` is not orderable; orderable types are `Int`, `Float`, `Decimal`, `String`, `Duration`, `Instant`, `Bytes`, `Option` and `List` of an orderable type, refined types over them, and types that declare `derives Ord`",
                blocker.part
            ));
        }
    }
    ctx.errors.push(err);
}

// -- `derives` validation (declaration side) --

/// Whether a declared field type is `Ord`, with the declaring type's own
/// parameters `params` taken as `Ord`.
/// Returns the first offending part, rendered as written.
pub(crate) fn typeref_not_ord(
    t: &TypeRef,
    params: &[&str],
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Option<String> {
    match t {
        TypeRef::Base(b, _) => (!base_is_ord(*b)).then(|| super::equality::render(t)),
        TypeRef::Option(a, _) | TypeRef::List(a, _) => typeref_not_ord(a, params, types),
        TypeRef::Named(id) if params.contains(&id.name.as_str()) => None,
        TypeRef::Named(id) => named_not_ord(&id.name, &[], t, params, types),
        TypeRef::App { name, args, .. } => named_not_ord(&name.name, args, t, params, types),
        _ => Some(super::equality::render(t)),
    }
}

fn named_not_ord(
    name: &str,
    args: &[TypeRef],
    whole: &TypeRef,
    params: &[&str],
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Option<String> {
    let Some(decl) = types.get(name) else {
        // An unresolved name is reported by the resolver, not here.
        return None;
    };
    match &decl.body {
        TypeBody::Refined { base, .. } => {
            if !base_is_ord(*base) {
                return Some(super::equality::render(whole));
            }
        }
        _ => {
            if !has_ord(&decl.derives) {
                return Some(super::equality::render(whole));
            }
        }
    }
    args.iter().find_map(|a| typeref_not_ord(a, params, types))
}

/// `derives` validation for one type declaration: unknown names, the automatic
/// ones, and, for `Ord`, that every field and payload is `Ord`.
pub(crate) fn check_derives(
    decl: &TypeDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    errors: &mut Vec<CompileError>,
) {
    for (i, d) in decl.derives.iter().enumerate() {
        match d.name.as_str() {
            "Ord" => {}
            "Eq" | "Key" | "Codable" => errors.push(derives_automatic(decl, i, d)),
            other => errors.push(
                CompileError::new(
                    "bynk.generics.unknown_constraint",
                    d.span,
                    format!(
                        "`{other}` is not a constraint a type can derive (type `{}`)",
                        decl.name.name
                    ),
                )
                .with_note("a type can derive `Ord`; `Eq`, `Key` and `Codable` hold automatically"),
            ),
        }
    }
    if !has_ord(&decl.derives) {
        return;
    }
    let params: Vec<&str> = decl
        .type_params
        .iter()
        .map(|p| p.name.name.as_str())
        .collect();
    // A recursive reference with different arguments (`Nest[List[T]]` inside
    // `Nest[T]`) would need a comparator per nesting depth, so it has none.
    let all_fields: Vec<(&str, &TypeRef, Span)> = match &decl.body {
        TypeBody::Record(r) => r
            .fields
            .iter()
            .map(|f| (f.name.name.as_str(), &f.type_ref, f.type_ref.span()))
            .collect(),
        TypeBody::Sum(s) => s
            .variants
            .iter()
            .flat_map(|v| v.payload.iter())
            .map(|p| (p.name.name.as_str(), &p.type_ref, p.type_ref.span()))
            .collect(),
        _ => Vec::new(),
    };
    for (field, t, span) in all_fields {
        if irregular_self_reference(t, decl, &params) {
            errors.push(
                CompileError::new(
                    "bynk.types.derives_field_not_orderable",
                    span,
                    format!(
                        "`{}` derives `Ord`, but field `{field}` refers to `{}` with different type arguments",
                        decl.name.name, decl.name.name
                    ),
                )
                .with_note("a recursive reference in a type that derives `Ord` must repeat the type's own parameters unchanged"),
            );
        }
    }
    let mut fail = |what: String, part: String, span: Span| {
        errors.push(
            CompileError::new(
                "bynk.types.derives_field_not_orderable",
                span,
                format!(
                    "`{}` derives `Ord`, but {what} has type `{part}`, which is not orderable",
                    decl.name.name
                ),
            )
            .with_note("every field and payload of a type that derives `Ord` must itself be `Ord`"),
        );
    };
    match &decl.body {
        TypeBody::Record(r) => {
            for f in &r.fields {
                if let Some(part) = typeref_not_ord(&f.type_ref, &params, types) {
                    fail(format!("field `{}`", f.name.name), part, f.type_ref.span());
                }
            }
        }
        TypeBody::Sum(s) => {
            for v in &s.variants {
                for p in &v.payload {
                    if let Some(part) = typeref_not_ord(&p.type_ref, &params, types) {
                        fail(
                            format!(
                                "`{}.{}`'s field `{}`",
                                decl.name.name, v.name.name, p.name.name
                            ),
                            part,
                            p.type_ref.span(),
                        );
                    }
                }
            }
        }
        TypeBody::Opaque {
            base, base_span, ..
        } => {
            if !base_is_ord(*base) {
                fail(
                    "its representation".to_string(),
                    base.name().to_string(),
                    *base_span,
                );
            }
        }
        // #3806: a named collection is orderable exactly when the collection it names is.
        TypeBody::RefinedCollection {
            shape, shape_span, ..
        } => {
            if let Some(part) = typeref_not_ord(shape, &params, types) {
                fail("its representation".to_string(), part, *shape_span);
            }
        }
        // A refined type is `Ord` over an orderable base without declaring it.
        TypeBody::Refined { .. } => {}
    }
}

fn derives_automatic(decl: &TypeDecl, index: usize, d: &Ident) -> CompileError {
    let mut err = CompileError::new(
        "bynk.types.derives_automatic",
        d.span,
        format!(
            "`{}` holds for `{}` automatically; there is nothing to derive",
            d.name, decl.name.name
        ),
    )
    .with_note("only `Ord` is opted into with `derives`");
    // Remove the name; when it is the only one, the whole clause goes too.
    let names = &decl.derives;
    let edit = if names.len() == 1 {
        // `<body> derives Eq` -> `<body>`: the keyword through the name, and the
        // one separator before it.
        let kw = decl.derives_kw.unwrap_or(d.span);
        (
            Span::new_in(d.span.file, kw.start.saturating_sub(1), d.span.end),
            String::new(),
        )
    } else if index + 1 < names.len() {
        (
            Span::new_in(d.span.file, d.span.start, names[index + 1].span.start),
            String::new(),
        )
    } else {
        (
            Span::new_in(d.span.file, names[index - 1].span.end, d.span.end),
            String::new(),
        )
    };
    err = err.with_suggestion(
        format!("remove `{}`", d.name),
        vec![edit],
        Applicability::MachineApplicable,
    );
    err
}

// -- witnesses --

/// The type parameters of `f` that take a comparator witness, in witness order
/// (DECISION D): the receiver type's parameters first, in the type's declaration
/// order, then the function's own, in declaration order. A parameter is a witness
/// parameter when declared `Ord` inline (`T: Ord`), in a `where` entry, or, for
/// a receiver parameter, on the type (`type Sorted[T: Ord]`). The emitter adds
/// one trailing parameter per name, and every call site passes one argument per
/// name, so this order is the contract between them; it is not part of the
/// published ABI.
pub fn witness_params(f: &FnDecl, types: &HashMap<String, Arc<TypeDecl>>) -> Vec<String> {
    let where_ord = |name: &str| {
        f.where_bounds
            .iter()
            .any(|wb| wb.param.name == name && has_ord(&wb.bounds))
    };
    let mut out = Vec::new();
    if let FnName::Method { type_name, .. } = &f.name
        && let Some(decl) = types.get(&type_name.name)
    {
        for tp in &decl.type_params {
            if has_ord(&tp.bounds) || where_ord(&tp.name.name) {
                out.push(tp.name.name.clone());
            }
        }
    }
    for tp in &f.type_params {
        if has_ord(&tp.bounds) || where_ord(&tp.name.name) {
            out.push(tp.name.name.clone());
        }
    }
    out
}

/// Whether `t` mentions the declaration's own name applied to anything but its
/// own parameters, in order.
fn irregular_self_reference(t: &TypeRef, decl: &TypeDecl, params: &[&str]) -> bool {
    match t {
        TypeRef::Option(a, _) | TypeRef::List(a, _) => irregular_self_reference(a, decl, params),
        TypeRef::App { name, args, .. } => {
            let same = args.len() == params.len()
                && args
                    .iter()
                    .zip(params)
                    .all(|(a, p)| matches!(a, TypeRef::Named(id) if id.name == *p));
            (name.name == decl.name.name && !same)
                || args
                    .iter()
                    .any(|a| irregular_self_reference(a, decl, params))
        }
        _ => false,
    }
}

// -- `compare` (#3955) --

/// The `Ordering` of `bynk.ordering`, when it is in scope. A type of the unit's
/// own that is called `Ordering` is not it: `compare` and `sortWith` produce the
/// first-party runtime values, so only the declaration from that unit counts.
pub(crate) fn ordering_ty(ctx: &Ctx) -> Option<TyId> {
    let decl = ctx
        .input
        .types
        .get("Ordering")
        .filter(|d| crate::resolver::is_prelude_type(d))?;
    Some(super::named_ty(decl, ctx.tys))
}

/// #3955: `a.compare(b)`, on every `Ord` receiver, answers an `Ordering`.
///
/// `None` means the call is not this method (a type that declares its own
/// `compare`, or no `Ordering` in scope) and ordinary dispatch carries on;
/// `Some(result)` is the checked call, recorded as a [`KernelOp::Ord`] by the
/// caller.
pub(crate) fn check_compare_method(
    recv_ty: TyId,
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    if let Ty::Named { name, .. } = &*ctx.tys.get(recv_ty)
        && (ctx.input.agents.contains_key(name)
            || ctx
                .input
                .methods
                .get(name)
                .is_some_and(|t| t.instance.contains_key(&method.name)))
    {
        return None;
    }
    let Some(ordering) = ordering_ty(ctx) else {
        // No `bynk.ordering` to answer with: a type of the unit's own named `Ordering` is not it.
        // Say so for a receiver that would otherwise be orderable.
        if not_orderable(recv_ty, ctx).is_none() {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                "`compare` answers an `Ordering` from `bynk.ordering`, which is not in scope here"
                    .to_string(),
            ).with_note(
                "a type of your own named `Ordering` hides it; rename yours to use the `Ordering` of `bynk.ordering`",
            ));
            for a in args {
                let _ = super::type_of(a, None, ctx);
            }
            return Some(None);
        }
        return None;
    };
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`compare` takes 1 argument, got {}", args.len()),
        ));
        for a in args {
            let _ = super::type_of(a, None, ctx);
        }
        return Some(None);
    }
    super::calls::check_arg(&args[0], recv_ty, "the `compare` argument", ctx);
    if !check_ord(ctx, recv_ty, span, &OrdSite::Receiver("compare")) {
        return Some(None);
    }
    Some(Some(ordering))
}
