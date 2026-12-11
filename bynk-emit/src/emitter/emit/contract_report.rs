//! #5217: a `requires` or `ensures` clause that is an `&&`, `||` or `implies` names the part that
//! failed, as a failed compound `expect` does.
//!
//! The guard of a contracted function exists only in a dev or test build (`contracts` on); a deploy
//! build has neither it nor anything here. Nothing is evaluated again for the report. What failed
//! follows from the shape of the clause alone, so the report is text fixed at compile time, from
//! the source of the part:
//!
//! - `a && b && c` is checked as three guards in order, each naming itself (`failed: b`): the same
//!   clause, and the same order of evaluation, as a single `&&`;
//! - `a || b` failed only when every disjunct did (`none held:`, each named);
//! - `p implies q` failed only when `p` held and `q` did not (`the antecedent held: p`, `failed: q`).
//!
//! The values are the ones the message already prints: each argument, and `result` of an `ensures`.
//! A clause that is none of these keeps its message and its single guard.

use bynk_syntax::ast::{BinOp, Contract, Expr, ExprKind};

use super::functions::{ContractSite, contract_guard_if_stmt};
use crate::emitter::Pre;
use crate::emitter::lower::expect_narrowing::narrowing_proof_cond;
use crate::emitter::lower_ctx::LowerCtx;
use crate::emitter::lower_stmt::{Body, Item};

/// What builds a clause's message for a head: the template's parts, and the values shown between.
pub(super) type Message<'a> = &'a dyn Fn(&str) -> (Vec<String>, Vec<bynk_ts::TsExpr>);

fn peel(mut e: &Expr) -> &Expr {
    while let ExprKind::Paren(inner) = &e.kind {
        e = inner;
    }
    e
}

/// `e` as the list of its top-level `&&` operands, `[e]` when it is not one.
fn conjuncts(e: &Expr) -> Vec<&Expr> {
    if let ExprKind::BinOp(BinOp::And, l, r) = &peel(e).kind {
        let mut parts = conjuncts(l);
        parts.push(r);
        parts
    } else {
        vec![e]
    }
}

/// The operands of a top-level `||`, `[e]` when it is not one.
fn disjuncts(e: &Expr) -> Vec<&Expr> {
    if let ExprKind::BinOp(BinOp::Or, l, r) = &peel(e).kind {
        let mut parts = disjuncts(l);
        parts.push(r);
        parts
    } else {
        vec![e]
    }
}

/// Whether an `is` that binds names sits in the connectives of `e`: a later part may read them, and
/// they are in scope only inside the one lowering of the clause, so such a clause is not split.
fn binds_names(e: &Expr) -> bool {
    if let ExprKind::BinOp(BinOp::And | BinOp::Or | BinOp::Implies, l, r) = &peel(e).kind {
        binds_names(l) || binds_names(r)
    } else if let ExprKind::Is { pattern, .. } = &peel(e).kind {
        !pattern.bound_names().is_empty()
    } else {
        false
    }
}

/// Text for a template literal: the backslash, the backtick and `${` kept as written.
fn template_text(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${")
}

/// What a failed `part` adds to the message, fixed by its shape; empty when the clause is not
/// compound or the unit has no source to quote.
fn detail(part: &Expr, compound: bool, cx: &LowerCtx) -> String {
    if !compound {
        return String::new();
    }
    let src = |e: &Expr| {
        cx.module
            .unit_snippet(peel(e).span)
            .map(|t| template_text(&t))
    };
    let part = peel(part);
    let ors = disjuncts(part);
    let text = if ors.len() > 1 {
        let named: Option<Vec<String>> = ors.iter().map(|d| src(d)).collect();
        named.map(|n| {
            let lines: Vec<String> = n.iter().map(|t| ["\n    failed: ", t].concat()).collect();
            ["\n  none held:", &lines.concat()].concat()
        })
    } else if let ExprKind::BinOp(BinOp::Implies, p, q) = &part.kind {
        src(p)
            .zip(src(q))
            .map(|(p, q)| ["\n  the antecedent held: ", &p, "\n  failed: ", &q].concat())
    } else {
        src(part).map(|t| ["\n  failed: ", &t].concat())
    };
    text.unwrap_or_default()
}

/// The guards of one `requires`/`ensures` clause, in `body`. `message` builds the template parts
/// and the shown values of the message for a given head (`contract_message`).
pub(super) fn clause_guards(
    body: &mut Body,
    clause: &Contract,
    head: &str,
    site: ContractSite<'_>,
    cx: &mut LowerCtx,
    message: Message,
) {
    // A clause whose `is` binds names is one guard with its plain message, as it always was.
    let parts = if binds_names(&clause.predicate) {
        vec![&clause.predicate]
    } else {
        conjuncts(&clause.predicate)
    };
    let compound = !binds_names(&clause.predicate)
        && (parts.len() > 1
            || matches!(
                &peel(&clause.predicate).kind,
                ExprKind::BinOp(BinOp::Or | BinOp::Implies, ..)
            ));
    for part in parts {
        let mut pre = Pre::new();
        let pred = pre.lower_node(part, cx);
        body.extend(pre.items());
        // TypeScript narrows what an earlier guard (or an earlier operand) compared with a
        // literal; a later comparison of it is widened.
        let pred = narrowing_proof_cond(pred, cx);
        let (mut parts, shown) = message(head);
        let extra = detail(part, compound, cx);
        if let Some(last) = parts.last_mut() {
            last.push_str(&extra);
        }
        body.push(Item::Node(Box::new(contract_guard_if_stmt(
            pred,
            parts,
            shown,
            site,
            &clause.name.name,
        ))));
    }
}
