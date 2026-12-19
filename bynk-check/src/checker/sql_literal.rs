//! The sql-prefix track (spine #5492), slice 1: `sql"…"` and `sql"""…"""` are parsed and gated, and
//! refused, because the literal has no meaning yet.
//!
//! Nothing ships half-working. A literal first needs the experimental gate (`bynk.sql.typed`, as a
//! typed-HTML fragment needs `bynk.html.typed`); with the gate allowed it is still refused with
//! `bynk.sql.literal_unavailable`, until the slice that gives it a type and its holes a meaning.
//! Each hole is typed first, so a name used only in a hole is still resolved, hovered and counted
//! as used.

use super::*;

/// The gate's synthetic path for the literal, as `bynk.html.typed.literal` is for a fragment.
pub const LITERAL_ITEM: &str = "bynk.sql.typed.literal";

/// The code of the refusal while the literal has no meaning.
pub const UNAVAILABLE: &str = "bynk.sql.literal_unavailable";

/// Check `sql"…"`: gate it, type its holes, and refuse it.
pub(super) fn check_sql_literal(expr: &Expr, parts: &[InterpPart], ctx: &mut Ctx) -> Option<TyId> {
    super::calls::refuse_experimental(LITERAL_ITEM, expr.span, ctx);
    for part in parts {
        if let InterpPart::Hole(hole) = part {
            let _ = type_of(hole, None, ctx);
        }
    }
    ctx.errors.push(
        CompileError::new(
            UNAVAILABLE,
            expr.span,
            "a `sql\"…\"` literal is not available yet",
        )
        .with_note(
            "the prefix is parsed and gated, and a literal gets its type and its bound holes in a \
             later release; until then write the statement as a string literal and pass its \
             values in `params`",
        ),
    );
    None
}
