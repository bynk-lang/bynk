//! Which mutants lose a name their code still uses (#5746).
//!
//! `x is Some(s) && s == "a"` binds `s` for what follows the `&&`. Made `||`, the test proves nothing, so
//! `s` is an unknown name and no build of the mutant can succeed. The same goes for a condition made `true`
//! or `false` when the branch it guards uses what it bound. `bynk test --mutate` skips such a site.
//!
//! A name that something else also binds around the use (a parameter, an earlier `let`) still resolves
//! without the test, so its mutant is kept.

use bynk_check::narrowing::matched_is_tests;
use bynk_syntax::ast::{
    BinOp, Block, CommonsItem, Expr, ExprKind, FieldInit, MatchBody, Statement, expr_children,
    statement_exprs,
};
use bynk_syntax::span::Span;
use std::collections::HashMap;

/// One read of a bound name: where it is, and whether another binding of the name is in scope there too.
struct Use {
    at: usize,
    shadows: bool,
}

/// An item's bodies, read for what its `is` tests bind and where each binding is used.
#[derive(Default)]
pub struct IsBindings<'a> {
    /// The uses of each binding, by the offset its name is written at.
    uses: HashMap<usize, Vec<Use>>,
    /// Every `&&` and `||`: its two sides.
    operators: Vec<(BinOp, &'a Expr, &'a Expr)>,
    /// Every `if` condition.
    conditions: Vec<&'a Expr>,
    /// The bindings in scope, innermost last.
    scope: Vec<(&'a str, usize)>,
    /// The spans of the item's bodies and rules.
    bodies: Vec<Span>,
}

impl<'a> IsBindings<'a> {
    /// Read `item`. `outer` answers whether the item declares a name (a parameter, a key, a store) outside
    /// its bodies, whose spans it is given.
    pub fn of(item: &'a CommonsItem, outer: &dyn Fn(&str, &[Span]) -> bool) -> Self {
        let mut b = Self::default();
        match item {
            CommonsItem::Fn(f) => {
                for c in f.requires.iter().chain(&f.ensures) {
                    b.rule(&c.predicate);
                }
                b.body(&f.body);
            }
            CommonsItem::Service(s) => s.handlers.iter().for_each(|h| b.body(&h.body)),
            CommonsItem::Agent(a) => {
                for c in &a.invariants {
                    b.rule(&c.predicate);
                }
                for c in &a.transitions {
                    b.rule(&c.predicate);
                }
                a.handlers.iter().for_each(|h| b.body(&h.body));
            }
            CommonsItem::Provider(p) => p.ops.iter().for_each(|o| b.body(&o.body)),
            CommonsItem::Const(c) => b.rule(&c.init),
            CommonsItem::Type(_)
            | CommonsItem::Capability(_)
            | CommonsItem::Actor(_)
            | CommonsItem::Messages(_)
            | CommonsItem::Event(_)
            | CommonsItem::Asset(_)
            | CommonsItem::Embed(_) => {}
        }
        // A name the item declares outside its bodies is in scope at every use.
        for test in b.is_binders() {
            if outer(test.0, &b.bodies) {
                b.uses.remove(&test.1);
            }
        }
        b
    }

    fn body(&mut self, block: &'a Block) {
        self.bodies.push(block.span);
        self.block(block);
    }

    /// A clause's predicate or a constant's value.
    fn rule(&mut self, e: &'a Expr) {
        self.bodies.push(e.span);
        self.expr(e);
    }

    /// Whether replacing `start..end` leaves a name unbound: the text is an `&&` or `||` that is swapped for
    /// the other, or an `if` condition that is made a constant.
    pub fn loses_a_name(&self, start: usize, end: usize) -> bool {
        self.operators.iter().any(|(op, l, r)| {
            l.span.end <= start
                && end <= r.span.start
                && [l, r]
                    .iter()
                    .any(|side| self.escapes(side, *op == BinOp::And))
        }) || self.conditions.iter().any(|c| {
            (c.span.start, c.span.end) == (start, end)
                && (self.escapes(c, true) || self.escapes(c, false))
        })
    }

    /// Whether a name `e` binds when it is `outcome` is used outside `e`, with no other binding of it there.
    fn escapes(&self, e: &Expr, outcome: bool) -> bool {
        binders(e, outcome).into_iter().any(|(_, at)| {
            self.uses.get(&at).is_some_and(|uses| {
                uses.iter()
                    .any(|u| !u.shadows && !(e.span.start <= u.at && u.at < e.span.end))
            })
        })
    }

