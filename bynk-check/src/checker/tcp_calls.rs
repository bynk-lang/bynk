//! #3518: the methods of a `Tcp` connection, and the rules that keep one inside the closure it was
//! handed to.
//!
//! A `TlsConn` or a `TcpConn` is a record the `bynk.cloudflare` adapter declares and the checker
//! gives its methods, as it does an `InboundRequest`: each method is a [`KernelOp::TcpConn`], which
//! the emitter calls on the runtime object that stands for the socket. The record carries a stream,
//! so it is not data: nothing can store it, send it or encode it, and it cannot be built (a record
//! literal of one is `bynk.tcp.connection_constructed`).
//!
//! A connection lives for the one closure `Tcp.withConnection` runs, and is closed when the closure
//! finishes. What lets it outlive that is refused:
//!
//! - **The result.** `T` may not contain a connection at any depth (an `Option`, a `Result`, a
//!   `List`, a record or a sum payload), nor anything that could hold one without showing it in its
//!   type: a function, an `Effect` that has not run, a `Stream`, a `Query` or a held resource.
//! - **Work that outlives the closure.** `.detach()`, and `.within(d)` and `.race(e)` (whose
//!   abandoned effect is handed to the execution context's `waitUntil`), would run an effect that
//!   names the connection after the socket is closed.
//!
//! Anything else a closure can do with it is a call, which finishes before the closure does: a call
//! to a function that takes it, a nested closure it is captured by, a capability operation (whose
//! arguments must serialise, which a connection does not).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::calls::{check_arg, record_kernel};
use super::{Ctx, NamedKind, Ty, TyId, type_of};
use crate::checker::ExprId;
use crate::kernel_op::{KernelOp, TcpConnOp};
use crate::tcp_options::{ConnKind, TlsMode, conn_kind_of};
use bynk_syntax::ast::{BaseType, Expr, ExprKind, Ident, TypeBody, TypeDecl};
use bynk_syntax::error::CompileError;
use bynk_syntax::span::Span;

/// Which connection type `name` names in the project's type table, if either.
pub(crate) fn conn_kind(
    name: &str,
    types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
) -> Option<ConnKind> {
    types.get(name).and_then(|d| conn_kind_of(d))
}

fn conn_ty(kind: ConnKind, ctx: &Ctx) -> TyId {
    ctx.tys.intern(Ty::Named {
        name: kind.name().to_string(),
        kind: NamedKind::Record,
        args: vec![],
    })
}

/// `TcpError` as the adapter declares it: a sum, named alike wherever it is imported.
fn tcp_error_ty(ctx: &Ctx) -> TyId {
    ctx.tys.intern(Ty::Named {
        name: "TcpError".to_string(),
        kind: NamedKind::Sum,
        args: vec![],
    })
}

/// The `Secret` type in scope: the `bynk` adapter's opaque `String`, found by its declaration.
fn secret_ty(ctx: &Ctx) -> TyId {
    let name = ctx
        .input
        .types
        .values()
        .find(|d| {
            crate::context_checks::secret_kind(d) == Some(crate::context_checks::SecretKind::Secret)
        })
        .map_or("Secret", |d| d.name.name.as_str())
        .to_string();
    ctx.tys.intern(Ty::Named {
        name,
        kind: NamedKind::Opaque(BaseType::String),
        args: vec![],
    })
}

