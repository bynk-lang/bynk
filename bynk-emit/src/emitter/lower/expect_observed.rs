//! #5255: a failed observation (`expect Pay.authorise called once with amount == 7500`) lists the
//! calls the harness recorded: how many, and each one's arguments.
//!
//! The report is built only after the claim has failed, from the same recorded calls the claim
//! counted, so nothing is evaluated again. Each argument prints as the other failure reports print
//! a value (a `Decimal`, `Duration` or `Instant` as Bynk writes it), under the parameter's own name.
//! A parameter the call record does not keep, a `Secret` or an `Authorization`, is not read at all,
//! as it is absent from the record `trace` yields; one nested inside another argument prints as the
//! fixed `<secret>` the secret itself prints as, which says nothing of its length.

use std::collections::HashSet;

use bynk_syntax::ast::{CommonsItem, Expr, ExprKind, ObservationMatcher, TypeRef};
use bynk_ts::{TsExpr, TsParam};

use super::super::lower_ctx::LowerCtx;
use super::expect::recorded_calls;
use super::expect_literals::shown;
use crate::ts_build::{arrow, bool_lit, call, ident, num_lit, str_lit};

/// Whether the call record keeps a parameter written as `ty`: not a `Secret` or an `Authorization`,
/// decided as the checker decides it for the record's own fields (`test_suites`), by the declaration
/// the name resolves to, and by `bynk`'s own spelling when the unit has no such declaration.
fn kept(ty: &TypeRef, cx: &LowerCtx) -> bool {
    let TypeRef::Named(id) = ty else {
        return true;
    };
    match cx.commons().types.get(&id.name) {
        Some(decl) => !bynk_check::context_checks::is_secret_carrier(decl),
        None => !matches!(id.name.as_str(), "Secret" | "Authorization"),
    }
}

/// `{ op, calls, params }` for one operation: its recorded calls, and the parameters the record
/// keeps, each with the position of its argument and the printer its type calls for. The
/// parameters are read off the declaration, not resolved all at once: a `Secret` one need not
/// resolve in this unit, and is not wanted.
fn observed_op(cx: &mut LowerCtx, cap: &str, op: &str) -> Option<TsExpr> {
    let commons = cx.commons();
    let decl = commons.commons.items.iter().find_map(|item| {
        let CommonsItem::Capability(c) = item else {
            return None;
        };
        (c.name.name == cap)
            .then(|| c.ops.iter().find(|o| o.name.name == op))
            .flatten()
    })?;
    let type_vars: HashSet<String> = decl
        .type_params
        .iter()
        .map(|t| t.name.name.clone())
        .collect();
    let mut params = Vec::new();
    for (index, p) in decl.params.iter().enumerate() {
        if !kept(&p.type_ref, cx) {
            continue;
        }
        let ty = bynk_check::checker::resolve_type_ref_in(
            &p.type_ref,
            &commons.types,
            &type_vars,
            &commons.ty_intern,
        );
        let show = if ty.is_some_and(|ty| super::super::lower_stmt::mentions_decimal(ty, cx)) {
            cx.note_decimal("__bynkDecimalShow");
            "__bynkDecimalShow"
        } else {
            "__bynkShow"
        };
        let shape = ty.and_then(|ty| {
            crate::testgen::show_shape::show_shape(ty, &commons.types, commons.tys())
        });
        params.push(TsExpr::object(vec![
            ("name".to_string(), str_lit(p.name.name.clone())),
            ("index".to_string(), num_lit(index.to_string())),
            (
                "show".to_string(),
                arrow(
                    vec![TsParam::new("v".to_string(), None)],
                    shown(show, ident("v"), shape),
                ),
            ),
        ]));
    }
    Some(TsExpr::object(vec![
        ("op".to_string(), str_lit([cap, ".", op].concat())),
        ("calls".to_string(), recorded_calls(cx, cap, op)),
        ("params".to_string(), TsExpr::array(params)),
    ]))
}

/// The thunk that builds the report of a failed observation, or `None` when `predicate` is not
/// one (the failure keeps its source-only message).
pub(in crate::emitter) fn report(predicate: &Expr, cx: &mut LowerCtx) -> Option<TsExpr> {
    let mut e = predicate;
    while let ExprKind::Paren(inner) = &e.kind {
        e = inner;
    }
    let ExprKind::Observation(o) = &e.kind else {
        return None;
    };
    let mut groups = vec![observed_op(cx, &o.cap.name, &o.op.name)?];
    let ordered = if let ObservationMatcher::Before { cap, op } = &o.matcher {
        groups.push(observed_op(cx, &cap.name, &op.name)?);
        true
    } else {
        false
    };
    let built = call(
        ident("__bynkRObserved"),
        vec![TsExpr::array(groups), bool_lit(ordered)],
    );
    Some(arrow(Vec::new(), built))
}
