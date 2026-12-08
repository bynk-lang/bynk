//! #5227: the integer literals a contract's clauses and a property's `where` and body name.
//!
//! A clause that names a number is saying where an edge is, and a generator that draws across a
//! whole range rarely lands on it. The attack takes each literal, one below it and one above it as
//! boundary values (and its magnitude as a draw tier), for every `Int` binding it generates.
//!
//! Limits: a literal is one written in the clause (`100000`, `-1`), not a named `const` (not
//! resolved); a value reaches every `Int` binding of the attack, not only the one the clause
//! compares it with; at most [`MAX_MINED`] values are kept.

use bynk_syntax::ast::{Block, Expr, ExprKind, UnaryOp, statement_exprs};

/// The most values mined for one attack or property.
pub(super) const MAX_MINED: usize = 16;

/// What an attack mines: the values to try as boundaries, and the magnitudes of the literals
/// themselves, which are the draw tiers (one per literal, not one per neighbour).
#[derive(Debug, Default, Clone)]
pub(super) struct Mined {
    pub values: Vec<i64>,
    pub magnitudes: Vec<i64>,
}

impl Mined {
    pub(super) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// Every integer literal in `exprs` as itself, one below and one above it, ascending and without
/// duplicates; when there are more than [`MAX_MINED`], the lowest and the highest half are kept
/// and the middle is dropped, so the same source always gives the same values. The magnitudes of
/// the literals that survive, ascending, are the draw tiers.
pub(super) fn mine<'a>(exprs: impl IntoIterator<Item = &'a Expr>) -> Mined {
    let mut literals: Vec<i64> = Vec::new();
    for e in exprs {
        collect(e, &mut literals);
    }
    literals.sort_unstable();
    literals.dedup();
    let mut values: Vec<i64> = literals
        .iter()
        .flat_map(|c| [c.checked_sub(1), Some(*c), c.checked_add(1)])
        .flatten()
        .collect();
    values.sort_unstable();
    values.dedup();
    if values.len() > MAX_MINED {
        let half = MAX_MINED / 2;
        let tail = values.split_off(values.len() - half);
        values.truncate(half);
        values.extend(tail);
    }
    let mut magnitudes: Vec<i64> = literals
        .iter()
        .filter(|c| values.contains(c))
        .filter_map(|c| i64::try_from(c.unsigned_abs()).ok())
        .collect();
    magnitudes.sort_unstable();
    magnitudes.dedup();
    Mined { values, magnitudes }
}

/// The expressions of a block: its statements' and its tail.
pub(super) fn block_exprs(block: &Block) -> Vec<&Expr> {
    let mut out: Vec<&Expr> = Vec::new();
    for s in &block.statements {
        statement_exprs(s, &mut out);
    }
    out.push(&block.tail);
    out
}

fn collect(e: &Expr, out: &mut Vec<i64>) {
    bynk_model::walk_exprs(e, &mut |x: &Expr| {
        if let ExprKind::IntLit { value, .. } = &x.kind {
            out.push(*value);
        }
        // `-5` parses as a negation of `5`: both are mined, `5` from the literal itself.
        if let ExprKind::UnaryOp(UnaryOp::Neg, inner) = &x.kind
            && let ExprKind::IntLit { value, .. } = &inner.kind
            && let Some(n) = value.checked_neg()
        {
            out.push(n);
        }
    });
}