/// A method call on a `TlsConn` or a `TcpConn`, or `None` when the receiver is neither.
pub(super) fn check_tcp_conn_call(
    recv_ty: TyId,
    method: &Ident,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    let Ty::Named { name, .. } = &*ctx.tys.get(recv_ty) else {
        return None;
    };
    let kind = conn_kind(name, &ctx.input.types)?;
    let name = kind.name();
    let tys = ctx.tys;
    let bytes = tys.intern(Ty::Base(BaseType::Bytes));
    let string = tys.intern(Ty::Base(BaseType::String));
    let int = tys.intern(Ty::Base(BaseType::Int));
    let unit = tys.intern(Ty::Unit);
    let stream = tys.intern(Ty::Stream(bytes));
    let err = tcp_error_ty(ctx);
    let done = |ok: TyId| tys.intern(Ty::Effect(tys.intern(Ty::Result(ok, err))));
    let op = TcpConnOp::from_name(&method.name);
    // `sendSecret` is a TLS connection's only, so a `Secret` cannot be written in the clear; and
    // `startTls` is a plaintext connection's only.
    if kind == ConnKind::Tcp && op == Some(TcpConnOp::SendSecret) {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                "a plaintext `TcpConn` has no `sendSecret`: a `Secret` is never written in the clear",
            )
            .with_note(
                "use an instance declared `@tls(on)`, or `@tls(starttls)` and upgrade with `startTls()` first, which gives a `TlsConn`",
            ),
        );
        discard(args, ctx);
        return Some(None);
    }
    if kind == ConnKind::Tls && op == Some(TcpConnOp::StartTls) {
        ctx.errors.push(
            CompileError::new(
                "bynk.tcp.starttls_unsupported",
                method.span,
                "this connection is TLS already: `startTls()` upgrades a plaintext one",
            )
            .with_note(
                "`startTls()` is on a `TcpConn`, from an instance declared `@tls(starttls)`",
            ),
        );
        discard(args, ctx);
        return Some(None);
    }
    // The upgrade is what `@tls(starttls)` is checked against, and the checker sees it only in the
    // closure `withConnection` runs: a helper that upgrades is out of sight (it would pass under
    // `@tls(off)` and read as `starttls_unused` under `starttls`).
    if op == Some(TcpConnOp::StartTls)
        && !ctx
            .tcp_closures
            .iter()
            .any(|c| c.start <= span.start && span.end <= c.end)
    {
        ctx.errors.push(
            CompileError::new(
                "bynk.tcp.starttls_unsupported",
                method.span,
                "`startTls()` is called outside the `withConnection` closure itself, where its instance's `@tls` mode cannot be checked",
            )
            .with_note(
                "call it directly in the closure `withConnection` runs; a helper can take the upgraded `TlsConn` it returns",
            ),
        );
        discard(args, ctx);
        return Some(None);
    }
    let (params, ret): (Vec<TyId>, Option<TyId>) = match op {
        Some(TcpConnOp::Send) => (vec![bytes], Some(done(unit))),
        Some(TcpConnOp::SendSecret) => (vec![secret_ty(ctx)], Some(done(unit))),
        Some(TcpConnOp::ReadLine) => (vec![], Some(done(string))),
        Some(TcpConnOp::ReadExactly) => (vec![int], Some(done(bytes))),
        Some(TcpConnOp::ReadUntil) => (vec![bytes], Some(done(bytes))),
        Some(TcpConnOp::ReadAll) => (vec![int], Some(done(bytes))),
        Some(TcpConnOp::Stream) => (vec![], Some(stream)),
        Some(TcpConnOp::SendStream) => (vec![stream], Some(done(unit))),
        Some(TcpConnOp::Peer) => (vec![], Some(tys.intern(Ty::Option(string)))),
        Some(TcpConnOp::StartTls) => (vec![], Some(done(conn_ty(ConnKind::Tls, ctx)))),
        None => (vec![], None),
    };
    let Some(ret) = ret else {
        let has: Vec<&str> = TcpConnOp::ALL
            .iter()
            .filter(|o| !(kind == ConnKind::Tcp && **o == TcpConnOp::SendSecret))
            .filter(|o| !(kind == ConnKind::Tls && **o == TcpConnOp::StartTls))
            .map(|o| o.name())
            .collect();
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "`{name}` has no method `{}`; it has {}",
                method.name,
                has.iter()
                    .map(|m| format!("`{m}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
        discard(args, ctx);
        return Some(None);
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`{name}.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        discard(args, ctx);
        return Some(None);
    }
    for (a, p) in args.iter().zip(&params) {
        check_arg(
            a,
            *p,
            &format!("the `{name}.{}` argument", method.name),
            ctx,
        );
    }
    Some(record_kernel(
        ctx,
        expr_id,
        recv_ty,
        op.map(KernelOp::TcpConn),
        method,
        Some(ret),
    ))
}

fn discard(args: &[Expr], ctx: &mut Ctx) {
    for a in args {
        let _ = type_of(a, None, ctx);
    }
}

/// Whether `cap` (an instance's name) is a `Tcp` instance and `method` its `withConnection`.
pub(super) fn is_with_connection(cap: &str, method: &str, ctx: &Ctx) -> bool {
    method == "withConnection"
        && ctx.caps.capabilities.get(cap).is_some_and(|c| {
            c.derived_from
                .as_ref()
                .is_some_and(|(unit, base)| crate::symbols::is_tcp_base(unit, base))
        })
}

/// Notes that the closure of a `Tcp.withConnection(f)` call is about to be typed, so a `startTls()`
/// inside it is known to be in the closure. Returns whether it did, for [`leave_closure`].
pub(super) fn enter_closure(cap: &str, method: &str, args: &[Expr], ctx: &mut Ctx) -> bool {
    match args.first() {
        Some(closure) if is_with_connection(cap, method, ctx) => {
            ctx.tcp_closures.push(closure.span);
            true
        }
        _ => false,
    }
}

pub(super) fn leave_closure(entered: bool, ctx: &mut Ctx) {
    if entered {
        ctx.tcp_closures.pop();
    }
}

/// The `@tls` mode of the `Tcp` instance `cap`, as the unit's table recorded it from the declaration,
/// which may be in another file of the unit.
fn instance_mode(cap: &str, ctx: &Ctx) -> TlsMode {
    ctx.caps
        .capabilities
        .get(cap)
        .and_then(|c| c.tcp_mode)
        .unwrap_or(TlsMode::On)
}

/// The rules a `Tcp.withConnection(f)` call must meet once its closure is typed: `startTls()` is
/// called exactly when the instance is declared `@tls(starttls)`, and the result `result` holds no
/// connection.
pub(super) fn check_with_connection(
    cap: &str,
    closure: &Expr,
    result: Option<TyId>,
    call: Span,
    ctx: &mut Ctx,
) {
    let mode = instance_mode(cap, ctx);
    let upgrades: Vec<Span> = ctx
        .callees
        .iter()
        .filter_map(|(id, callee)| match callee {
            super::Callee::Kernel {
                op: KernelOp::TcpConn(TcpConnOp::StartTls),
                ..
            } => ctx.expr_types.get(id).map(|t| t.span),
            _ => None,
        })
        .filter(|s| s.start >= closure.span.start && s.end <= closure.span.end)
        .collect();
    match (mode, upgrades.is_empty()) {
        (TlsMode::StartTls, true) => ctx.errors.push(
            CompileError::new(
                "bynk.tcp.starttls_unused",
                call,
                format!("`{cap}` is declared `@tls(starttls)`, but this closure never calls `startTls()`"),
            )
            .with_note(
                "everything it sends goes in plaintext. Check the server's reply to its STARTTLS offer, then call `startTls()` before sending anything private; a server that does not offer it must fail the call, not fall back to plaintext",
            ),
        ),
        (TlsMode::Off, false) => {
            for s in upgrades {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.tcp.starttls_unsupported",
                        s,
                        format!("`{cap}` is declared `@tls(off)`, which is plaintext throughout: `startTls()` is for `@tls(starttls)`"),
                    )
                    .with_note("declare the instance `@tls(starttls)` if the server upgrades in place"),
                );
            }
        }
        _ => {}
    }
    if let Some(t) = result
        && let Some(why) = escaping(t, ctx, &mut HashSet::new())
    {
        ctx.errors.push(
            CompileError::new(
                "bynk.tcp.connection_escapes",
                closure.span,
                format!(
                    "this closure's result holds {why}, and the connection is closed when the closure finishes"
                ),
            )
            .with_note("read what you need inside the closure and return that"),
        );
    }
}

/// What [`reaches`] looks for.
#[derive(Clone, Copy)]
enum Reach {
    /// A scoped resource, or anything that could hold one unseen.
    Everything,
    /// A scoped resource in the data, at any depth.
    ConnectionOnly,
    /// What could hold one unseen: a function, an effect, a stream, a type parameter.
    OpaqueOnly,
}

impl Reach {
    fn conn(self) -> bool {
        matches!(self, Reach::Everything | Reach::ConnectionOnly)
    }
    fn opaque(self) -> bool {
        matches!(self, Reach::Everything | Reach::OpaqueOnly)
    }
}

/// Whether `name` is a type a scoped operation (`bynk_std::SCOPED_CLOSURE_OPS`) hands its closure:
/// valid only until the closure returns (#5400). A declaration of that name elsewhere is not one.
fn scoped_resource(name: &str, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    bynk_std::SCOPED_RESOURCE_TYPES.contains(&name) && conn_kind(name, types).is_some()
}

/// Why `ty` could hold a connection past the closure, or `None` when it is plain data.
fn escaping(ty: TyId, ctx: &Ctx, seen: &mut HashSet<TyId>) -> Option<&'static str> {
    reaches(ty, ctx, seen, Reach::Everything)
}

/// Whether `ty` holds a connection in its data, at any depth (a field, a payload, an `Option`, a
/// `List`): what a value of it in scope can hand to a closure built from it.
fn holds_connection(ty: TyId, ctx: &Ctx) -> bool {
    reaches(ty, ctx, &mut HashSet::new(), Reach::ConnectionOnly).is_some()
}

/// [`escaping`] with `mode` choosing what counts: a scoped resource in the data, a function, an
/// effect, a stream or a type parameter (each could hold one unseen), or either.
fn reaches(ty: TyId, ctx: &Ctx, seen: &mut HashSet<TyId>, mode: Reach) -> Option<&'static str> {
    if !seen.insert(ty) {
        return None;
    }
    let tys = ctx.tys;
    match &*tys.get(ty) {
        Ty::Named { name, args, kind } => {
            // A refined collection (`type Jobs = List[Effect[…]] where MaxLength(4)`) is its base
            // collection's data under another name: walk the base.
            if matches!(kind, NamedKind::RefinedCollection) {
                let base = super::widen_refined_collection(ty, tys);
                if base != ty {
                    return reaches(base, ctx, seen, mode);
                }
            }
            // A scoped resource is itself opaque here: its own fields (the stream it reads)
            // are not what is being looked for, and passing the resource on is allowed.
            if scoped_resource(name, &ctx.input.types) {
                return mode.conn().then_some("a connection");
            }
            if let Some(why) = args.iter().find_map(|a| reaches(*a, ctx, seen, mode)) {
                return Some(why);
            }
            // A named type the checker has no declaration for cannot be looked into: it could hold
            // anything, so it is opaque.
            let Some(decl) = ctx.input.types.get(name) else {
                return mode
                    .opaque()
                    .then_some("a value of a type the checker cannot look into");
            };
            let resolve =
                |r: &bynk_syntax::ast::TypeRef| super::resolve_type_ref(r, &ctx.input.types, tys);
            match &decl.body {
                TypeBody::Record(r) => r
                    .fields
                    .iter()
                    .filter_map(|f| resolve(&f.type_ref))
                    .find_map(|t| reaches(t, ctx, seen, mode)),
                TypeBody::Sum(s) => s
                    .variants
                    .iter()
                    .flat_map(|v| &v.payload)
                    .filter_map(|f| resolve(&f.type_ref))
                    .find_map(|t| reaches(t, ctx, seen, mode)),
                _ => None,
            }
        }
        Ty::Result(a, b) | Ty::Map(a, b) => {
            reaches(*a, ctx, seen, mode).or_else(|| reaches(*b, ctx, seen, mode))
        }
        Ty::Option(a) | Ty::List(a) | Ty::Set(a) => reaches(*a, ctx, seen, mode),
        Ty::HttpResult(a, b) => {
            reaches(*a, ctx, seen, mode).or_else(|| b.and_then(|b| reaches(b, ctx, seen, mode)))
        }
        // None of these shows a connection in its type, and each can hold one: a closure that
        // captured it, an effect that has not run, a stream that reads it.
        Ty::Fn { .. } if mode.opaque() => Some("a function that could capture the connection"),
        Ty::Effect(_) if mode.opaque() => {
            Some("an effect that has not run, which could use the connection")
        }
        Ty::Stream(_) if mode.opaque() => Some("a stream that could read the connection"),
        Ty::Query(_) | Ty::Connection(_) | Ty::TestConnection(_) if mode.opaque() => {
            Some("a value that could hold the connection")
        }
        // A generic wrapper (`fn open[T](f: TlsConn -> Effect[T])`) hands the closure on: what `T`
        // stands for is the caller's, so a caller could make it the connection.
        Ty::Var(_) if mode.opaque() => {
            Some("a type parameter, which a caller could instantiate with the connection")
        }
        _ => None,
    }
}

/// `.within(d)`, `.race(e)` and `.detach()` hand the effect they were called on, or the loser of a
/// race, to the execution context's `waitUntil` to finish after the closure has returned. An effect
/// that names or captures a connection would then act on a closed socket, so none may:
/// `c.readLine().within(d)` is refused, and `@timeout` is how a read is bounded.
///
/// Refused where the effect names a connection in its own text, and wherever a connection is in
/// scope at all: a closure built there can capture it unseen (`let work = (() => c.readLine());
/// work().detach()`), and a closure that was built is exactly what these are given. An effect
/// that captured the connection and reaches a function that backgrounds it as an argument is
/// not seen here; the runtime closes the connection when the closure finishes, so that effect
/// finds it closed (`Closed`) and touches no socket.
pub(super) fn refuse_connection_in_background(
    method: &Ident,
    receiver: &Expr,
    args: &[Expr],
    ctx: &mut Ctx,
) {
    // A connection at any depth (a record field, an `Option`, a `List`) is one a closure built
    // from it can capture, so the test is the one the result of `withConnection` meets.
    let is_conn = |ty: TyId| holds_connection(ty, ctx);
    let mut spans = vec![receiver.span];
    if method.name == "race" {
        spans.extend(args.iter().map(|a| a.span));
    }
    let named = spans.iter().find_map(|within| {
        ctx.expr_types
            .values()
            .find(|t| t.span.start >= within.start && t.span.end <= within.end && is_conn(t.ty))
            .map(|t| t.span)
    });
    let in_scope = ctx
        .scopes
        .iter()
        .any(|frame| frame.values().any(|ty| is_conn(*ty)));
    let at = match (named, in_scope) {
        (Some(span), _) => span,
        (None, true) => method.span,
        (None, false) => return,
    };
    ctx.errors.push(
        CompileError::new(
            "bynk.tcp.connection_escapes",
            at,
            format!(
                "`{}` can leave an effect running after the connection is closed, and this one can reach the connection",
                method.name
            ),
        )
        .with_note(
            "`detach`, `within` and `race` hand the effect to the execution context to finish in the background, and a connection is closed when its closure finishes. Bound a read with the instance's `@timeout` instead",
        ),
    );
}

/// #3518: a connection is handed to a `withConnection` closure, never built. Refuses a record
/// literal of a connection type (still checking its field values); `None` when it refused.
pub(super) fn allow_construction(
    type_name: &Ident,
    fields: &[bynk_syntax::ast::FieldInit],
    span: Span,
    ctx: &mut Ctx,
) -> Option<()> {
    if conn_kind(&type_name.name, &ctx.input.types).is_none() {
        return Some(());
    }
    ctx.errors.push(
        CompileError::new(
            "bynk.tcp.connection_constructed",
            span,
            format!(
                "`{}` is a connection `Tcp.withConnection` hands to its closure: there is no socket behind one written out",
                type_name.name
            ),
        )
        .with_note("open one with `withConnection`, and use the one it gives you"),
    );
    for f in fields {
        if let Some(v) = &f.value {
            let _ = type_of(v, None, ctx);
        }
    }
    None
}

/// #5400: while a scoped resource is in scope, an opaque value (an effect, a function, a stream, or
/// a value holding one) is not passed to a function. The function could run it after the scope has
/// ended, and the value may have captured the resource (`bg(mkEffect(c))`): the type system does not
/// track what an effect captured, so the call is refused rather than followed. A kernel method (it
/// runs a lambda literal now), a constructor and the scoped operation itself are exempt. The runtime closes
/// the resource with its scope, so a missed route would still find it closed (`Err(Closed)`). A generic
/// callee is refused a connection for a type-parameter parameter, and a kernel method a user function
/// value (not a lambda literal) whose parameters could hold one. A bare
/// name bound before the resource existed (a handler's local, an enclosing function's parameter)
/// cannot have captured it and is passed freely.
pub(super) fn refuse_opaque_args(expr: &Expr, ctx: &mut Ctx) {
    let (receiver, args) = match &expr.kind {
        ExprKind::Call { args, .. } => (None, args),
        ExprKind::MethodCall { receiver, args, .. } => (Some(receiver), args),
        _ => return,
    };
    let found = scoped_arg_candidates(expr, receiver.map(|r| &**r), args, ctx);
    if found.is_empty() {
        return;
    }
    let Some(first) = ctx
        .scopes
        .iter()
        .position(|frame| frame.values().any(|ty| holds_connection(*ty, ctx)))
    else {
        return;
    };
    // A bare name bound in a frame older than the first one holding a connection was made before the
    // connection existed, so it cannot have captured it.
    let older = |a: &Expr| match &a.kind {
        ExprKind::Ident(id) => ctx
            .scopes
            .iter()
            .rposition(|frame| frame.contains_key(&id.name))
            .is_some_and(|at| at < first),
        _ => false,
    };
    let Some(c) = found.into_iter().find(|c| !(c.older_ok && older(c.arg))) else {
        return;
    };
    let (message, note) = match c.kind {
        ScopedArg::Generic => (
            "this argument holds a connection, and the function it is passed to is generic: a type parameter can carry the connection where the checker cannot follow it past the end of the scope".to_string(),
            "a generic function can hand a value of its type parameter to something that runs later. Pass the connection to a function that names its type, or do the work inside the closure",
        ),
        ScopedArg::Opaque => (
            format!(
                "this argument is {}, and a connection is in scope: the function it is passed to could run it after the scope ends",
                c.why
            ),
            "an effect or function built here may have captured the connection, which is closed when its closure finishes. Inline what the helper does, or call it outside the closure `withConnection` runs",
        ),
    };
    ctx.errors.push(
        CompileError::new("bynk.tcp.scoped_effect_passed", c.arg.span, message).with_note(note),
    );
}

/// How an argument was found to be unsafe while a connection is in scope.
enum ScopedArg {
    /// An effect, function, stream or type parameter (or a value holding one).
    Opaque,
    /// A value holding a connection, for a parameter typed by a type parameter of the callee.
    Generic,
}

struct ScopedCandidate<'a> {
    arg: &'a Expr,
    why: String,
    older_ok: bool,
    kind: ScopedArg,
}

/// The arguments of a call that the rule would refuse if a connection is in scope. A user function
/// or method takes any opaque argument, and a generic one a connection for a type-parameter
/// parameter. A kernel method runs its value now, but takes a user function *value* point-free
/// (`xs.map(bg)`), which the checker does not look into: refused unless the function's parameters
/// are plain data. A lambda literal is exempt, since its body is checked where it is written.
fn scoped_arg_candidates<'a>(
    expr: &Expr,
    receiver: Option<&'a Expr>,
    args: &'a [Expr],
    ctx: &Ctx,
) -> Vec<ScopedCandidate<'a>> {
    use super::Callee;
    let opaque_of = |a: &'a Expr| {
        let ty = ctx.expr_types.get(&a.id)?.ty;
        reaches(ty, ctx, &mut HashSet::new(), Reach::OpaqueOnly)
    };
    let opaque = |a: &'a Expr| ScopedCandidate {
        arg: a,
        why: String::new(),
        older_ok: true,
        kind: ScopedArg::Opaque,
    };
    let mut out = Vec::new();
    match ctx.callees.get(&expr.id) {
        Some(Callee::Kernel { .. }) => {
            for a in args
                .iter()
                .filter(|a| !matches!(a.kind, ExprKind::Lambda(..)))
            {
                let Some(ty) = ctx.expr_types.get(&a.id).map(|t| t.ty) else {
                    continue;
                };
                let Ty::Fn { params, .. } = &*ctx.tys.get(ty) else {
                    continue;
                };
                let hit = params
                    .iter()
                    .find_map(|p| reaches(*p, ctx, &mut HashSet::new(), Reach::OpaqueOnly));
                if let Some(why) = hit {
                    out.push(ScopedCandidate {
                        why: format!("a function that takes {why}"),
                        older_ok: false,
                        kind: ScopedArg::Opaque,
                        ..opaque(a)
                    });
                }
            }
        }
        Some(Callee::Fn(decl, _) | Callee::Static(decl, _) | Callee::Method(decl, _)) => {
            let method = matches!(ctx.callees.get(&expr.id), Some(Callee::Method(..)));
            // An argument the callee only applies (`retry(3, () => c.readLine())`) is accepted: the
            // summary of its parameter (#5424) says the body cannot keep it past the call. The
            // receiver is not summarised and stays refused.
            let scope = super::scoped_summary::Scope {
                fns: &ctx.input.fns,
            };
            let kept = |j: usize| super::scoped_summary::may_outlive(decl, j, &scope);
            let receiver = receiver.filter(|_| method);
            let passed = args
                .iter()
                .enumerate()
                .filter(|(j, _)| kept(*j))
                .map(|(_, a)| a)
                .chain(receiver);
            for a in passed {
                if let Some(why) = opaque_of(a) {
                    out.push(ScopedCandidate {
                        why: why.to_string(),
                        ..opaque(a)
                    });
                }
            }
            // The type parameters a value can be passed for: the function's own, and for a method
            // its owning type's (`fn Box.later(self, …)` on `type Box[T]`).
            let owner = match &decl.name {
                bynk_syntax::ast::FnName::Method { type_name, .. } => ctx
                    .input
                    .types
                    .get(&type_name.name)
                    .map(|t| t.type_params.as_slice())
                    .unwrap_or_default(),
                bynk_syntax::ast::FnName::Free(_) => &[],
            };
            let tparams: Vec<&str> = decl
                .type_params
                .iter()
                .chain(owner)
                .map(|p| p.name.name.as_str())
                .collect();
            let holds = |a: &Expr| {
                ctx.expr_types
                    .get(&a.id)
                    .is_some_and(|t| holds_connection(t.ty, ctx))
            };
            let generic = |a: &'a Expr| ScopedCandidate {
                arg: a,
                why: String::new(),
                older_ok: false,
                kind: ScopedArg::Generic,
            };
            if !tparams.is_empty() {
                // `self` of a method on a generic type is a value of it, so it carries the parameter.
                let recv = receiver.filter(|_| method && !owner.is_empty());
                if let Some(r) = recv.filter(|r| holds(r)) {
                    out.push(generic(r));
                }
                for (a, p) in args.iter().zip(&decl.params) {
                    if mentions_type_param(&p.type_ref, &tparams) && holds(a) {
                        out.push(generic(a));
                    }
                }
            }
        }
        Some(Callee::Value(_)) => {
            for a in args {
                if let Some(why) = opaque_of(a) {
                    out.push(ScopedCandidate {
                        why: why.to_string(),
                        ..opaque(a)
                    });
                }
            }
        }
        _ => {}
    }
    out
}

