//! #5366: the machine-applicable fix for v0.644.0's `on schedule` change, where the scheduled time
//! became an `Instant`. A handler declared `(at: Int)` is `bynk.cron.bad_params`; the fix declares
//! `at: Instant` and reads the number where the body had used it as one, `at.toEpochMillis()`, which is
//! exactly the number the parameter held.
//!
//! The rewrite is offered only when it is exact. Every use of the parameter is a bare read of its
//! name, so each takes `.toEpochMillis()` after it; a body that binds the same name again (a `let`, a
//! lambda parameter, a match pattern, a pattern in `let … else`) could make a read mean something
//! else, so such a handler is left alone and keeps its diagnostic.

use bynk_syntax::ast::{
    BaseType, Block, Expr, ExprKind, Handler, MatchBody, Param, Pattern, Statement, TypeRef,
    expr_children,
};
use bynk_syntax::span::Span;

/// The edits that turn `param: Int` of `handler` into `param: Instant` with each read of it as
/// `param.toEpochMillis()`, or `None` when the parameter is not a plain `Int` or the body binds its
/// name again.
pub(crate) fn int_param_to_instant(
    handler: &Handler,
    param: &Param,
) -> Option<Vec<(Span, String)>> {
    let TypeRef::Base(BaseType::Int, type_span) = &param.type_ref else {
        return None;
    };
    let name = param.name.name.as_str();
    let mut scan = Scan {
        name,
        rebound: false,
        reads: Vec::new(),
    };
    scan.block(&handler.body);
    if scan.rebound {
        return None;
    }
    let mut edits = vec![(*type_span, "Instant".to_string())];
    edits.extend(scan.reads.into_iter().map(|read| {
        (
            Span::new_in(read.span.file, read.span.end, read.span.end),
            // A field shorthand, `Job { at }`, spells the field and its value once: it is written out
            // in full, `Job { at: at.toEpochMillis() }`, since the field still holds the number.
            if read.shorthand {
                format!(": {name}.toEpochMillis()")
            } else {
                ".toEpochMillis()".to_string()
            },
        )
    }));
    Some(edits)
}

/// A walk of a handler body for reads of one name and for anything that binds it again.
struct Scan<'n> {
    name: &'n str,
    rebound: bool,
    reads: Vec<Read>,
}

/// One read of the parameter: where its name ends, and whether it is a record field shorthand.
struct Read {
    span: Span,
    shorthand: bool,
}

impl Scan<'_> {
    fn block(&mut self, b: &Block) {
        for s in &b.statements {
            self.statement(s);
        }
        self.expr(&b.tail);
    }

    fn statement(&mut self, s: &Statement) {
        match s {
            Statement::Let(l) | Statement::EffectLet(l) => {
                self.rebound |= l.name.name == self.name;
                let mut exprs = Vec::new();
                bynk_syntax::ast::statement_exprs(s, &mut exprs);
                for e in exprs {
                    self.expr(e);
                }
            }
            Statement::Par(p) => {
                for s in &p.statements {
                    self.statement(s);
                }
            }
            Statement::Expect(_)
            | Statement::Do(_)
            | Statement::Assign(_)
            | Statement::Advance(_)
            | Statement::Seed(_)
            | Statement::Fire(_) => {
                let mut exprs = Vec::new();
                bynk_syntax::ast::statement_exprs(s, &mut exprs);
                for e in exprs {
                    self.expr(e);
                }
            }
        }
    }

    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Ident(id) if id.name == self.name => self.reads.push(Read {
                span: id.span,
                shorthand: false,
            }),
            ExprKind::RecordConstruction { fields, .. } => {
                // The one expression with a field written by its name alone: its value is the
                // same-named binding, which `expr_children` does not see.
                for f in fields {
                    match &f.value {
                        None if f.name.name == self.name => self.reads.push(Read {
                            span: f.name.span,
                            shorthand: true,
                        }),
                        None => {}
                        Some(v) => self.expr(v),
                    }
                }
            }
            ExprKind::Block(b) => self.block(b),
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                self.expr(cond);
                self.block(then_block);
                self.block(else_block);
            }
            ExprKind::Match { discriminant, arms } => {
                self.expr(discriminant);
                for arm in arms {
                    self.rebound |= binds(&arm.pattern, self.name);
                    if let Some(g) = &arm.guard {
                        self.expr(g);
                    }
                    match &arm.body {
                        MatchBody::Expr(e) => self.expr(e),
                        MatchBody::Block(b) => self.block(b),
                    }
                }
            }
            ExprKind::Lambda(l) => {
                for p in &l.params {
                    self.rebound |= p.name.name == self.name
                        || p.pattern.as_ref().is_some_and(|p| binds(p, self.name));
                }
                self.expr(&l.body);
            }
            _ => {
                for c in expr_children(e) {
                    self.expr(c);
                }
            }
        }
    }
}

/// Whether `p` binds `name`.
fn binds(p: &Pattern, name: &str) -> bool {
    match p {
        Pattern::Wildcard(_) | Pattern::Literal { .. } | Pattern::Range(_) => false,
        Pattern::Binding(id) => id.name == name,
        Pattern::Variant { bindings, .. } => bindings.iter().any(|b| binds(b.pattern(), name)),
        Pattern::Record { fields, .. } => fields
            .iter()
            .any(|(f, p)| p.as_ref().map_or(f.name == name, |p| binds(p, name))),
        Pattern::List { elems, rest, .. } => {
            elems.iter().any(|p| binds(p, name))
                || rest
                    .as_ref()
                    .and_then(|r| r.binder.as_ref())
                    .is_some_and(|b| b.name == name)
        }
        Pattern::Refined { inner, .. } => binds(inner, name),
        Pattern::Or(alts, _) => alts.iter().any(|p| binds(p, name)),
        Pattern::As { inner, name: n, .. } => n.name == name || binds(inner, name),
    }
}
