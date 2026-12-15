//! #5178 (ruling (a) of #4992): `bynk.option.error_discarded`.
//!
//! `Option` means "legitimately absent". An arm that drops a `Result`'s error with `_` and answers a
//! literal `None` turns a failure into an absence, and nothing says whether that was meant. The
//! warning fires on the shapes below, all over a subject of type `Result[T, E]`:
//!
//! 1. a `match` arm `Err(_) => None` (also `{ None }`, and `Effect.pure(None)`), unguarded;
//! 2. `if r.isErr() { None } else { … }` and `if r.isOk() { … } else { None }`;
//! 3. `let Ok(p) = r else { None }`.
//!
//! Not matched: a named payload (`Err(e) => None` reads the error), any other body (`Ok(None)` keeps
//! a `Result`), a guarded arm. `.ok()` is the deliberate discard and matches nothing here. The one
//! machine-applicable fix is for exactly `match r { Ok(v) => Some(v), Err(_) => None }`, which
//! is `r.ok()`.

use super::*;

/// Whether `e` answers a literal `None`: `None`, or `Effect.pure(None)` where the match sits in an
/// `Effect` body.
fn answers_none(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::None => true,
        ExprKind::EffectPure(inner) => matches!(inner.kind, ExprKind::None),
        _ => false,
    }
}

/// Whether a block is just the answer (`{ None }`), with nothing before it.
fn block_answers_none(b: &Block) -> bool {
    b.statements.is_empty() && answers_none(&b.tail)
}

fn body_answers_none(b: &MatchBody) -> bool {
    match b {
        MatchBody::Expr(e) => answers_none(e),
        MatchBody::Block(blk) => block_answers_none(blk),
    }
}

/// The payload pattern of a one-payload `Variant(…)` pattern named `name`, with no qualifier.
fn variant_payload<'a>(p: &'a Pattern, name: &str) -> Option<&'a Pattern> {
    match p {
        Pattern::Variant {
            type_name: None,
            variant,
            bindings,
            ..
        } if variant.name == name && bindings.len() == 1 => Some(bindings[0].pattern()),
        _ => None,
    }
}

/// `Err(_)`.
fn is_err_wildcard(p: &Pattern) -> bool {
    variant_payload(p, "Err").is_some_and(Pattern::is_wildcard)
}

/// `Ok(name) => Some(name)`, unguarded: the arm that, beside `Err(_) => None`, makes the match `.ok()`.
fn is_ok_passthrough(arm: &MatchArm) -> bool {
    let Some(Pattern::Binding(bound)) = variant_payload(&arm.pattern, "Ok") else {
        return false;
    };
    let tail = match &arm.body {
        MatchBody::Expr(e) => e,
        MatchBody::Block(b) if b.statements.is_empty() => &b.tail,
        MatchBody::Block(_) => return false,
    };
    arm.guard.is_none()
        && matches!(
            &tail.kind,
            ExprKind::Some(inner)
                if matches!(&inner.kind, ExprKind::Ident(i) if i.name == bound.name)
        )
}

fn is_result(ty: TyId, ctx: &Ctx) -> bool {
    matches!(&*ctx.tys.get(ty), Ty::Result(..))
}