/// Whether `r` names one of `params`, the type parameters of the function it is a parameter type of.
fn mentions_type_param(r: &bynk_syntax::ast::TypeRef, params: &[&str]) -> bool {
    let mut names = Vec::new();
    crate::project_model::type_ref_names(r, &HashSet::new(), &mut names);
    names.iter().any(|n| params.contains(&n.as_str()))
}

#[cfg(test)]
mod tests {
    use crate::stability::StabilityPolicy;
    use crate::testkit::{Analysed, analyse_with};

    const HEAD: &str = "context demo\n\nconsumes bynk.cloudflare { Tcp, TcpError, TlsConn, TcpConn }\nconsumes bynk { Secret, TimedOut }\n\n";
    const TLS: &str = "capability Cache = Tcp @host(\"cache.example\") @port(6379)\n\n";
    const PLAIN: &str = "capability Plain = Tcp @host(\"cache.example\") @port(6379) @tls(off) @cleartext(\"lab\")\n\n";
    const STARTTLS: &str =
        "capability Smtp = Tcp @host(\"mail.example\") @port(587) @tls(starttls)\n\n";

    fn check(body: &str) -> Analysed {
        analyse_with(
            &[("demo.bynk", &format!("{HEAD}{body}"))],
            Some(StabilityPolicy::permissive()),
        )
    }

