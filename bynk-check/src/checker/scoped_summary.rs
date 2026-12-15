//! #5424: callee summaries for the scoped-resource rule (#5400).
//!
//! While a scoped resource is in scope, an opaque argument (an effect, a function, a stream) is
//! refused at a call to a user function, because the function could run it after the scope ends. A
//! helper that only applies its argument (`retry(3, () => c.readLine())`) never does, so it need
//! not be refused. This module answers, for one parameter of one declared function, whether the
//! body may run, keep or hand off that parameter after the function returns: [`may_outlive`].
//!
//! The summary reads the callee's body and, when the body passes the parameter on to another
//! function, that function's own summary (slice 2). It uses no types and no resolution of the
//! callee's other calls: a call is followed by name, and only where the name can be known to mean
//! the same function in the callee's body as in the caller's scope: where the function is declared
//! in the same file as the body that names it (see [`resolve`]).
//!
//! The summary relies on three facts about calls, each pinned by a `5424_scoped_summary_*` fixture:
//! argument `j` is parameter `j` (`self` is not in `params`, and there are no named or defaulted
//! arguments); a call of a bare name that is the function's own is the function, whatever a pattern
//! binding or lambda parameter is called (the resolver holds it to the function's own arity); and a
//! qualified call is not a `Call` of a bare name, so it is never taken for recursion.
//!
//! **Soundness.** A parameter `p` is "no" only when every occurrence of `p` in the body (a bare
//! name or an application `p(..)`, found by name, so a shadowing binder only adds occurrences) is
//! one of three shapes, and in no other:
//!
//! 1. the value of an effect-let (`let r <- p(..)`, or `p`): it is run now, and finished before the
//!    next statement;
//! 2. a returned value (the block's tail, or an arm or branch in tail position): it leaves the
//!    function, and the caller meets it as the value of the call, which is an opaque argument, a
//!    detached effect or a closure result, each of which the rule already refuses while the resource
//!    is in scope;
//! 3. passed as a bare argument to a call of a function we can see into, in any position: then `p`
//!    outlives the call exactly when that function's parameter in that position does.
//!
//! Case 3 makes the question a graph: a node is a function's parameter, and an edge says "this one is
//! passed to that one". A node "may" outlive the call when its own body has an escaping occurrence,
//! and so does every node with an edge to a "may" node. That is the greatest fixpoint over the
//! reachable graph: a cycle (a recursive `retry`, a mutually recursive pair) of only safe uses
//! backgrounds nothing, and an escaping occurrence anywhere in it spreads "may" round the whole
//! cycle. The issue's "recursion counts as may" would refuse a recursive `retry`; this does not.
//!
//! Every other shape is "may": a method call (`p.detach()`, and every kernel method, so the
//! allowlist of methods that run their argument synchronously is empty for now), a lambda that
//! mentions `p`, a plain `let`, a record, list, option or `Ok`/`Err` holding `p`, `p` given to a
//! function that cannot be followed (a method, a static, a function value, a function of another
//! file, which the callee's scope may mean differently), a contract that mentions `p`, and a `let … else`.

use std::collections::HashMap;
use std::sync::Arc;

use bynk_syntax::ast::{Block, Expr, ExprKind, FnDecl, FnName, MatchBody, Statement};
use bynk_syntax::span::{FileId, Span};

/// The functions the caller's unit can see, by name.
pub(super) struct Scope<'a> {
    pub fns: &'a HashMap<String, Arc<FnDecl>>,
}

/// One parameter of one function.
struct Node {
    decl: Arc<FnDecl>,
    index: usize,
}

/// The most nodes one question explores. A chain longer than this is "may", which only refuses.
const LIMIT: usize = 256;

/// Whether the body of `decl` may run, keep or hand off its parameter `index` after returning.
pub(super) fn may_outlive(decl: &Arc<FnDecl>, index: usize, scope: &Scope) -> bool {
    let mut nodes = vec![Node {
        decl: decl.clone(),
        index,
    }];
    let mut ids: HashMap<(Span, usize), usize> = HashMap::from([((key(decl), index), 0)]);
    let mut local: Vec<bool> = Vec::new();
    let mut edges: Vec<Vec<usize>> = Vec::new();
    let mut at = 0;
    while at < nodes.len() {
        if nodes.len() > LIMIT {
            return true;
        }
        let (escapes, passed) = analyse(&nodes[at], scope);
        local.push(escapes);
        let mut out = Vec::new();
        for (decl, index) in passed {
            let id = *ids.entry((key(&decl), index)).or_insert_with(|| {
                nodes.push(Node { decl, index });
                nodes.len() - 1
            });
            out.push(id);
        }
        edges.push(out);
        at += 1;
    }
    // A node "may" outlive the call when its body does, or when it hands the parameter to one that does.
    let mut may = local;
    loop {
        let mut changed = false;
        for n in 0..nodes.len() {
            if !may[n] && edges[n].iter().any(|&t| may[t]) {
                may[n] = true;
                changed = true;
            }
        }
        if !changed {
            return may[0];
        }
    }
}

