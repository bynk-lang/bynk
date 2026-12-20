//! #5217: what a failed `expect` over `&&`, `||` or `implies` says. A failing top-level comparison
//! reports both operands and a failing `is` reports its subject; a compound predicate used to
//! report only its source. The report names the conjunct that failed, every disjunct of an `||`,
//! or the consequent of an `implies` whose antecedent held, each with its values.
//!
//! The report is a thunk the test runtime calls only on failure (`__bynkExpectCompound`, with the
//! `__bynkR…` reporters in `testing/expectation.ts`). It mirrors the predicate's own short-circuit,
//! so no operand is evaluated that the program did not evaluate, and a leaf is evaluated again
//! only when it is a place, a literal or arithmetic and comparison over them. A leaf whose truth
//! the failure already settles by elimination (the last conjunct of a failed `&&`, every disjunct
//! of a failed `||`, an `implies`' consequent) needs no evaluation at all, so it may be anything,
//! a call included: it is reported by its source alone.
//!
//! A predicate this cannot report keeps its source-only message: one with an `is` that binds
//! names (a later conjunct may use them, in scope only inside the predicate's own lowering), one
//! whose operands would hoist statements, and one where a leaf that must be evaluated is not
//! re-evaluable (a call before the deciding conjunct).

use bynk_syntax::ast::{BinOp, ChainLink, Expr, ExprKind, UnaryOp};
use bynk_ts::TsExpr;

use super::super::expect_op::comparison_op_symbol;
use super::super::lower_ctx::LowerCtx;
use super::Pre;
use super::expect::expect_source_text_raw;
use super::expect_literals::shown;
use crate::ts_build::{arrow, bool_lit, call, ident, num_lit, str_lit};

/// How deep a nested connective is reported: below it, a subtree is its source alone.
const MAX_DEPTH: usize = 6;

/// The printer a comparison's values go through, by name: the one a top-level `expect a == b`
/// uses for its left operand, so a leaf shows its values exactly as that does.
pub(in crate::emitter) type Shower<'a> =
    &'a dyn Fn(&Expr, &mut LowerCtx) -> (&'static str, Option<TsExpr>);

/// A connective, flattened: `a && b && c` is one list.
enum Conn<'e> {
    And(Vec<&'e Expr>),
    Or(Vec<&'e Expr>),
    Implies(&'e Expr, &'e Expr),
}

/// One predicate that decides nothing further: what a leaf of the tree is.
enum Leaf<'e> {
    /// `l == r` and the other comparisons, over operands that can be evaluated again.
    Compare(BinOp, &'e Expr, &'e Expr),
    /// `place is pattern`, the pattern binding nothing.
    Is(&'e Expr),
    /// A `Bool` name or field path.
    Place(&'e Expr),
    /// Anything else, reported by its source.
    Plain,
}

fn peel(mut e: &Expr) -> &Expr {
    while let ExprKind::Paren(inner) = &e.kind {
        e = inner;
    }
    e
}

fn connective(e: &Expr) -> Option<Conn<'_>> {
    fn flatten<'e>(e: &'e Expr, op: BinOp, out: &mut Vec<&'e Expr>) {
        if let ExprKind::BinOp(o, l, r) = &peel(e).kind
            && *o == op
        {
            flatten(l, op, out);
            out.push(r);
        } else {
            out.push(e);
        }
    }
    if let ExprKind::BinOp(op @ (BinOp::And | BinOp::Or), ..) = &peel(e).kind {
        let mut parts = Vec::new();
        flatten(e, *op, &mut parts);
        Some(if *op == BinOp::And {
            Conn::And(parts)
        } else {
            Conn::Or(parts)
        })
    } else if let ExprKind::BinOp(BinOp::Implies, l, r) = &peel(e).kind {
        Some(Conn::Implies(l, r))
    } else {
        None
    }
}

/// A name or a field path: re-reading it has no effect.
fn is_place(e: &Expr) -> bool {
    match e.kind.chain_link() {
        Some(ChainLink::Root(_)) => true,
        Some(ChainLink::Field { receiver, .. } | ChainLink::Paren(receiver)) => is_place(receiver),
        None => false,
    }
}