    /// A `GET /x` handler that opens `cap` and runs `closure`.
    fn handler(cap: &str, closure: &str) -> String {
        format!(
            "service api from http {{\n  on GET(\"/x\") () -> Effect[HttpResult[String]] by Visitor given {cap} {{\n    let r <- {cap}.withConnection({closure})\n    Ok(\"done\")\n  }}\n}}\n"
        )
    }

    const BG: &str =
        "fn bg(e: Effect[Result[String, TcpError]]) -> Effect[()] {\n  e.detach()\n}\n\n";

    #[test]
    fn an_effect_is_not_passed_to_a_function_while_a_connection_is_in_scope() {
        check(&format!(
            "{TLS}{BG}{}",
            handler(
                "Cache",
                "(c: TlsConn) => {\n      let a <- bg(c.readLine())\n      Effect.pure(\"done\")\n    }"
            )
        ))
        .assert_reports("bynk.tcp.scoped_effect_passed");
    }

    #[test]
    fn a_function_value_is_not_applied_to_an_effect_in_scope() {
        check(&format!(
            "{TLS}{}",
            handler(
                "Cache",
                "(c: TlsConn) => {\n      let run = (e: Effect[Result[String, TcpError]]) => e\n      let a <- run(c.readLine())\n      Effect.pure(\"done\")\n    }"
            )
        ))
        .assert_reports("bynk.tcp.scoped_effect_passed");
    }

