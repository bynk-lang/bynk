//! #5145: the type a built-in collection method's lambda is expected to return, taken from the
//! declared type the call itself is expected to produce.
//!
//! `xs.map((x) => Ok(x))` in a function declared `-> List[Result[Int, String]]` is a
//! `List[R]` for the `R` the lambda returns. The lambda used to be typed with no expected
//! return, so `Ok(x)` could not be typed and the user was told to annotate what was already
//! declared. A user-defined generic function grounds its type parameters from the expected type
//! first (`ground_from_expected`); this is that step for the kernel combinators, with the same
//! guard: an expected type that still mentions a flexible variable, or is an error or `Never`,
//! carries nothing. `R` comes from the declared type only, never from a sibling expression.

use super::*;

/// Record what the built-in method call about to be dispatched is expected to produce. #4193: a
/// `fold`'s result is its accumulator, so that is what an empty `init` (`Set.empty()`) should take
/// its type from. #5145: the other combinators read it for the type their lambda returns.
pub(super) fn note_expected(ctx: &mut Ctx, method: &str, expected: Option<TyId>) {
    ctx.kernel_call_expected = expected;
    ctx.fold_init_expected = if method == "fold" { expected } else { None };
}

/// What `pick` reads out of the type the call being typed is expected to produce, or `None` when
/// there is no usable expected type.
///
/// The expected type is taken, as the `fold` arms take `fold_init_expected`: a hint is read once, by
/// the arm of the call it was recorded for, and cannot be read again by anything typed after it.
pub(super) fn ret_hint(ctx: &mut Ctx, pick: impl FnOnce(&Ty) -> Option<TyId>) -> Option<TyId> {
    let tys = ctx.tys;
    let expected = ctx.kernel_call_expected.take()?;
    if matches!(&*tys.get(expected), Ty::Error | Ty::Never)
        || contains_flexible_var(expected, &ctx.type_vars, tys)
    {
        return None;
    }
    let hint = pick(&tys.get(expected))?;
    (!matches!(&*tys.get(hint), Ty::Error | Ty::Never)).then_some(hint)
}

/// What the lambda of `traverse`/`parTraverse` returns, from an expected `Effect[List[U]]`: `Effect[U]`.
pub(super) fn traverse_ret(ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    ret_hint(ctx, |t| {
        effect_inner(t).and_then(|l| list_elem(&tys.get(l)))
    })
    .map(|u| tys.intern(Ty::Effect(u)))
}

/// What the lambda of `traverseAll`/`parTraverseAll` returns, from an expected
/// `Effect[List[Result[U, E]]]`: `Effect[Result[U, E]]`.
pub(super) fn traverse_all_ret(ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    ret_hint(ctx, |t| {
        effect_inner(t).and_then(|l| list_elem(&tys.get(l)))
    })
    .filter(|r| matches!(&*tys.get(*r), Ty::Result(..)))
    .map(|r| tys.intern(Ty::Effect(r)))
}

/// What the lambda of `traverseTry`/`parTraverseTry` returns, from an expected
/// `Effect[Result[List[U], E]]`: `Effect[Result[U, E]]`.
pub(super) fn traverse_try_ret(ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    let pair = ret_hint(ctx, |t| {
        let inner = effect_inner(t)?;
        let Ty::Result(list, err) = &*tys.get(inner) else {
            return None;
        };
        let u = list_elem(&tys.get(*list))?;
        Some(tys.intern(Ty::Result(u, *err)))
    })?;
    Some(tys.intern(Ty::Effect(pair)))
}

/// The expected type itself, when `keep` accepts its shape: for a combinator whose lambda returns the
/// whole container the result is (`flatMap`, `andThen`).
pub(super) fn same_shape(ctx: &mut Ctx, keep: impl FnOnce(&Ty) -> bool) -> Option<TyId> {
    let expected = ctx.kernel_call_expected?;
    ret_hint(ctx, |t| keep(t).then_some(expected))
}