/// An expression that is safe to evaluate again: literals, places, and arithmetic and comparison
/// over them. A call is never one.
fn re_evaluable(e: &Expr) -> bool {
    if matches!(
        &e.kind,
        ExprKind::IntLit { .. }
            | ExprKind::FloatLit { .. }
            | ExprKind::DecimalLit { .. }
            | ExprKind::DurationLit { .. }
            | ExprKind::StrLit(..)
            | ExprKind::BoolLit(_)
    ) {
        return true;
    }
    if let ExprKind::Paren(inner) | ExprKind::UnaryOp(UnaryOp::Neg | UnaryOp::Not, inner) = &e.kind
    {
        return re_evaluable(inner);
    }
    if let ExprKind::BinOp(op, l, r) = &e.kind {
        return !matches!(op, BinOp::Div) && re_evaluable(l) && re_evaluable(r);
    }
    is_place(e)
}

fn leaf<'e>(e: &'e Expr, cx: &LowerCtx) -> Leaf<'e> {
    let e = peel(e);
    if let ExprKind::BinOp(op, l, r) = &e.kind
        && comparison_op_symbol(*op).is_some()
        && re_evaluable(l)
        && re_evaluable(r)
    {
        return Leaf::Compare(*op, l, r);
    }
    if let ExprKind::Is { value, pattern } = &e.kind
        && is_place(value)
        && pattern.bound_names().is_empty()
        && !cx.roots_at_const(value)
    {
        return Leaf::Is(value);
    }
    if is_place(e) && !cx.roots_at_const(e) && is_bool(e, cx) {
        return Leaf::Place(e);
    }
    Leaf::Plain
}

fn is_bool(e: &Expr, cx: &LowerCtx) -> bool {
    use bynk_check::checker::Ty;
    cx.commons().expr_types.get(&e.id).is_some_and(|te| {
        matches!(
            &*cx.commons().tys().get(te.ty),
            Ty::Base(bynk_syntax::ast::BaseType::Bool)
        )
    })
}

/// Whether `e` can be evaluated again to learn whether it held: every leaf of it can.
fn evaluable(e: &Expr, cx: &LowerCtx) -> bool {
    match connective(e) {
        Some(Conn::And(parts) | Conn::Or(parts)) => parts.iter().all(|p| evaluable(p, cx)),
        Some(Conn::Implies(p, q)) => evaluable(p, cx) && evaluable(q, cx),
        None => !matches!(leaf(e, cx), Leaf::Plain),
    }
}

/// Whether an `is` that binds names sits anywhere in the connective tree.
fn binds_names(e: &Expr) -> bool {
    match connective(e) {
        Some(Conn::And(parts) | Conn::Or(parts)) => parts.iter().any(|p| binds_names(p)),
        Some(Conn::Implies(p, q)) => binds_names(p) || binds_names(q),
        None => {
            matches!(&peel(e).kind, ExprKind::Is { pattern, .. } if !pattern.bound_names().is_empty())
        }
    }
}

/// The places inside `e`, once each, in source order, other than `e` itself.
fn places_inside<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
    if is_place(e) {
        return;
    }
    if let ExprKind::Paren(inner) | ExprKind::UnaryOp(_, inner) = &e.kind {
        places_inside_or_self(inner, out);
    } else if let ExprKind::BinOp(_, l, r) = &e.kind {
        places_inside_or_self(l, out);
        places_inside_or_self(r, out);
    }
}

fn places_inside_or_self<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
    if is_place(e) {
        out.push(e);
    } else {
        places_inside(e, out);
    }
}

struct Gen<'a, 'c, 'x> {
    cx: &'c mut LowerCtx<'x>,
    shower: Shower<'a>,
}