    #[test]
    fn the_connection_a_kernel_method_and_an_effect_outside_the_scope_are_not_refused() {
        // The connection itself goes to a helper; a kernel method takes a closure; and an effect is
        // passed on where no connection is in scope.
        check(&format!(
            "{TLS}{BG}fn ping(c: TlsConn) -> Effect[Result[String, TcpError]] {{\n  c.readLine()\n}}\n\nfn outside() -> Effect[()] {{\n  bg(Effect.pure(Ok(\"x\")))\n}}\n\n{}",
            handler(
                "Cache",
                "(c: TlsConn) => {\n      let n = [1, 2].map((x) => x + 1)\n      let a <- ping(c)\n      Effect.pure(\"done\")\n    }"
            )
        ))
        .assert_clean();
    }

    #[test]
    fn the_rule_follows_a_parameter_of_a_scoped_type_into_a_helper() {
        // No `withConnection` closure here: the helper's own parameter is the connection in scope.
        check(&format!(
            "{TLS}{BG}fn helper(c: TlsConn) -> Effect[()] {{\n  bg(c.readLine())\n}}\n"
        ))
        .assert_reports("bynk.tcp.scoped_effect_passed");
    }

    #[test]
    fn a_tls_instance_hands_its_closure_a_tls_connection_to_read_and_write() {
        check(&format!(
            "{TLS}{}",
            handler(
                "Cache",
                "(c: TlsConn) => {\n      let sent <- c.send(Bytes.fromUtf8(\"PING\\r\\n\"))\n      let line <- c.readLine()\n      Effect.pure(line)\n    }"
            )
        ))
        .assert_clean();
    }