/// A function's identity: where its name is declared.
fn key(decl: &FnDecl) -> Span {
    decl.name.ident().span
}

/// The function `name` means in the body of `from`, when that is the one the caller's scope shows
/// under `name`. A call by name is the top-level function even where a local binding has the same
/// name: a lambda or function parameter, a match or `is` or `let … else` binder all lose to it in call
/// position, and a `let` of the name is refused (`let_shadows_fn`), so a local never takes the call
/// (`5424_scoped_chain_shadow_*` pin each). A name in a body means what its unit's scope makes it, and the caller's scope is not
/// that scope, so the two are matched only where they cannot differ: the function is declared in the
/// same file as `from`. A file declares a name once and a unit holds no import under a name it
/// declares, so `from`'s `name` is that declaration. A function in another file or unit (one the
/// callee's unit imports, a private one, one of a sibling file) is not followed, which only refuses.
fn resolve(name: &str, from: &FnDecl, scope: &Scope) -> Option<Arc<FnDecl>> {
    let target = scope.fns.get(name)?;
    if !matches!(target.name, FnName::Free(_)) {
        return None;
    }
    let file = key(from).file;
    (file != FileId::UNKNOWN && key(target).file == file).then(|| target.clone())
}

/// What one node's own body does with its parameter: whether it escapes there, and the parameters
/// it is passed to.
fn analyse(node: &Node, scope: &Scope) -> (bool, Vec<(Arc<FnDecl>, usize)>) {
    let decl = &node.decl;
    let Some(param) = decl.params.get(node.index) else {
        return (true, Vec::new());
    };
    let p = param.name.name.as_str();
    if p == "_" {
        return (false, Vec::new());
    }
    if decl
        .requires
        .iter()
        .chain(&decl.ensures)
        .any(|c| mentions(&c.predicate, p))
    {
        return (true, Vec::new());
    }
    let mut cx = Cx {
        p,
        from: decl,
        scope,
        passed: Vec::new(),
    };
    let escapes = escapes_block(&decl.body, &mut cx);
    (escapes, cx.passed)
}

struct Cx<'a> {
    /// The parameter's name.
    p: &'a str,
    /// The function whose body is read.
    from: &'a FnDecl,
    scope: &'a Scope<'a>,
    /// The parameters it was passed to, as found.
    passed: Vec<(Arc<FnDecl>, usize)>,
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
fn escapes(e: &Expr, cx: &mut Cx) -> bool {
    match &e.kind {
        ExprKind::Ident(_) => false,
        ExprKind::Paren(inner) => escapes(inner, cx),
        ExprKind::Call {
            name,
            args,
            bindings,
            ..
        } => {
            if bindings.is_some() {
                return mentions(e, cx.p);
            }
            let target = resolve(&name.name, cx.from, cx.scope);
            args.iter().enumerate().any(|(j, a)| {
                if !matches!(&a.kind, ExprKind::Ident(id) if id.name == cx.p) {
                    return mentions(a, cx.p);
                }
                // `p` itself, given on: it outlives the call as the parameter it is given to does.
                match &target {
                    Some(callee) if callee.params.len() == args.len() => {
                        cx.passed.push((callee.clone(), j));
                        false
                    }
                    _ => true,
                }
            })
        }
        ExprKind::Block(b) => escapes_block(b, cx),
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => mentions(cond, cx.p) || escapes_block(then_block, cx) || escapes_block(else_block, cx),
        ExprKind::Match {
            discriminant, arms, ..
        } => {
            mentions(discriminant, cx.p)
                || arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(|g| mentions(g, cx.p))
                        || match &arm.body {
                            MatchBody::Expr(e) => escapes(e, cx),
                            MatchBody::Block(b) => escapes_block(b, cx),
                        }
                })
        }
        _ => mentions(e, cx.p),
    }
}

fn escapes_block(b: &Block, cx: &mut Cx) -> bool {
    let statement = |s: &Statement, cx: &mut Cx| match s {
        Statement::EffectLet(l) if l.principal.is_none() && l.let_else.is_none() => {
            escapes(&l.value, cx)
        }
        Statement::Let(l) | Statement::EffectLet(l) if l.let_else.is_some() => true,
        other => {
            let mut exprs = Vec::new();
            bynk_syntax::ast::statement_exprs(other, &mut exprs);
            exprs.into_iter().any(|e| mentions(e, cx.p))
        }
    };
    b.statements.iter().any(|s| statement(s, cx)) || escapes(&b.tail, cx)
}
