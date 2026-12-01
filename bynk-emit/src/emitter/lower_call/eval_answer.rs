//! #3700: the value of a `bynk eval` snippet that is a handler's answer, an `HttpResult` or a
//! `QueueResult`, which has no `Json.encode` shape. It is reported as the runtime's
//! `__bynkEvalResult` makes it (`testing/eval_value.ts`), from the variant vocabulary the compiler
//! holds (`HTTP_VARIANTS`), so a variant added there is reported with no change here or in a client.

use bynk_check::checker::{Ty, TyId};
use bynk_syntax::ast::{HTTP_VARIANTS, HttpVariant};
use bynk_ts::{TsExpr, TsParam};

use super::super::lower::Pre;
use super::super::lower_ctx::LowerCtx;
use super::super::ty_to_type_ref;
use crate::ts_build::{arrow, call, ident, num_lit, str_lit};
use bynk_syntax::ast::Expr;

/// `[status, ["field", …]]`: what one variant is reported with.
fn row(variant: &HttpVariant) -> TsExpr {
    let fields = variant
        .payload
        .field_names()
        .iter()
        .map(|f| str_lit(*f))
        .collect();
    TsExpr::array(vec![num_lit(variant.status), TsExpr::array(fields)])
}

/// The status each refusal of the router is answered with (`HttpOutcome.Rejected`), by its kind:
/// `BOUNDARY_REJECTIONS` in `bynk-check`, with the status each is.
const REJECTION_STATUSES: &[(&str, u16)] = &[
    ("RefinementViolation", 400),
    ("MalformedJson", 400),
    ("StructuralMismatch", 400),
    ("Unauthorized", 401),
    ("MethodNotAllowed", 405),
    ("PayloadTooLarge", 413),
    ("UnsupportedMediaType", 415),
    ("MalformedForm", 400),
    ("MalformedPath", 400),
    ("RateLimited", 429),
];

/// The variant vocabulary of an `HttpResult`, as the runtime's table.
fn http_table() -> TsExpr {
    TsExpr::object(
        HTTP_VARIANTS
            .iter()
            .map(|v| (v.name.to_string(), row(v)))
            .collect(),
    )
}

/// The expression that gives `tail`'s answer as a JSON-ready value, or `None` when `ty` is not a
/// handler's answer. `value` is the tail, lowered.
pub(super) fn answer(pre: &mut Pre, tail: &Expr, ty: TyId, cx: &mut LowerCtx) -> Option<TsExpr> {
    let tys = cx.ty_render();
    let answer_ty = tys.get(ty);
    // The type a handler's payload has, when the answer is one.
    let (value_ty, outcome) = if let Ty::HttpResult(value, _) = &*answer_ty {
        (Some(*value), false)
    } else if let Ty::HttpOutcome(value) = &*answer_ty {
        (Some(*value), true)
    } else if matches!(&*answer_ty, Ty::QueueResult) {
        (None, false)
    } else {
        return None;
    };
    // The payload is in the wire shape its type has; a type with none is left as it is.
    let payload = value_ty.and_then(|value| {
        let tref = ty_to_type_ref(value, tys.types())?;
        if cx.records_codec_roots() {
            cx.runtime_use().note_json_codec_root(value);
        }
        Some(arrow(
            vec![TsParam::new("__p", None)],
            super::super::serialisation::serialise_expr(&tref, &ident("__p"), cx.runtime_use()),
        ))
    });
    // `QueueResult` is not in the table: each of its variants is reported with the fields it has.
    let table = if value_ty.is_some() {
        http_table()
    } else {
        TsExpr::object(Vec::new())
    };
    let statuses = outcome.then(|| {
        TsExpr::object(
            REJECTION_STATUSES
                .iter()
                .map(|(kind, status)| (kind.to_string(), num_lit(*status)))
                .collect(),
        )
    });
    let mut args = vec![pre.lower_node(tail, cx), table];
    let entry = if let Some(statuses) = statuses {
        args.push(statuses);
        "__bynkEvalOutcome"
    } else {
        "__bynkEvalResult"
    };
    args.extend(payload);
    Some(call(ident(entry), args))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The refusals the router makes are the checker's: each has a status here, and no other does.
    #[test]
    fn every_boundary_rejection_has_a_status() {
        let mut ours: Vec<&str> = REJECTION_STATUSES.iter().map(|(k, _)| *k).collect();
        let mut theirs: Vec<&str> = bynk_check::checker::BOUNDARY_REJECTIONS
            .iter()
            .map(|(k, _)| *k)
            .collect();
        ours.sort_unstable();
        theirs.sort_unstable();
        assert_eq!(ours, theirs);
    }

    /// The statuses are a copy of what the router answers with (`bynk-emit/runtime/src/http.ts`); the
    /// router's rejected value carries only the kind, so there is no table to share. Pin the ones that
    /// are not 400 so a change to one of them is a failing test here and not a quiet misreport.
    #[test]
    fn the_non_400_statuses_are_the_routers() {
        let status = |kind: &str| {
            REJECTION_STATUSES
                .iter()
                .find(|(k, _)| *k == kind)
                .map(|(_, s)| *s)
        };
        assert_eq!(status("Unauthorized"), Some(401));
        assert_eq!(status("MethodNotAllowed"), Some(405));
        assert_eq!(status("PayloadTooLarge"), Some(413));
        assert_eq!(status("UnsupportedMediaType"), Some(415));
        assert_eq!(status("RateLimited"), Some(429));
        assert_eq!(status("RefinementViolation"), Some(400));
    }
}