/// The element of an expected `List[T]`.
pub(super) fn list_elem(t: &Ty) -> Option<TyId> {
    match t {
        Ty::List(e) => Some(*e),
        _ => None,
    }
}

/// The element of an expected `Set[T]`.
pub(super) fn set_elem(t: &Ty) -> Option<TyId> {
    match t {
        Ty::Set(e) => Some(*e),
        _ => None,
    }
}

/// The value of an expected `Option[T]`.
pub(super) fn option_inner(t: &Ty) -> Option<TyId> {
    match t {
        Ty::Option(e) => Some(*e),
        _ => None,
    }
}

/// The value of an expected `Effect[T]`.
pub(super) fn effect_inner(t: &Ty) -> Option<TyId> {
    match t {
        Ty::Effect(e) => Some(*e),
        _ => None,
    }
}

/// The element of an expected `Query[T]`.
pub(super) fn query_inner(t: &Ty) -> Option<TyId> {
    match t {
        Ty::Query(e) => Some(*e),
        _ => None,
    }
}

/// The element of an expected `Stream[T]`.
pub(super) fn stream_inner(t: &Ty) -> Option<TyId> {
    match t {
        Ty::Stream(e) => Some(*e),
        _ => None,
    }
}

/// The success type of an expected `Result[T, E]`.
pub(super) fn result_ok(t: &Ty) -> Option<TyId> {
    match t {
        Ty::Result(ok, _) => Some(*ok),
        _ => None,
    }
}

/// The error type of an expected `Result[T, E]`.
pub(super) fn result_err(t: &Ty) -> Option<TyId> {
    match t {
        Ty::Result(_, err) => Some(*err),
        _ => None,
    }
}

/// The value type of an expected `Map[K, V]`.
pub(super) fn map_val(t: &Ty) -> Option<TyId> {
    match t {
        Ty::Map(_, v) => Some(*v),
        _ => None,
    }
}

/// How many hinted retries may be in progress at once: a lambda nested in one that is being typed
/// again does not retry past this, so a program that is wrong anyway cannot make the work grow
/// with every level of nesting.
pub(super) const MAX_KERNEL_RETRY_DEPTH: u8 = 3;

/// Where the checker's errors and recording sinks stood before a lambda was typed, so a lambda
/// typed a second time leaves what the first pass recorded no trace: no duplicate hint,
/// reference edge or requirement, and none of its errors.
pub(super) struct TypingMark {
    pub errors: usize,
    refs: (usize, usize),
    hints: usize,
    requirements: usize,
}

impl TypingMark {
    pub(super) fn take(ctx: &Ctx) -> Self {
        TypingMark {
            errors: ctx.errors.len(),
            refs: ctx.refs.mark(),
            hints: ctx.hints.mark(),
            requirements: ctx.requirements.mark(),
        }
    }

    /// Whether an error (not a warning or a hint) was reported since the mark.
    pub(super) fn has_error_since(&self, ctx: &Ctx) -> bool {
        ctx.errors[self.errors..].iter().any(|e| {
            bynk_syntax::error::Severity::for_error(e) == bynk_syntax::error::Severity::Error
        })
    }

    pub(super) fn rollback(&self, ctx: &mut Ctx) {
        ctx.errors.truncate(self.errors);
        ctx.refs.rollback(self.refs);
        ctx.hints.rollback(self.hints);
        ctx.requirements.rollback(self.requirements);
    }
}

/// Whether the lambda `arg`, typed against `hint`, was typed as written: its own body has a type
/// the hint accepts, not one a wrapper was added around. An `Effect` expected for a pure body
/// lifts it; that lift is not what the combinator asks for (`e.andThen((x) => Ok(x))` is still
/// refused, with `map` the form to write), so such a retry is not accepted.
pub(super) fn typed_as_written(arg: &Expr, hint: TyId, ctx: &Ctx) -> bool {
    let ExprKind::Lambda(l) = &arg.kind else {
        return true;
    };
    ctx.expr_types
        .get(&l.body.id)
        .is_none_or(|te| compatible(te.ty, hint, ctx.tys))
}