impl Gen<'_, '_, '_> {
    fn src(&self, e: &Expr) -> String {
        expect_source_text_raw(self.cx, peel(e).span)
    }

    /// `e` lowered, or `None` when it would hoist a statement.
    fn low(&mut self, e: &Expr) -> Option<TsExpr> {
        let mut pre = Pre::new();
        let node = pre.lower_node(e, self.cx);
        pre.is_empty().then_some(node)
    }

    fn plain(&self, e: &Expr, held: bool) -> TsExpr {
        call(
            ident("__bynkRPlain"),
            vec![str_lit(self.src(e)), bool_lit(held)],
        )
    }

    /// The report of `e`, known to be false.
    fn report_false(&mut self, e: &Expr, depth: usize) -> Option<TsExpr> {
        if depth > MAX_DEPTH {
            return Some(self.plain(e, false));
        }
        match connective(e) {
            Some(Conn::And(parts)) => {
                let last = parts.len() - 1;
                let mut items = Vec::new();
                for (i, p) in parts.iter().enumerate() {
                    let mut entries = Vec::new();
                    if i < last {
                        // Evaluated again to find the first that failed.
                        if !evaluable(p, self.cx) {
                            return None;
                        }
                        let cond = self.low(p)?;
                        entries.push(("held".to_string(), arrow(Vec::new(), cond)));
                    }
                    let report = self.report_false(p, depth + 1)?;
                    entries.push(("report".to_string(), arrow(Vec::new(), report)));
                    items.push(TsExpr::object(entries));
                }
                Some(call(ident("__bynkRFirstFalse"), vec![TsExpr::array(items)]))
            }
            Some(Conn::Or(parts)) => {
                let mut items = Vec::new();
                for p in &parts {
                    let report = self.report_false(p, depth + 1)?;
                    items.push(arrow(Vec::new(), report));
                }
                Some(call(ident("__bynkRAllFalse"), vec![TsExpr::array(items)]))
            }
            Some(Conn::Implies(p, q)) => {
                let antecedent = self.report_true(p, depth + 1)?;
                let consequent = self.report_false(q, depth + 1)?;
                Some(call(
                    ident("__bynkRImplies"),
                    vec![arrow(Vec::new(), antecedent), arrow(Vec::new(), consequent)],
                ))
            }
            None => self.leaf_report(e, false),
        }
    }

    /// The report of `e`, known to be true (an antecedent that held).
    fn report_true(&mut self, e: &Expr, depth: usize) -> Option<TsExpr> {
        if connective(e).is_some() || depth > MAX_DEPTH {
            return Some(self.plain(e, true));
        }
        self.leaf_report(e, true)
    }

    fn leaf_report(&mut self, e: &Expr, held: bool) -> Option<TsExpr> {
        let src = self.src(e);
        match leaf(e, self.cx) {
            Leaf::Compare(op, l, r) => {
                let sym = comparison_op_symbol(op)?;
                let (lv, rv) = (self.low(l)?, self.low(r)?);
                let (show, lshape) = (self.shower)(l, self.cx);
                let (rshow, rshape) = (self.shower)(r, self.cx);
                let mut args = vec![
                    str_lit(src),
                    str_lit(sym),
                    bool_lit(held),
                    arrow(Vec::new(), shown(show, lv, lshape)),
                    arrow(Vec::new(), shown(rshow, rv, rshape)),
                ];
                if !held {
                    // The names inside an operand that is a computation, each once.
                    let mut inside = Vec::new();
                    places_inside(l, &mut inside);
                    places_inside(r, &mut inside);
                    let mut seen = Vec::new();
                    let mut names = Vec::new();
                    for place in inside {
                        let text = self.src(place);
                        if seen.contains(&text) {
                            continue;
                        }
                        seen.push(text.clone());
                        let value = self.low(place)?;
                        let (pshow, pshape) = (self.shower)(place, self.cx);
                        names.push(TsExpr::array(vec![
                            str_lit(text),
                            arrow(Vec::new(), shown(pshow, value, pshape)),
                        ]));
                    }
                    if !names.is_empty() {
                        args.push(TsExpr::array(names));
                    }
                }
                Some(call(ident("__bynkRCompare"), args))
            }
            Leaf::Is(value) | Leaf::Place(value) => {
                let ty = self
                    .cx
                    .commons()
                    .expr_types
                    .get(&value.id)
                    .map(|te| te.ty)?;
                let label = self.src(value);
                let node = self.low(value)?;
                let thunk = match super::expect_was::was_of(ty, &node, self.cx) {
                    super::expect_was::Was::Static(text) => arrow(Vec::new(), str_lit(text)),
                    super::expect_was::Was::Encoded { thunk } => thunk,
                };
                Some(call(
                    ident("__bynkRWas"),
                    vec![str_lit(src), bool_lit(held), str_lit(label), thunk],
                ))
            }
            Leaf::Plain => Some(self.plain(e, held)),
        }
    }
}