/// A scrutinee that takes a method call without parentheses: `r`, `f(x)`, `a.b(c)`, `a.b`.
pub(crate) fn takes_method_call(e: &Expr) -> bool {
    matches!(
        &e.kind,
        ExprKind::Ident(_)
            | ExprKind::Call { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::FieldAccess { .. }
    )
}

fn warning(span: Span, shape: &str) -> CompileError {
    CompileError::new(
        "bynk.option.error_discarded",
        span,
        format!(
            "this {shape} turns a failure into an absence: the `Result`'s error is dropped and the answer is `None`"
        ),
    )
    .with_note(if shape == LET_ELSE {
        // The reader should not have to work the spelling out (#5446).
        "keep the `Result` (propagate it with `?`, or map the error to what the caller should \
         see), or write `.ok()` to make the discard deliberate: `let Some(x) = r.ok() else { None }`"
    } else {
        "keep the `Result` (propagate it with `?`, or map the error to what the caller should \
         see), or write `.ok()` to make the discard deliberate"
    })
}

/// The shape name of the `let … else` form, as the message and the note read it.
const LET_ELSE: &str = "`let … else`";

/// The `match` arms (or the `let … else`) of a `match` over a `Result`.
pub(crate) fn lint_match(
    discriminant: &Expr,
    arms: &[MatchArm],
    match_span: Span,
    disc_ty: TyId,
    let_else: bool,
    ctx: &mut Ctx,
) {
    if !is_result(disc_ty, ctx) {
        return;
    }
    if let_else {
        // `let Ok(p) = r else { None }`: the pattern's arm, then the `else`'s.
        if let [pattern_arm, else_arm] = arms
            && pattern_arm.guard.is_none()
            && variant_payload(&pattern_arm.pattern, "Ok").is_some()
            && else_arm.guard.is_none()
            && body_answers_none(&else_arm.body)
        {
            let mut err = warning(else_arm.body.span(), LET_ELSE);
            // `let Ok(p) = r else { … }` is `let Some(p) = r.ok() else { … }`: `Ok` becomes `Some`
            // and `.ok()` follows the scrutinee, which must take a method call unparenthesised.
            if let Pattern::Variant { variant, .. } = &pattern_arm.pattern
                && let ExprKind::Ident(binder) = &discriminant.kind
                && let Some(scrutinee) = ctx.let_else_scrutinees.get(&binder.name).copied()
            {
                err = err.with_suggestion(
                    "write `let Some(…) = … .ok() else`",
                    vec![
                        (variant.span, "Some".to_string()),
                        (
                            Span::new_in(scrutinee.file, scrutinee.end, scrutinee.end),
                            ".ok()".to_string(),
                        ),
                    ],
                    Applicability::MachineApplicable,
                );
            }
            ctx.errors.push(err);
        }
        return;
    }
    for (index, arm) in arms.iter().enumerate() {
        if arm.guard.is_some() || !is_err_wildcard(&arm.pattern) || !body_answers_none(&arm.body) {
            continue;
        }
        let mut err = warning(arm.span, "arm");
        // `match r { Ok(v) => Some(v), Err(_) => None }` is `r.ok()`. The `match ` keyword and
        // its one space are removed and everything after the scrutinee is replaced, so the scrutinee
        // must be a form that takes a method call without parentheses.
        let atomic = takes_method_call(discriminant);
        if let [first, _] = arms
            && index == 1
            && is_ok_passthrough(first)
            && atomic
            && discriminant.span.start == match_span.start + "match ".len()
            && matches!(&arm.body, MatchBody::Expr(e) if matches!(e.kind, ExprKind::None))
        {
            err = err.with_suggestion(
                "write `.ok()`",
                vec![
                    (
                        Span::new_in(match_span.file, match_span.start, discriminant.span.start),
                        String::new(),
                    ),
                    (
                        Span::new_in(match_span.file, discriminant.span.end, match_span.end),
                        ".ok()".to_string(),
                    ),
                ],
                Applicability::MachineApplicable,
            );
        }
        ctx.errors.push(err);
    }
}

/// `if r.isErr() { None } else { … }` and `if r.isOk() { … } else { None }`. Called after the
/// condition is typed, so the receiver's type is recorded.
pub(crate) fn lint_if(cond: &Expr, then_block: &Block, else_block: &Block, ctx: &mut Ctx) {
    let ExprKind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = &cond.kind
    else {
        return;
    };
    if !args.is_empty() {
        return;
    }
    let none_branch = match method.name.as_str() {
        "isErr" => then_block,
        "isOk" => else_block,
        _ => return,
    };
    let receiver_is_result = ctx
        .expr_types
        .get(&receiver.id)
        .is_some_and(|t| is_result(t.ty, ctx));
    if receiver_is_result && block_answers_none(none_branch) {
        ctx.errors.push(warning(cond.span, "`if`"));
    }
}
