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

/// The expression that gives `tail`'s answer as a JSON-ready value, or `None` when `ty` is not a
/// handler's answer. `value` is the tail, lowered.
pub(super) fn answer(pre: &mut Pre, tail: &Expr, ty: TyId, cx: &mut LowerCtx) -> Option<TsExpr> {
    let tys = cx.ty_render();
    let answer_ty = tys.get(ty);
    let (table, payload) = if let Ty::HttpResult(value, _) = &*answer_ty {
        {
            let table = TsExpr::object(
                HTTP_VARIANTS
                    .iter()
                    .map(|v| (v.name.to_string(), row(v)))
                    .collect(),
            );
            // The payload is in the wire shape its type has; a type with none is left as it is.
            let payload = ty_to_type_ref(*value, tys.types()).map(|tref| {
                if cx.records_codec_roots() {
                    cx.runtime_use().note_json_codec_root(*value);
                }
                let p = ident("__p");
                arrow(
                    vec![TsParam::new("__p", None)],
                    super::super::serialisation::serialise_expr(&tref, &p, cx.runtime_use()),
                )
            });
            (table, payload)
        }
    } else if matches!(&*answer_ty, Ty::QueueResult) {
        // `QueueResult` carries no payload, and is not in the table: each of its variants is
        // reported with the fields it has.
        (TsExpr::object(Vec::new()), None)
    } else {
        return None;
    };
    let value = pre.lower_node(tail, cx);
    Some(call(
        ident("__bynkEvalResult"),
        vec![value, table, payload.unwrap_or_else(|| ident("undefined"))],
    ))
}
