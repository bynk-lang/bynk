//! #5399: `bynk.secret.literal_in_source` through an immutable `let`.
//!
//! The syntactic rule (`context_checks`, #5363) sees `Secret.of("…")`, `Secret.of(SOME_CONST)` and
//! text built only of those. This module extends it to a name: a pure `let t = "ghp_…"`, then
//! `Secret.of(t)`, is the same mistake one binding away. The checker records, for each pure `let`
//! whose value is such a constant, where its constness came from, in the frame it binds in (the
//! way `list_lens` does, so a shadowing `let`, a parameter, a lambda parameter, a pattern binding or
//! an inner frame ends it). A call, an effect-bound value (`let t <- …`), a parameter and anything
//! decoded stay allowed, because none is recorded. A test case is not checked, as it may write one.

use super::*;

/// What makes `e` a compile-time constant credential, or `None` when it is computed. `via_local` is
/// set when the answer passed through a recorded `let`, which is the only case the syntactic rule
/// cannot see.
fn origin(e: &Expr, ctx: &Ctx, via_local: &mut bool) -> Option<String> {
    match &e.kind {
        ExprKind::StrLit(_) => Some("a string literal".to_string()),
        ExprKind::Paren(inner) => origin(inner, ctx, via_local),
        ExprKind::Ident(id) => {
            if ctx.lookup(&id.name).is_some() {
                let what = ctx.const_credential(&id.name)?;
                *via_local = true;
                Some(format!("`{}`, which is bound to {what}", id.name))
            } else if ctx.input.consts.contains_key(&id.name) {
                Some(format!("the constant `{}`", id.name))
            } else {
                None
            }
        }
        ExprKind::InterpStr(parts) => {
            let mut first = None;
            for p in parts {
                if let InterpPart::Hole(h) = p {
                    let what = origin(h, ctx, via_local)?;
                    first = first.or(Some(what));
                }
            }
            Some(first.unwrap_or_else(|| "a string literal".to_string()))
        }
        _ => None,
    }
}

/// Record `l`, just bound in the innermost frame, when it is a pure `let` of a constant credential.
pub(crate) fn record(l: &LetStmt, ctx: &mut Ctx) {
    if ctx.in_test_body || l.let_else.is_some() || l.name.name == "_" {
        return;
    }
    let mut via_local = false;
    if let Some(what) = origin(&l.value, ctx, &mut via_local) {
        let depth = ctx.scopes.len() - 1;
        ctx.const_creds.insert((depth, l.name.name.clone()), what);
    }
}

/// The `Secret.of(arg)` check for a name or text that reaches a literal through a `let`.
pub(crate) fn check_of(arg: &Expr, ctx: &mut Ctx) {
    if ctx.in_test_body {
        return;
    }
    let mut via_local = false;
    if let Some(what) = origin(arg, ctx, &mut via_local)
        && via_local
    {
        ctx.errors
            .push(crate::context_checks::literal_secret_error(arg.span, &what));
    }
}
