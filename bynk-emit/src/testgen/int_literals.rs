//! #5227: the integer literals a contract's clauses and a property's `where` and body name.
//!
//! A clause that names a number is saying where an edge is, and a generator that draws across a
//! whole range rarely lands on it. The attack takes each literal, one below it and one above it as
//! boundary values (and its magnitude as a draw tier), for every `Int` binding it generates.
//!
//! A named `Int` constant counts as the literal it denotes (#5227): a clause that compares with
//! `LIMIT` names the same edge as one that writes `100000`. The constant is resolved statically
//! from the unit's visible constants (its own and its `uses`d commons'), through a chain of
//! constants, and only when every constant on the chain is declared exactly `Int`; anything else
//! (a refined constant, a `String`, a computed value) is skipped. Names are read in the target
//! unit's scope, not hop by hop in each declaring unit's, which can only add a test input.
//!
//! Limits: a value reaches every `Int` binding of the attack, not only the one the clause
//! compares it with; at most [`MAX_MINED`] values are kept.

use std::collections::HashMap;

use bynk_syntax::ast::{BaseType, Block, ConstDecl, Expr, ExprKind, UnaryOp, statement_exprs};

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
pub(super) fn mine<'a>(
    exprs: impl IntoIterator<Item = &'a Expr>,
    consts: &HashMap<String, ConstDecl>,
) -> Mined {
    let mut literals: Vec<i64> = Vec::new();
    for e in exprs {
        collect(e, consts, &mut literals);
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

fn collect(e: &Expr, consts: &HashMap<String, ConstDecl>, out: &mut Vec<i64>) {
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
        if let ExprKind::Ident(name) = &x.kind
            && let Some(n) = const_value(&name.name, consts)
        {
            out.push(n);
        }
    });
}

/// The `Int` a constant named `name` denotes, following constant-to-constant references: every
/// constant on the chain must be declared exactly `Int` and the chain must end at a literal. The
/// names are read in the one map of the constants visible to the target unit, not hop by hop in
/// each declaring unit's scope, so a chain through an imported constant can land on a local
/// constant of the same name; a constant of a commons the target does not `uses` directly is not
/// in the map and is skipped. Either way it only adds, or omits, a boundary value of a test, never a
/// wrong check.
fn const_value(name: &str, consts: &HashMap<String, ConstDecl>) -> Option<i64> {
    let start = consts.get(name)?;
    let lit = bynk_check::consts::chain_literal(start, BaseType::Int, 64, |n| consts.get(n))?;
    if let ExprKind::IntLit { value, .. } = &lit.kind {
        return Some(*value);
    }
    if let ExprKind::UnaryOp(UnaryOp::Neg, inner) = &lit.kind
        && let ExprKind::IntLit { value, .. } = &inner.kind
    {
        return value.checked_neg();
    }
    None
}
