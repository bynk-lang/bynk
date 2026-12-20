//! #5399: `bynk.secret.literal_in_source` through an immutable `let`.
//!
//! The rule (#5363) is `Secret.of("…")`, `Secret.of(SOME_CONST)` and text built only of those. It is
//! decided here, where a name resolves, so a local that shares a `const`'s name is the local. It
//! reaches a name too: a pure `let t = "ghp_…"`, then
//! `Secret.of(t)`, is the same mistake one binding away. The checker records, for each pure `let`
//! whose value is such a constant, where its constness came from, in the frame it binds in (the
//! way `list_lens` does, so a shadowing `let`, a parameter, a lambda parameter, a pattern binding or
//! an inner frame ends it). A call, an effect-bound value (`let t <- …`), a parameter and anything
//! decoded stay allowed, because none is recorded. A test case is not checked, as it may write one.

use super::*;

/// What makes `e` a compile-time constant credential, or `None` when it is computed.
fn origin(e: &Expr, ctx: &Ctx) -> Option<String> {
    match &e.kind {
        ExprKind::StrLit(..) => Some("a string literal".to_string()),
        ExprKind::Paren(inner) => origin(inner, ctx),
        ExprKind::Ident(id) => {
            if ctx.lookup(&id.name).is_some() {
                let what = ctx.const_credential(&id.name)?;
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
                    let what = origin(h, ctx)?;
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
    if ctx.in_test_body || ctx.test_values || l.let_else.is_some() || l.name.name == "_" {
        return;
    }
    if let Some(what) = origin(&l.value, ctx) {
        let depth = ctx.scopes.len() - 1;
        ctx.const_creds.insert((depth, l.name.name.clone()), what);
    }
}

/// The `Secret.of(arg)` check: a literal, a `const`, or a name or text that reaches one.
pub(crate) fn check_of(arg: &Expr, ctx: &mut Ctx) {
    if ctx.in_test_body || ctx.test_values {
        return;
    }
    if let Some(what) = origin(arg, ctx) {
        ctx.errors
            .push(crate::context_checks::literal_secret_error(arg.span, &what));
    }
}
