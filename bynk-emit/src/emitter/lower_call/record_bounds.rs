//! #4905, #4921: a record's inline field bounds where it is built.
//!
//! A refinement on a record field (`qty: Int where Positive`) was enforced only where a wire codec
//! runs: the Workers decode of a request or a delivery (#1969). A record built by a literal, or
//! published as an event (`Events.emit[E](event)`), could break its own declared bound, and only a
//! Workers consumer's decode noticed.
//!
//! Two places now check a bound where the value is made:
//!
//! - **A record literal** (`R { q: v }`, or a spread's overrides `R { ..r, q: v }`). A literal value
//!   is checked by the checker (`bynk.refine.literal_violates`) and costs nothing here; every other
//!   value is checked as the record is built (#4921).
//! - **`Events.emit`**, where the event is not itself a literal, so each bounded field is checked
//!   (#4905).
//!
//! A violation throws, so the handler faults (and, release at commit, emits nothing). The fault
//! carries the decode's `RefinementViolation` shape and rule tag: `kind`, `path` (the decode's own
//! format, `.<field>`, relative to the record being built) and `violation: { field, message, rule,
//! value }`; the type is named in the error's message.
//!
//! Only a field's own inline refinement on a scalar or a collection is checked (a collection's is
//! its length bound, counted as `.length` or `.size`, #3806). A value of a named refined type is
//! valid by construction (its `.of` is the only way to make one) and has no inline bound to check;
//! a field the literal leaves out takes its default, which the declaration already validated; and a value decoded from the wire
//! never passes through a construction, the decode having checked it.
//!
//! Which fields still need a check is decided by [`bynk_check::checker::field_bound`], the function
//! the checker refuses a literal with. The emitter discharges a field only on its `Satisfied`
//! answer; any other answer that has a bound is checked, so a disagreement can only add a check.

use std::collections::HashMap;
use std::sync::Arc;

use bynk_check::checker::{FieldBound, field_bound};
use bynk_ts::{TsExpr, TsLit, TsStmt};

use super::super::lower_ctx::LowerCtx;
use super::super::{BaseType, FieldInit, PredKind, TypeBody, TypeDecl, TypeRef, in_check_order};
use crate::emitter::collection_count_of;
use crate::ts_build::{block, call, const_, ident, if_, member, not_expr, paren, str_lit};

/// What the fault calls `record`: an event if this unit declares one by that name, else a record.
pub(in crate::emitter) fn kind_of(record: &str, cx: &LowerCtx) -> &'static str {
    if cx.module.event_schema_versions.contains_key(record) {
        "event"
    } else {
        "record"
    }
}

/// What a bounded field's predicates apply to: a scalar, or the length of a collection.
enum Target {
    Scalar(BaseType),
    /// The collection's own shape (`List`, `Set` or `Map`), which says what its count reads.
    Collection(TypeRef),
}

/// One bounded field of a record: its name, its predicates and what they apply to.
struct Bound {
    field: String,
    predicates: Vec<PredKind>,
    target: Target,
}