    #[test]
    fn a_connection_is_used_by_a_function_the_closure_calls() {
        check(&format!(
            "{TLS}fn ping(c: TlsConn) -> Effect[Result[String, TcpError]] {{\n  c.readLine()\n}}\n\n{}",
            handler("Cache", "(c: TlsConn) => ping(c)")
        ))
        .assert_clean();
    }

    #[test]
    fn a_plaintext_instance_hands_a_plaintext_connection_and_warns() {
        let r = check(&format!(
            "{PLAIN}{}",
            handler("Plain", "(c: TcpConn) => c.readLine()")
        ));
        assert_eq!(r.categories(), vec!["bynk.tcp.cleartext"]);
        assert!(r.error_categories().is_empty());
    }

    #[test]
    fn the_wrong_connection_type_for_the_instance_is_a_mismatch() {
        check(&format!(
            "{PLAIN}{}",
            handler("Plain", "(c: TlsConn) => c.readLine()")
        ))
        .assert_reports("bynk.types.argument_mismatch");
    }

    #[test]
    fn a_secret_is_written_to_a_tls_connection_only() {
        check(&format!(
            "{TLS}fn auth(c: TlsConn, key: Secret) -> Effect[Result[(), TcpError]] {{\n  c.sendSecret(key)\n}}\n"
        ))
        .assert_clean();
        let r = check(
            "fn auth(c: TcpConn, key: Secret) -> Effect[Result[(), TcpError]] {\n  c.sendSecret(key)\n}\n",
        );
        r.assert_reports("bynk.types.method_not_found");
        assert!(r.notes().iter().any(|n| n.contains("`startTls()`")));
    }

