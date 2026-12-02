//! #4712: a `let` that takes the name of a declared type or function.
//!
//! The resolver reports `bynk.resolve.let_shadows_type` and `bynk.resolve.let_shadows_fn` while it
//! walks a `fn` body, but it does not walk a service's or agent's handler bodies, so there the
//! binding was accepted. The checker walks every body, so it reports them here; in a `fn` body the
//! resolver's errors come first and the checker's are dropped, so a `fn` reports each once. A test
//! case may shadow a declaration (`let total = total(3)`), as it always could, so it is not checked.

use super::*;

/// Report `l` if its name is that of a declared type, or else of a declared function.
pub(crate) fn check(l: &LetStmt, ctx: &mut Ctx) {
    if ctx.in_test_body {
        return;
    }
    let name = &l.name.name;
    if let Some(prev) = ctx.input.types.get(name) {
        ctx.errors
            .push(crate::resolver::let_shadows_type_error(&l.name, prev));
    } else if let Some(prev) = ctx.input.fns.get(name) {
        ctx.errors
            .push(crate::resolver::let_shadows_fn_error(&l.name, prev));
    }
}