/// #3806: the `List`, `Set` or `Map` a field of type `r` holds, written or through a named refined
/// collection.
fn field_collection(r: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> Option<TypeRef> {
    match r {
        TypeRef::List(..) | TypeRef::Set(..) | TypeRef::Map(..) => Some(r.clone()),
        TypeRef::Named(id) => match types.get(&id.name).map(|t| &t.body) {
            Some(TypeBody::RefinedCollection { shape, .. }) => Some(shape.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// The scalar a field's inline predicates apply to: the written base type, or the base of the
/// named refined type it names. `None` for anything else (an `Option`, a collection, a record).
fn field_base(r: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> Option<BaseType> {
    if let TypeRef::Base(b, _) = r {
        return Some(*b);
    }
    if let TypeRef::Named(id) = r
        && let Some(TypeBody::Refined { base, .. }) = types.get(&id.name).map(|t| &t.body)
    {
        return Some(*base);
    }
    None
}

/// The fields of `record` that still need a run-time check. `values` are the fields the construction
/// writes (a literal's, or a spread's overrides): only those are considered, and one a literal
/// satisfies is discharged. `None` is a value that is not a literal construction at all (an event
/// being published), where every bounded field is considered.
fn bounds(
    record: &str,
    values: Option<&[FieldInit]>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Vec<Bound> {
    let Some(TypeBody::Record(r)) = types.get(record).map(|t| &t.body) else {
        return Vec::new();
    };
    r.fields
        .iter()
        .filter_map(|f| {
            let value = match values {
                None => None,
                Some(inits) => {
                    // A field the construction leaves out takes its default.
                    let init = inits.iter().find(|i| i.name.name == f.name.name)?;
                    init.value.as_ref()
                }
            };
            // Discharged (a literal that satisfies) or nothing to check; anything else is checked.
            if matches!(
                field_bound(f, value, types),
                FieldBound::Satisfied | FieldBound::Unbounded
            ) {
                return None;
            }
            let refinement = f.refinement.as_ref()?;
            let target = match field_base(&f.type_ref, types) {
                Some(base) => Target::Scalar(base),
                None => Target::Collection(field_collection(&f.type_ref, types)?),
            };
            let predicates: Vec<PredKind> = refinement
                .predicates
                .iter()
                .map(|p| p.kind.clone())
                .collect();
            (!predicates.is_empty()).then(|| Bound {
                field: f.name.name.clone(),
                predicates,
                target,
            })
        })
        .collect()
}

/// `built`, a value of the record `record`, checked against the bounds its fields still need, or
/// `built` itself when none does. `what` names the kind of record in the fault (`"event"`,
/// `"record"`). `(() => { const __p = built; …if (!(cond)) throw …; return __p; })()`.
pub(in crate::emitter) fn check_record(
    what: &str,
    record: &str,
    built: TsExpr,
    values: Option<&[FieldInit]>,
    cx: &mut LowerCtx,
) -> TsExpr {
    let types = cx.commons().default_scope(record);
    let bounds = bounds(record, values, types);
    if bounds.is_empty() {
        return built;
    }
    let mut body = vec![const_("__p", built)];
    for b in &bounds {
        // `__f_` keeps a field named `p` (or anything else) clear of the payload local `__p`.
        let local = ["__f_", b.field.as_str()].concat();
        body.push(const_(local.clone(), member(ident("__p"), b.field.clone())));
        match &b.target {
            Target::Scalar(base) => {
                // #2622: a `Decimal` violation reports its canonical text, not a `bigint`.
                let shown = if *base == BaseType::Decimal {
                    cx.runtime_use().note_decimal("__bynkDecimalToString");
                    call(ident("__bynkDecimalToString"), vec![ident(local.clone())])
                } else {
                    ident(local.clone())
                };
                for pred in in_check_order(&b.predicates, |p| p) {
                    let (cond, msg) =
                        super::super::pred_condition_and_message_for(pred, &local, Some(*base));
                    body.push(if_(
                        not_expr(paren(cond)),
                        block(vec![TsStmt::throw_stmt(
                            violation(what, record, &b.field, &msg, pred, shown.clone()),
                            None,
                        )]),
                    ));
                }
            }
            Target::Collection(shape) => {
                let (count, noun) = collection_count_of(shape, ident(local.clone()));
                for pred in in_check_order(&b.predicates, |p| p) {
                    let Some((cond, msg)) =
                        bynk_ts::collection_count_condition_and_message(pred, &count, noun)
                    else {
                        continue;
                    };
                    body.push(if_(
                        not_expr(paren(cond)),
                        block(vec![TsStmt::throw_stmt(
                            violation(what, record, &b.field, &msg, pred, ident(local.clone())),
                            None,
                        )]),
                    ));
                }
            }
        }
    }
    body.push(crate::ts_build::ret(ident("__p")));
    call(crate::ts_build::block_arrow(vec![], false, body), vec![])
}

/// `Object.assign(new Error("bynk: record R: field f <message>"), { kind, path, violation })`: the
/// decode's `RefinementViolation` as a thrown fault.
fn violation(
    what: &str,
    record: &str,
    field: &str,
    msg: &str,
    pred: &PredKind,
    value: TsExpr,
) -> TsExpr {
    let error = TsExpr::New {
        callee: Box::new(member(ident("globalThis"), "Error")),
        // `msg` is already escaped for a TS string literal (a `Matches` pattern is), so it is
        // spliced raw, as `violation.message` is below.
        args: vec![TsExpr::Lit(TsLit::Raw(
            [
                "\"bynk: ",
                what,
                " ",
                record,
                ": field `",
                field,
                "` ",
                msg,
                "\"",
            ]
            .concat(),
        ))],
    };
    let details = TsExpr::object(vec![
        ("kind".to_string(), str_lit("RefinementViolation")),
        // The decode's own path format, relative to the record being built.
        ("path".to_string(), str_lit([".", field].concat())),
        (
            "violation".to_string(),
            TsExpr::object(vec![
                ("field".to_string(), str_lit(field)),
                (
                    "message".to_string(),
                    TsExpr::Lit(TsLit::Raw(["\"", msg, "\""].concat())),
                ),
                ("rule".to_string(), bynk_ts::pred_rule_expr(pred)),
                ("value".to_string(), value),
            ]),
        ),
    ]);
    call(
        member(member(ident("globalThis"), "Object"), "assign"),
        vec![error, details],
    )
}