    #[test]
    fn a_starttls_instance_is_upgraded_and_gives_a_tls_connection() {
        check(&format!(
            "{STARTTLS}fn auth(c: TlsConn, key: Secret) -> Effect[Result[(), TcpError]] {{\n  c.sendSecret(key)\n}}\n\n{}",
            handler(
                "Smtp",
                "(c: TcpConn) => {\n      let up <- c.startTls()\n      Effect.pure(\"upgraded\")\n    }"
            )
        ))
        .assert_clean();
    }

    #[test]
    fn starttls_is_checked_against_the_instance_mode() {
        check(&format!(
            "{STARTTLS}{}",
            handler("Smtp", "(c: TcpConn) => c.readLine()")
        ))
        .assert_says("bynk.tcp.starttls_unused", "never calls `startTls()`");
        check(&format!(
            "{PLAIN}{}",
            handler(
                "Plain",
                "(c: TcpConn) => {\n      let up <- c.startTls()\n      Effect.pure(\"x\")\n    }"
            )
        ))
        .assert_says("bynk.tcp.starttls_unsupported", "plaintext throughout");
    }

    #[test]
    fn a_connection_is_not_the_closures_result_at_any_depth() {
        for result in [
            "Effect.pure(c)",
            "Effect.pure(Some(c))",
            "Effect.pure([c])",
            "Effect.pure(Holder { conn: c })",
            "Effect.pure(Held(c))",
            "Effect.pure(c.stream())",
            "Effect.pure(() => c.readLine())",
        ] {
            let r = check(&format!(
                "{TLS}type Holder = {{ conn: TlsConn }}\n\ntype Wrapped = | Held(conn: TlsConn)\n\n{}",
                handler("Cache", &format!("(c: TlsConn) => {result}"))
            ));
            r.assert_reports("bynk.tcp.connection_escapes");
        }
    }