/// The thunk that builds the report of a failed `expect predicate`, when `predicate` is an `&&`,
/// `||` or `implies` this can report, else `None` (the failure keeps its source-only message).
pub(in crate::emitter) fn compound_report(
    predicate: &Expr,
    cx: &mut LowerCtx,
    shower: Shower,
) -> Option<TsExpr> {
    connective(predicate)?;
    if binds_names(predicate) {
        return None;
    }
    // The report runs where TypeScript has narrowed every read the claim compared (#5217).
    let mut reads = Vec::new();
    reads_of(predicate, cx, &mut reads);
    let before = super::expect_narrowing::assume_narrowed(&reads, cx);
    let mut generator = Gen { cx, shower };
    let report = generator.report_false(predicate, 0);
    super::expect_narrowing::restore_narrowed(before, cx);
    Some(arrow(Vec::new(), report?))
}

/// The places `e` reads, lowered, so each can be marked narrowed.
fn reads_of(e: &Expr, cx: &mut LowerCtx, out: &mut Vec<TsExpr>) {
    match connective(e) {
        Some(Conn::And(parts) | Conn::Or(parts)) => {
            parts.iter().for_each(|p| reads_of(p, cx, out));
        }
        Some(Conn::Implies(p, q)) => {
            reads_of(p, cx, out);
            reads_of(q, cx, out);
        }
        None => {
            let mut places = Vec::new();
            match leaf(e, cx) {
                Leaf::Compare(_, l, r) => {
                    for operand in [l, r] {
                        places_inside_or_self(operand, &mut places);
                    }
                }
                Leaf::Is(value) | Leaf::Place(value) => places.push(value),
                Leaf::Plain => {}
            }
            for place in places {
                let mut pre = Pre::new();
                let node = pre.lower_node(place, cx);
                if pre.is_empty() {
                    out.push(node);
                }
            }
        }
    }
}

/// `__bynkExpectCompound(location, start, end, head, build)`: the failure to throw.
pub(in crate::emitter) fn compound_failure(
    location: &str,
    (start, end): (usize, usize),
    head: &str,
    build: TsExpr,
) -> TsExpr {
    call(
        ident("__bynkExpectCompound"),
        vec![
            str_lit(location),
            num_lit(start.to_string()),
            num_lit(end.to_string()),
            str_lit(head),
            build,
        ],
    )
}

/// `if (!(cond)) { throw __bynkExpectCompound(location, start, end, head, build); }`: the statement
/// form of a compound report.
pub(in crate::emitter) fn guard(
    cond: TsExpr,
    location: &str,
    span: (usize, usize),
    src: &str,
    build: TsExpr,
) -> bynk_ts::TsStmt {
    use bynk_ts::{TsStmt, TsUnaryOp};
    let head = ["expect ", src].concat();
    let throw = TsStmt::throw_stmt(compound_failure(location, span, &head, build), None);
    TsStmt::if_stmt(
        TsExpr::Unary {
            op: TsUnaryOp::Not,
            expr: Box::new(TsExpr::Paren(Box::new(cond))),
        },
        TsStmt::inline_block(vec![throw], None),
        None,
    )
}

/// [`compound_report`] with the printers a top-level comparison's operands use (#2622, #5216).
pub(in crate::emitter) fn report(predicate: &Expr, cx: &mut LowerCtx) -> Option<TsExpr> {
    // #5255: a failed observation lists the calls that were recorded.
    if let Some(observed) = super::expect_observed::report(predicate, cx) {
        return Some(observed);
    }
    compound_report(predicate, cx, &|e, cx| {
        (
            super::expect_literals::operand_show(e, cx),
            super::expect_literals::operand_shape(e, cx),
        )
    })
}