    /// Every binding an operator's side or a condition makes.
    fn is_binders(&self) -> Vec<(&'a str, usize)> {
        self.operators
            .iter()
            .flat_map(|(_, l, r)| [*l, *r])
            .chain(self.conditions.iter().copied())
            .flat_map(|e| [true, false].into_iter().flat_map(|o| binders(e, o)))
            .collect()
    }

    fn read(&mut self, name: &str, at: usize) {
        let mut found = self.scope.iter().rev().filter(|(n, _)| *n == name);
        if let Some(&(_, binder)) = found.next() {
            let shadows = found.next().is_some();
            self.uses
                .entry(binder)
                .or_default()
                .push(Use { at, shadows });
        }
    }

    /// Walk with `names` in scope, then drop them.
    fn within(&mut self, names: Vec<(&'a str, usize)>, walk: impl FnOnce(&mut Self)) {
        let outer = self.scope.len();
        self.scope.extend(names);
        walk(self);
        self.scope.truncate(outer);
    }

    fn block(&mut self, block: &'a Block) {
        self.within(Vec::new(), |b| {
            block.statements.iter().for_each(|s| b.statement(s));
            b.expr(&block.tail);
        });
    }

    fn statement(&mut self, s: &'a Statement) {
        if let Statement::Par(p) = s {
            p.statements.iter().for_each(|s| self.statement(s));
            return;
        }
        let mut exprs = Vec::new();
        statement_exprs(s, &mut exprs);
        exprs.into_iter().for_each(|e| self.expr(e));
        if let Statement::Let(l) | Statement::EffectLet(l) = s {
            self.scope.push((&l.name.name, l.name.span.start));
        }
    }

    /// A record's shorthand fields read the names they are written as.
    fn shorthands(&mut self, fields: &'a [FieldInit]) {
        for f in fields.iter().filter(|f| f.value.is_none()) {
            self.read(&f.name.name, f.name.span.start);
        }
    }

    fn expr(&mut self, e: &'a Expr) {
        if let ExprKind::BinOp(op @ (BinOp::And | BinOp::Or | BinOp::Implies), l, r) = &e.kind {
            if *op != BinOp::Implies {
                self.operators.push((*op, l, r));
            }
            self.expr(l);
            // The right of an `||` sees nothing the left binds (`bynk_check::narrowing`).
            let names = if *op == BinOp::Or {
                Vec::new()
            } else {
                binders(l, true)
            };
            self.within(names, |b| b.expr(r));
        } else if let ExprKind::If {
            cond,
            then_block,
            else_block,
        } = &e.kind
        {
            self.conditions.push(cond);
            self.expr(cond);
            self.within(binders(cond, true), |b| b.block(then_block));
            self.within(binders(cond, false), |b| b.block(else_block));
        } else if let ExprKind::Match { discriminant, arms } = &e.kind {
            self.expr(discriminant);
            for arm in arms {
                let names = arm.pattern.bound_names();
                let names = names.iter().map(|n| (n.name.as_str(), n.span.start));
                self.within(names.collect(), |b| {
                    arm.guard.iter().for_each(|g| b.expr(g));
                    match &arm.body {
                        MatchBody::Expr(e) => b.expr(e),
                        MatchBody::Block(block) => b.block(block),
                    }
                });
            }
        } else if let ExprKind::Lambda(l) = &e.kind {
            let names = l.params.iter();
            let names = names.map(|p| (p.name.name.as_str(), p.name.span.start));
            self.within(names.collect(), |b| b.expr(&l.body));
        } else if let ExprKind::Block(block) = &e.kind {
            self.block(block);
        } else {
            if let ExprKind::Ident(id) | ExprKind::Call { name: id, .. } = &e.kind {
                self.read(&id.name, id.span.start);
            } else if let ExprKind::RecordConstruction { fields, .. }
            | ExprKind::AnonRecord { fields, .. } = &e.kind
            {
                self.shorthands(fields);
            }
            expr_children(e).into_iter().for_each(|c| self.expr(c));
        }
    }
}

/// The names the `is` tests of `e` bind when `e` is `outcome`, with where each is written.
fn binders(e: &Expr, outcome: bool) -> Vec<(&str, usize)> {
    matched_is_tests(e, outcome)
        .into_iter()
        .flat_map(|t| {
            if let ExprKind::Is { pattern, .. } = &t.kind {
                pattern.bound_names()
            } else {
                Vec::new()
            }
        })
        .map(|n| (n.name.as_str(), n.span.start))
        .collect()
}