    #[test]
    fn what_was_read_may_leave() {
        check(&format!(
            "{TLS}{}",
            handler(
                "Cache",
                "(c: TlsConn) => {\n      let got <- c.readExactly(4)\n      Effect.pure(got)\n    }"
            )
        ))
        .assert_clean();
    }

    #[test]
    fn a_connection_is_not_stored_or_sent_or_built() {
        // An agent's store field: a record that carries a stream is not data.
        check(
            "agent Session {\n  key id: String\n\n  store conn: Cell[Option[TlsConn]]\n\n  on call touch() -> Effect[()] {\n    Effect.pure(())\n  }\n}\n",
        )
        .assert_reports("bynk.types.stream_at_boundary");
        // A record literal has no socket behind it.
        check("fn forge(s: Stream[Bytes]) -> TlsConn {\n  TlsConn { held: s }\n}\n").assert_says(
            "bynk.tcp.connection_constructed",
            "there is no socket behind one written out",
        );
    }

    #[test]
    fn a_background_effect_cannot_reach_the_connection() {
        for body in [
            "let _ <- c.readLine().detach()",
            "let _ <- c.readLine().within(1.second)",
            "let work = (() => c.readLine())\n      let _ <- work().detach()",
            "let work = (() => c.readLine())\n      let _ <- work().within(1.second)",
        ] {
            let r = check(&format!(
                "{TLS}{}",
                handler(
                    "Cache",
                    &format!("(c: TlsConn) => {{\n      {body}\n      Effect.pure(\"x\")\n    }}")
                )
            ));
            r.assert_reports("bynk.tcp.connection_escapes");
        }
    }

    #[test]
    fn a_connection_cannot_be_given_to_a_capability_operation() {
        // No operation takes a connection, and a record that carries a stream is not data.
        let r = check(&format!(
            "{TLS}capability Out = Tcp @host(\"out.example\") @port(6379)\n\n{}",
            handler(
                "Cache",
                "(c: TlsConn) => Out.withConnection((o: TlsConn) => Effect.pure(c))"
            )
        ));
        assert!(!r.error_categories().is_empty(), "{:?}", r.categories());
    }

    #[test]
    fn a_tcp_instance_is_refused_in_an_agent_even_through_a_provider() {
        check(&format!(
            "{TLS}agent Session {{\n  key id: String\n\n  store hits: Cell[Int]\n\n  on call touch() -> Effect[()] given Cache {{\n    Effect.pure(())\n  }}\n}}\n"
        ))
        .assert_says("bynk.tcp.in_agent", "reaches `Tcp` instance");
    }

    #[test]
    fn a_value_typed_by_a_type_parameter_is_not_passed_while_a_connection_is_in_scope() {
        check(&format!(
            "{TLS}fn sink[T](x: T) -> Effect[()] {{\n  let keep = (() => x)\n  Effect.pure(())\n}}\n\nfn relay[T](c: TlsConn, x: T) -> Effect[()] {{\n  sink(x)\n}}\n"
        ))
        .assert_reports("bynk.tcp.scoped_effect_passed");
    }

    #[test]
    fn a_user_function_value_is_not_given_to_a_kernel_method_while_a_connection_is_in_scope() {
        check(&format!(
            "{TLS}{BG}{}",
            handler(
                "Cache",
                "(c: TlsConn) => {\n      let jobs = [c.readLine()].map(bg)\n      Effect.pure(\"done\")\n    }"
            )
        ))
        .assert_says("bynk.tcp.scoped_effect_passed", "after the scope ends");
    }

    #[test]
    fn a_connection_is_not_given_for_a_type_parameter_of_a_user_function() {
        check(&format!(
            "{TLS}fn later[T](x: T, f: (T) -> Effect[Result[String, TcpError]]) -> Effect[()] {{\n  f(x).detach()\n}}\n\n{}",
            handler(
                "Cache",
                "(c: TlsConn) => {\n      let a <- later(c, (k: TlsConn) => k.readLine())\n      Effect.pure(\"done\")\n    }"
            )
        ))
        .assert_reports("bynk.tcp.scoped_effect_passed");
    }
}
