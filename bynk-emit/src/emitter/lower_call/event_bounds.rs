//! #4905: an event's field bounds on publish.
//!
//! A refinement on an `event` field (`n: Int where Positive`) was enforced only where a wire codec
//! runs: the Workers consumer's delivery decode (#1969). `Events.emit[E](event)` buffers the
//! in-memory payload, so a publisher could emit an event outside its own declared bound, and an
//! in-process (bundle) subscriber, which has no decode, accepted it.
//!
//! The emit site now checks each field the event bounds, before the payload is buffered and before
//! the Workers target encodes it. A violation throws, so the handler fails and (release at commit)
//! nothing it emitted is published; the fault carries the decode's `RefinementViolation` shape and
//! rule tag. Only the event's own top-level inline refinements are checked here. A value of a
//! named refined type is valid by construction (its `.of` is the only way to make one), and an
//! event's collection-field bounds are the #3806 track's, behind its gate, as for #4904.

use bynk_ts::{TsExpr, TsLit, TsStmt};

use super::super::lower_ctx::LowerCtx;
use super::super::{BaseType, PredKind, TypeBody, TypeRef, in_check_order};
use crate::ts_build::{block, call, const_, ident, if_, member, not_expr, paren, str_lit};

/// One bounded field of an event: its name, its predicates and the scalar they apply to.
struct Bound {
    field: String,
    predicates: Vec<PredKind>,
    base: BaseType,
}

/// The scalar a field's inline predicates apply to: the written base type, or the base of the
/// named refined type it names. `None` for anything else (an `Option`, a collection, a record).
fn field_base(r: &TypeRef, cx: &LowerCtx) -> Option<BaseType> {
    if let TypeRef::Base(b, _) = r {
        return Some(*b);
    }
    if let TypeRef::Named(id) = r
        && let Some(TypeBody::Refined { base, .. }) =
            cx.commons().types.get(&id.name).map(|t| &t.body)
    {
        return Some(*base);
    }
    None
}

fn bounds(event: &str, cx: &LowerCtx) -> Vec<Bound> {
    let Some(TypeBody::Record(record)) = cx.commons().types.get(event).map(|t| &t.body) else {
        return Vec::new();
    };
    record
        .fields
        .iter()
        .filter_map(|f| {
            let refinement = f.refinement.as_ref()?;
            let base = field_base(&f.type_ref, cx)?;
            let predicates: Vec<PredKind> = refinement
                .predicates
                .iter()
                .map(|p| p.kind.clone())
                .collect();
            (!predicates.is_empty()).then(|| Bound {
                field: f.name.name.clone(),
                predicates,
                base,
            })
        })
        .collect()
}

/// `payload`, checked against the bounds of `event`'s fields, or `payload` itself when it has none.
/// `(() => { const __p = payload; …if (!(cond)) throw …; return __p; })()`.
pub(in crate::emitter) fn check_event_payload(
    event: &str,
    payload: TsExpr,
    cx: &mut LowerCtx,
) -> TsExpr {
    let bounds = bounds(event, cx);
    if bounds.is_empty() {
        return payload;
    }
    let mut body = vec![const_("__p", payload)];
    for b in &bounds {
        // `__f_` keeps a field named `p` (or anything else) clear of the payload local `__p`.
        let local = ["__f_", b.field.as_str()].concat();
        body.push(const_(local.clone(), member(ident("__p"), b.field.clone())));
        // #2622: a `Decimal` violation reports its canonical text, not a `bigint`.
        let shown = if b.base == BaseType::Decimal {
            cx.runtime_use().note_decimal("__bynkDecimalToString");
            call(ident("__bynkDecimalToString"), vec![ident(local.clone())])
        } else {
            ident(local.clone())
        };
        for pred in in_check_order(&b.predicates, |p| p) {
            let (cond, msg) =
                super::super::pred_condition_and_message_for(pred, &local, Some(b.base));
            body.push(if_(
                not_expr(paren(cond)),
                block(vec![TsStmt::throw_stmt(
                    violation(event, &b.field, &msg, pred, shown.clone()),
                    None,
                )]),
            ));
        }
    }
    body.push(crate::ts_build::ret(ident("__p")));
    call(crate::ts_build::block_arrow(vec![], false, body), vec![])
}

/// `Object.assign(new Error("bynk: event E: field f <message>"), { kind, path, violation })`: the
/// decode's `RefinementViolation` as a thrown fault.
fn violation(event: &str, field: &str, msg: &str, pred: &PredKind, value: TsExpr) -> TsExpr {
    let error = TsExpr::New {
        callee: Box::new(member(ident("globalThis"), "Error")),
        // `msg` is already escaped for a TS string literal (a `Matches` pattern is), so it is
        // spliced raw, as `violation.message` is below.
        args: vec![TsExpr::Lit(TsLit::Raw(
            ["\"bynk: event ", event, ": field `", field, "` ", msg, "\""].concat(),
        ))],
    };
    let details = TsExpr::object(vec![
        ("kind".to_string(), str_lit("RefinementViolation")),
        ("path".to_string(), str_lit(field)),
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
