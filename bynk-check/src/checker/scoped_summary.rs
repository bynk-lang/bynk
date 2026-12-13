//! #5424: callee summaries for the scoped-resource rule (#5400).
//!
//! While a scoped resource is in scope, an opaque argument (an effect, a function, a stream) is
//! refused at a call to a user function, because the function could run it after the scope ends. A
//! helper that only applies its argument (`retry(3, () => c.readLine())`) never does, so it need
//! not be refused. This module answers, for one parameter of one declared function, whether the
//! body may run, keep or hand off that parameter after the function returns: [`may_outlive`].
//!
//! The summary is a pure function of the callee's own declaration. It uses no types and no
//! resolution of the callee's calls, so it works for a function from any unit, and it is computed
//! where it is needed. The cost is precision: a call from the body to a function other than the
//! body's own is not followed, so such a parameter counts as "may".
//!
//! The summary relies on three facts about calls, each pinned by a `5424_scoped_summary_*` fixture:
//! argument `j` is parameter `j` (`self` is not in `params`, and there are no named or defaulted
//! arguments); a call of a bare name that is the function's own is the function, whatever a pattern
//! binding or lambda parameter is called (the resolver holds it to the function's own arity); and a
//! qualified call is not a `Call` of a bare name, so it is never taken for recursion.
//!
//! **Soundness.** A parameter `p` is "no" only when every occurrence of `p` in the body (a bare
//! name or an application `p(..)`, found by name, so a shadowing binder only adds occurrences) is
//! one of two shapes, and in no other:
//!
//! 1. the value of an effect-let (`let r <- p(..)`, or `p`): it is run now, and finished before the
//!    next statement;
//! 2. a returned value (the block's tail, or an arm or branch in tail position): it leaves the
//!    function, and the caller meets it as the value of the call, which is an opaque argument, a
//!    detached effect or a closure result, each of which the rule already refuses while the resource
//!    is in scope;
//!
//! or `p` is passed unchanged, in its own position, to a call of the function itself. That is the
//! greatest fixpoint over the one-node call graph: a cycle of only safe uses backgrounds nothing,
//! and any escaping occurrence anywhere in the body makes the parameter "may", cycle or not. The
//! issue's "recursion counts as may" would refuse a recursive `retry`; this does not.
//!
//! Every other shape is "may": a method call (`p.detach()`, and every kernel method, so the
//! allowlist of methods that run their argument synchronously is empty for now), a lambda that
//! mentions `p`, a plain `let`, a record, list, option or `Ok`/`Err` holding `p`, `p` given to any
//! other function, a contract that mentions `p`, and a `let … else`.

use bynk_syntax::ast::{Block, Expr, ExprKind, FnDecl, FnName, MatchBody, Statement};

/// Whether the body of `decl` may run, keep or hand off its parameter `index` after returning.
pub(super) fn may_outlive(decl: &FnDecl, index: usize) -> bool {
    let Some(param) = decl.params.get(index) else {
        return true;
    };
    let p = param.name.name.as_str();
    if p == "_" {
        return false;
    }
    if decl
        .requires
        .iter()
        .chain(&decl.ensures)
        .any(|c| mentions(&c.predicate, p))
    {
        return true;
    }
    let me = Me {
        p,
        index,
        name: match &decl.name {
            FnName::Free(id) => Some(id.name.as_str()),
            FnName::Method { .. } => None,
        },
    };
    escapes_block(&decl.body, &me)
}

struct Me<'a> {
    /// The parameter's name.
    p: &'a str,
    /// Its position, for a call of the function itself that passes it on in place.
    index: usize,
    /// The function's own name, when it is a free function (a method is not followed).
    name: Option<&'a str>,
}

/// Whether `p` occurs in `e`: a name, or an application of it. Found by name, so a binder that
/// shadows it adds occurrences and never hides one.
fn mentions(e: &Expr, p: &str) -> bool {
    match &e.kind {
        ExprKind::Ident(id) if id.name == p => true,
        ExprKind::Call { name, .. } if name.name == p => true,
        _ => bynk_syntax::ast::expr_children(e)
            .into_iter()
            .any(|c| mentions(c, p)),
    }
}

/// Whether `e`, in a position where its value is run now or returned, lets `p` escape.
fn escapes(e: &Expr, me: &Me) -> bool {
    match &e.kind {
        ExprKind::Ident(_) => false,
        ExprKind::Paren(inner) => escapes(inner, me),
        ExprKind::Call {
            name,
            args,
            bindings,
            ..
        } => {
            if bindings.is_some() {
                return mentions(e, me.p);
            }
            let own = me.name == Some(name.name.as_str());
            args.iter().enumerate().any(|(j, a)| {
                let in_place = own
                    && j == me.index
                    && matches!(&a.kind, ExprKind::Ident(id) if id.name == me.p);
                !in_place && mentions(a, me.p)
            })
        }
        ExprKind::Block(b) => escapes_block(b, me),
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => mentions(cond, me.p) || escapes_block(then_block, me) || escapes_block(else_block, me),
        ExprKind::Match {
            discriminant, arms, ..
        } => {
            mentions(discriminant, me.p)
                || arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(|g| mentions(g, me.p))
                        || match &arm.body {
                            MatchBody::Expr(e) => escapes(e, me),
                            MatchBody::Block(b) => escapes_block(b, me),
                        }
                })
        }
        _ => mentions(e, me.p),
    }
}

fn escapes_block(b: &Block, me: &Me) -> bool {
    let statement = |s: &Statement| match s {
        Statement::EffectLet(l) if l.principal.is_none() && l.let_else.is_none() => {
            escapes(&l.value, me)
        }
        Statement::Let(l) | Statement::EffectLet(l) if l.let_else.is_some() => true,
        other => {
            let mut exprs = Vec::new();
            bynk_syntax::ast::statement_exprs(other, &mut exprs);
            exprs.into_iter().any(|e| mentions(e, me.p))
        }
    };
    b.statements.iter().any(statement) || escapes(&b.tail, me)
}
