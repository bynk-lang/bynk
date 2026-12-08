//! #5215, #5216, #5232: what the emitter does about the TypeScript literal types of its literals
//! (in production code and in test cases alike), and how a failed comparison shows its operands.
//!
//! - **#5215, #5232.** `const a = 1` has TypeScript's literal type `1`, so a later `a == 2` (or
//!   `expect a == 2`) is TS2367 ("no overlap"). An unannotated `let` bound to a lowered literal
//!   takes its primitive type, and a `==`/`!=` between two literals widens the left one, wherever
//!   the comparison sits (the shared binary-operator lowering calls it).
//! - **#5216.** A comparison operand whose type holds a `Duration` or `Instant` prints through the
//!   typed printer a failed `is` uses (#4229), so both read the same.

use bynk_syntax::ast::{BinOp, Expr};
use bynk_ts::{TsBindingName, TsExpr, TsLit, TsStmt, TsType, TsUnaryOp};

use super::super::lower_ctx::LowerCtx;

/// The primitive TypeScript type of a lowered literal (`1`, `-1`, `"x"`, `true`), whose `const`
/// binding would otherwise have the literal's own type. `Instant.fromEpochMillis(0)` and a
/// `Duration` literal lower to a number literal, so they are covered too.
fn literal_primitive(value: &TsExpr) -> Option<&'static str> {
    if let TsExpr::Lit(lit) = value {
        match lit {
            TsLit::Num(_) => Some("number"),
            TsLit::Str(_) => Some("string"),
            TsLit::Bool(_) => Some("boolean"),
            TsLit::BigInt(_) | TsLit::Null | TsLit::Raw(_) => None,
        }
    } else if let TsExpr::Unary {
        op: TsUnaryOp::Neg,
        expr,
    } = value
    {
        matches!(**expr, TsExpr::Lit(TsLit::Num(_))).then_some("number")
    } else {
        None
    }
}

/// `const name: <primitive> = value` for a `let` bound to a literal, or `None` for any other
/// initialiser. A `boolean` literal is asserted too (`true as boolean`): TypeScript narrows
/// `const t: boolean = true` back to `true`, which would still make `t == false` a type error.
pub(in crate::emitter) fn widened_const(name: &str, value: &TsExpr) -> Option<TsStmt> {
    let primitive = literal_primitive(value)?;
    Some(TsStmt::const_stmt(
        TsBindingName::Ident(name.to_string()),
        Some(TsType::named(primitive)),
        assert_boolean(value.clone()),
        None,
    ))
}

/// A `Bool` literal as `true as boolean`: TypeScript narrows `const t: boolean = true` back to
/// `true` even under an annotation (#5232). Any other value is returned as it is.
pub(in crate::emitter) fn assert_boolean(value: TsExpr) -> TsExpr {
    if literal_primitive(&value) == Some("boolean") {
        TsExpr::As {
            expr: Box::new(value),
            ty: TsType::named("boolean"),
        }
    } else {
        value
    }
}

/// The left operand of `left op right` as the condition reads it: two literals compared with `==`
/// or `!=` (`expect 1 == 2`) have no overlap as TypeScript types, so the left one is widened to
/// its primitive type. Any other comparison reads `left` as it is.
pub(in crate::emitter) fn widen_equal_literals(op: BinOp, left: &TsExpr, right: &TsExpr) -> TsExpr {
    match (literal_primitive(left), literal_primitive(right)) {
        (Some(primitive), Some(_)) if matches!(op, BinOp::Eq | BinOp::NotEq) => {
            TsExpr::Paren(Box::new(TsExpr::As {
                expr: Box::new(left.clone()),
                ty: TsType::named(primitive),
            }))
        }
        _ => left.clone(),
    }
}

/// The shape of the `Duration`s and `Instant`s in `operand`'s type, when it holds any.
pub(in crate::emitter) fn operand_shape(operand: &Expr, cx: &LowerCtx) -> Option<TsExpr> {
    let ty = cx.commons().expr_types.get(&operand.id).map(|te| te.ty)?;
    crate::testgen::show_shape::show_shape(ty, &cx.commons().types, cx.commons().tys())
}

/// `show((v))`, or `__bynkShowTyped((v), shape)` when the operand holds a `Duration` or `Instant`.
pub(in crate::emitter) fn shown(show: &str, v: TsExpr, shape: Option<TsExpr>) -> TsExpr {
    let (callee, mut args) = match shape {
        Some(_) => ("__bynkShowTyped", Vec::new()),
        None => (show, Vec::new()),
    };
    args.push(TsExpr::Paren(Box::new(v)));
    args.extend(shape);
    TsExpr::Call {
        callee: Box::new(TsExpr::Ident(callee.to_string())),
        args,
    }
}

/// The printer an `expect` failure report shows `operand` with. #2622: an operand that holds a
/// `Decimal` prints through the decimal-aware show, since `JSON.stringify` throws on a `bigint`.
pub(in crate::emitter) fn operand_show(operand: &Expr, cx: &mut LowerCtx) -> &'static str {
    let decimal = cx
        .commons()
        .expr_types
        .get(&operand.id)
        .is_some_and(|te| crate::emitter::lower_stmt::mentions_decimal(te.ty, cx));
    if decimal {
        cx.note_decimal("__bynkDecimalShow");
        "__bynkDecimalShow"
    } else {
        "__bynkShow"
    }
}
