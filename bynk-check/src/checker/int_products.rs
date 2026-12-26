//! #5572: the `Int` and `Duration` multiplications that can leave the safe-integer range, for
//! `bynk check --int-overflow`.
//!
//! `+`, `-` and `*` fault past ±(2^53 − 1). Whether a given `*` can get there usually depends on
//! data the compiler does not see, so this is a listing an author asks for, not a diagnostic. A
//! product is left out when the literals, constants, refinements and pure `let`s in it keep it in
//! range. Sums
//! and differences are not recorded: one leaves the range only when an operand is already within a
//! factor of two of it.

use bynk_syntax::ast::{
    BaseType, BinOp, Expr, ExprKind, LetStmt, PredBound, PredKind, Refinement, UnaryOp,
};
use bynk_syntax::span::Span;

use super::refinements::type_decl_refinement;
use super::{Callee, Ctx, Ty, TyId};

/// The largest `Int`.
const MAX: i128 = 9_007_199_254_740_991;

/// The most a `length()` can be: neither a JS string nor an array is longer.
const MAX_LENGTH: i128 = 1 << 32;

/// An inclusive interval. `i128`, so that a product of two in-range values is exact.
pub type Interval = (i128, i128);

const WHOLE: Interval = (-MAX, MAX);

/// Check `expr`, which is `lhs op rhs`, and record it when it is a product that can overflow.
pub(super) fn check(expr: &Expr, op: BinOp, lhs: &Expr, rhs: &Expr, ctx: &mut Ctx) -> Option<TyId> {
    let ty = super::check_binop(op, lhs, rhs, ctx);
    if let (BinOp::Mul, Some(ty)) = (op, ty) {
        record(expr, lhs, rhs, ty, ctx);
    }
    ty
}

/// Record `expr`, a `lhs * rhs` of type `ty`, when its operands do not keep it in range.
fn record(expr: &Expr, lhs: &Expr, rhs: &Expr, ty: TyId, ctx: &mut Ctx) {
    if !matches!(ty.base(ctx.tys), Some(BaseType::Int | BaseType::Duration)) {
        return;
    }
    let (lo, hi) = apply(BinOp::Mul, interval(lhs, ctx), interval(rhs, ctx));
    if lo < -MAX || hi > MAX {
        ctx.callees.insert(
            expr.id,
            Callee::IntProduct(IntProductSite { span: expr.span }),
        );
    }
}

/// Record what `l`, a pure `let` just bound in the innermost frame, can hold (#5596), when its
/// value says more than its type does. In the value, `l`'s own name is already the new binding, so
/// an outer one it shadows counts as any number.
pub(super) fn record_let(l: &LetStmt, ctx: &mut Ctx) {
    let name = &l.name.name;
    let depth = ctx.scopes.len() - 1;
    let base = ctx.scopes[depth].get(name).and_then(|t| t.base(ctx.tys));
    if l.let_else.is_some() || !matches!(base, Some(BaseType::Int | BaseType::Duration)) {
        return;
    }
    let range = interval(&l.value, ctx);
    if range != WHOLE {
        ctx.let_ranges.insert((depth, name.clone()), range);
    }
}

/// One multiplication that can leave the range: where it is, for `bynk check --int-overflow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntProductSite {
    /// The whole product.
    pub span: Span,
}

/// The values `e`, an `Int` or `Duration` already typed, can take. The whole range when nothing in
/// it says otherwise. Never past the range: a value that reaches a further operation did not fault.
fn interval(e: &Expr, ctx: &Ctx) -> Interval {
    let known = match &e.kind {
        ExprKind::IntLit { value, .. } => point(*value),
        ExprKind::DurationLit { millis, .. } => point(*millis),
        ExprKind::Paren(inner) => interval(inner, ctx),
        ExprKind::UnaryOp(UnaryOp::Neg, inner) => {
            let (lo, hi) = interval(inner, ctx);
            (-hi, -lo)
        }
        ExprKind::BinOp(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div), l, r) => {
            apply(*op, interval(l, ctx), interval(r, ctx))
        }
        // Only a name the checker resolved to a constant: a local can shadow one.
        ExprKind::Ident(name) => match ctx.callees.get(&e.id) {
            Some(Callee::Const(name, _)) => constant(name, ctx),
            _ => ctx.let_range(&name.name).unwrap_or(WHOLE),
        },
        ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } => match (method.name.as_str(), args.as_slice()) {
            ("length", []) => (0, MAX_LENGTH),
            // The remainder of floor division by a positive literal.
            ("mod", [n]) if is_int(receiver, ctx) => match interval(n, ctx) {
                (lo, hi) if lo > 0 => (0, hi - 1),
                _ => WHOLE,
            },
            _ => WHOLE,
        },
        _ => WHOLE,
    };
    clamp(known, clamp(refined(e, ctx), WHOLE))
}

