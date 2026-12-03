//! Named, length-refined collections (#3806, slice 2): the codec of `type Lines = List[Line]
//! where MaxLength(100)`.
//!
//! The instantiation codecs (`__deserialise_List_Line`) are keyed by element type, not by
//! declaration, so a bound has nowhere to attach there and they stay as they are (ADR
//! `collection-bounds-on-the-wire`). The named codec wraps one: it checks the shape, then the
//! count predicates against the wire array's length, and only then calls the instantiation's
//! element loop. A refusal is a `RefinementViolation` at the collection's own path with the
//! existing `ValidationRule`, and it comes before any element is decoded, so a refined element
//! never runs its own check for a collection already past its bound.

use std::sync::Arc;

use bynk_syntax::ast::{PredKind, TypeDecl, TypeRef};
use bynk_ts::{TsDecl, TsExpr, TsObjectEntry, TsStmt, TsType};

use crate::emitter::RuntimeUse;
use crate::ts_build::{
    and_expr, as_expr, block, call, const_, ident, if_, member, not_expr, ret, str_lit, strict_neq,
    typeof_expr,
};

use super::field::{emit_field_deserialise, serialise_field_expr};
use super::generics::is_string_key_ref;
use super::support::{
    DepthCodecs, array_shape_guard, depth_for, depth_guard_decode, depth_guard_encode,
    deserialise_params, serialise_params,
};
use super::{Qual, qual_type};

/// The `[serialise, deserialise]` pair of a named refined collection. `shape` is its collection
/// type, `preds` its length predicates in declaration order.
pub(super) fn emit_refined_collection(
    name: &str,
    decl: &TypeDecl,
    types: &std::collections::HashMap<String, Arc<TypeDecl>>,
    qual: &Qual,
    codecs: &DepthCodecs,
    ru: &RuntimeUse,
) -> Vec<TsDecl> {
    let bynk_syntax::ast::TypeBody::RefinedCollection {
        shape, refinement, ..
    } = &decl.body
    else {
        unreachable!("emit_refined_collection is only called for a RefinedCollection")
    };
    let ty = qual_type(qual, name);
    let depth = depth_for(codecs, name, true);
    let preds: Vec<&PredKind> = refinement
        .as_ref()
        .map(|r| {
            bynk_syntax::ast::in_check_order(&r.predicates, |p| &p.kind)
                .into_iter()
                .map(|p| &p.kind)
                .collect()
        })
        .unwrap_or_default();

    // The value is the named type; its base is the same collection, so the instantiation's
    // serialiser takes it as it stands.
    let mut serialise_body = Vec::new();
    if depth.is_some() {
        serialise_body.push(depth_guard_encode());
    }
    serialise_body.push(ret(serialise_field_expr(shape, &ident("value"), depth, ru)));
    let serialise = TsDecl::Export(Box::new(TsDecl::Function {
        name: ["__serialise_", name].concat(),
        generics: Vec::new(),
        params: serialise_params(TsType::named(ty.clone()), depth),
        return_type: Some(TsType::named("__JsonValue")),
        body: serialise_body,
        is_async: false,
        inline: false,
    }));

    let mut body: Vec<TsStmt> = depth.iter().map(|_| depth_guard_decode()).collect();
    body.extend(count_checks(name, shape, &preds, types));
    // The element loop is the instantiation's own codec, reached through the field-decoding path
    // that names it, so its path and depth handling are exactly a field of that type's.
    body.extend(emit_field_deserialise(
        "c",
        shape,
        &ident("json"),
        &ident("path"),
        depth,
        ru,
    ));
    body.push(ret(call(
        ident("Ok"),
        vec![as_expr(ident("__c"), TsType::named(ty.clone()))],
    )));
    let deserialise = TsDecl::Export(Box::new(TsDecl::Function {
        name: ["__deserialise_", name].concat(),
        generics: Vec::new(),
        params: deserialise_params(depth),
        return_type: Some(TsType::named_with_args(
            "Result",
            vec![TsType::named(ty.clone()), TsType::named("__BoundaryError")],
        )),
        body,
        is_async: false,
        inline: false,
    }));
    vec![serialise, deserialise]
}

/// The shape guard, then one `RefinementViolation` per failed count predicate, over the wire
/// value's own count. A `List` or `Set` is a JSON array; a `Map` is an entries array, or, when
/// its key is a `String`, a plain-JSON object whose keys are counted after `JSON.parse` has
/// collapsed a repeated one. A shape that is neither falls through to the instantiation's own
/// guard, which reports the `StructuralMismatch`.
fn count_checks(
    name: &str,
    shape: &TypeRef,
    preds: &[&PredKind],
    types: &std::collections::HashMap<String, Arc<TypeDecl>>,
) -> Vec<TsStmt> {
    let target = CountTarget {
        field: name,
        json: &ident("json"),
        path: &ident("path"),
    };
    let array_known = !matches!(shape, TypeRef::Map(..));
    let mut out = Vec::new();
    if array_known {
        out.push(array_shape_guard());
    }
    out.extend(count_check_stmts(shape, preds, types, &target, array_known));
    out
}

/// What a count check reads and reports: the wire value, the path a violation is at, and the
/// `field` it names (the type's own name for a named collection, the field's for an inline one).
pub(super) struct CountTarget<'a> {
    pub(super) field: &'a str,
    pub(super) json: &'a TsExpr,
    pub(super) path: &'a TsExpr,
}