fn point(n: i64) -> Interval {
    (n.into(), n.into())
}

fn is_int(e: &Expr, ctx: &Ctx) -> bool {
    let ty = ctx.expr_types.get(&e.id).map(|t| t.ty);
    ty.and_then(|t| t.base(ctx.tys)) == Some(BaseType::Int)
}

/// The literal a constant ends at, or its declared type's bounds when it does not end at one.
fn constant(name: &str, ctx: &Ctx) -> Interval {
    let consts = &ctx.input.consts;
    [BaseType::Int, BaseType::Duration]
        .into_iter()
        .find_map(|base| {
            crate::consts::chain_literal(consts.get(name)?, base, 64, |n| consts.get(n))
        })
        .map_or(WHOLE, |lit| match &lit.kind {
            ExprKind::IntLit { value, .. } => point(*value),
            ExprKind::DurationLit { millis, .. } => point(*millis),
            ExprKind::UnaryOp(UnaryOp::Neg, inner) => match &inner.kind {
                ExprKind::IntLit { value, .. } => point(-*value),
                _ => WHOLE,
            },
            _ => WHOLE,
        })
}

/// The bounds of `e`'s refined type.
fn refined(e: &Expr, ctx: &Ctx) -> Interval {
    let Some(ty) = ctx.expr_types.get(&e.id).map(|t| t.ty) else {
        return WHOLE;
    };
    let Ty::Named { name, .. } = &*ctx.tys.get(ty) else {
        return WHOLE;
    };
    ctx.input
        .types
        .get(name.as_str())
        .and_then(|d| type_decl_refinement(d))
        .map_or(WHOLE, bounds)
}

/// The interval a refinement's predicates admit together; one that is not a bound says nothing.
fn bounds(refinement: &Refinement) -> Interval {
    refinement.predicates.iter().fold(WHOLE, |acc, p| {
        let one: Interval = match &p.kind {
            PredKind::InRange(a, b) => (a.value.into(), b.value.into()),
            PredKind::InRangeDur(a, b) => (a.millis.into(), b.millis.into()),
            PredKind::Positive => (1, MAX),
            PredKind::NonNegative => (0, MAX),
            PredKind::AtLeast(PredBound::Int(a)) => (a.value.into(), MAX),
            PredKind::AtLeast(PredBound::Duration(a)) => (a.millis.into(), MAX),
            PredKind::AtMost(PredBound::Int(b)) => (-MAX, b.value.into()),
            PredKind::AtMost(PredBound::Duration(b)) => (-MAX, b.millis.into()),
            _ => WHOLE,
        };
        clamp(one, acc)
    })
}

/// `inner` within `outer`; `outer` when they do not meet, since then one of them is wrong here.
fn clamp(inner: Interval, outer: Interval) -> Interval {
    let both = (inner.0.max(outer.0), inner.1.min(outer.1));
    if both.0 > both.1 { outer } else { both }
}

fn apply(op: BinOp, (a, b): Interval, (c, d): Interval) -> Interval {
    match op {
        BinOp::Add => (a + c, b + d),
        BinOp::Sub => (a - d, b - c),
        BinOp::Mul => corners([a * c, a * d, b * c, b * d]),
        // Truncated towards zero, so it is monotone in each operand while the divisor stays
        // positive. A divisor that can be zero or negative is not followed.
        BinOp::Div if c > 0 => corners([a / c, a / d, b / c, b / d]),
        BinOp::Div
        | BinOp::And
        | BinOp::Or
        | BinOp::Implies
        | BinOp::Eq
        | BinOp::NotEq
        | BinOp::Lt
        | BinOp::LtEq
        | BinOp::Gt
        | BinOp::GtEq => WHOLE,
    }
}

/// The interval four extreme results span.
fn corners(values: [i128; 4]) -> Interval {
    values.iter().fold((i128::MAX, i128::MIN), |(lo, hi), &v| {
        (lo.min(v), hi.max(v))
    })
}