/// The count predicates over `target.json`, which is the wire value of a `List`, `Set` or `Map`
/// whose own codec has not run. `array_known` says the caller has already guarded the array shape
/// (so the checks stand bare); otherwise each is under the shape test it needs, and a value of
/// another shape is left for the codec's own guard to refuse.
pub(super) fn count_check_stmts(
    shape: &TypeRef,
    preds: &[&PredKind],
    types: &std::collections::HashMap<String, Arc<TypeDecl>>,
    target: &CountTarget<'_>,
    array_known: bool,
) -> Vec<TsStmt> {
    // A `List` or `Set` is an array; a `Map` has entries, and an object form for a `String` key.
    let (noun, object_form) = if let TypeRef::Map(key, ..) = shape {
        ("entries", is_string_key_ref(key, types))
    } else {
        ("elements", false)
    };
    let checks_over = |count: TsExpr| -> Vec<TsStmt> {
        preds
            .iter()
            .filter_map(|pred| {
                let (cond, msg) =
                    bynk_ts::collection_count_condition_and_message(pred, &count, noun)?;
                Some(if_(
                    not_expr(TsExpr::Paren(Box::new(cond))),
                    block(vec![violation(target, &msg, pred)]),
                ))
            })
            .collect()
    };
    let array_count = member(target.json.clone(), "length");
    let is_array = call(
        member(ident("globalThis.Array"), "isArray"),
        vec![target.json.clone()],
    );
    if !object_form {
        let checks = checks_over(array_count);
        return if array_known {
            checks
        } else {
            vec![if_(is_array, block(checks))]
        };
    }
    // `Array.isArray(json)` → the array's length; a non-null object → its key count.
    let is_object = and_expr(
        strict_eq_str(typeof_expr(target.json.clone()), "object"),
        strict_neq(target.json.clone(), TsExpr::Lit(bynk_ts::TsLit::Null)),
    );
    let key_count = member(
        call(
            member(ident("globalThis.Object"), "keys"),
            vec![target.json.clone()],
        ),
        "length",
    );
    vec![TsStmt::if_else_same_line_stmt(
        is_array,
        block(checks_over(array_count)),
        if_(is_object, block(checks_over(key_count))),
        None,
    )]
}

/// #3806, slice 5: the length predicates of a `Bytes` over `target.json`, the wire value of a
/// `Bytes`, before it is decoded. A `Bytes` is a base64 string whose octet count follows from its
/// length and trailing `=` count (`__bynkBase64OctetCount`), so an oversized upload is refused
/// without decoding a single octet. A value that is not a string, or a string whose length is no
/// multiple of four, is left for the decoder to refuse as the `StructuralMismatch` it is.
///
/// `if (typeof json === "string") { const __octets = __bynkBase64OctetCount(json); if (__octets
/// !== null) { if (!(__octets <= n)) { return Err({ … }) } } }`.
pub(super) fn bytes_count_check_stmts(
    preds: &[&PredKind],
    target: &CountTarget<'_>,
    string_known: bool,
) -> Vec<TsStmt> {
    let count = ident("__octets");
    let checks: Vec<TsStmt> = preds
        .iter()
        .filter_map(|pred| {
            let (cond, msg) =
                bynk_ts::collection_count_condition_and_message(pred, &count, "octets")?;
            Some(if_(
                not_expr(TsExpr::Paren(Box::new(cond))),
                block(vec![violation(target, &msg, pred)]),
            ))
        })
        .collect();
    if checks.is_empty() {
        return Vec::new();
    }
    let mut inner = vec![
        const_(
            "__octets",
            call(ident("__bynkBase64OctetCount"), vec![target.json.clone()]),
        ),
        if_(
            strict_neq(count.clone(), TsExpr::Lit(bynk_ts::TsLit::Null)),
            block(checks),
        ),
    ];
    // The caller has already refused a non-string (`string_known`): the checks stand bare.
    if string_known {
        return vec![block(inner)];
    }
    vec![if_(
        strict_eq_str(typeof_expr(target.json.clone()), "string"),
        block(std::mem::take(&mut inner)),
    )]
}

fn strict_eq_str(left: TsExpr, text: &str) -> TsExpr {
    crate::ts_build::strict_eq(left, str_lit(text))
}

/// `return Err({ kind: "RefinementViolation", path, violation: { field, message, rule, value } })`.
fn violation(target: &CountTarget<'_>, msg: &str, pred: &PredKind) -> TsStmt {
    ret(call(
        ident("Err"),
        vec![TsExpr::object_entries(vec![
            TsObjectEntry::prop("kind".to_string(), str_lit("RefinementViolation")),
            TsObjectEntry::prop("path".to_string(), target.path.clone()),
            TsObjectEntry::prop(
                "violation".to_string(),
                TsExpr::object(vec![
                    ("field".to_string(), str_lit(target.field)),
                    (
                        "message".to_string(),
                        TsExpr::Lit(bynk_ts::TsLit::Str(msg.to_string())),
                    ),
                    ("rule".to_string(), bynk_ts::pred_rule_expr(pred)),
                    ("value".to_string(), target.json.clone()),
                ]),
            ),
        ])],
    ))
}
