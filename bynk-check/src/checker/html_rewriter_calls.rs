//! #3519 (HTMLRewriter, slice 1b): the calls on `bynk.html.rewriter`'s `HtmlRewriter`, a built-in
//! type found by its declaration as `Forwarded` is: `HtmlRewriter.empty()` and the methods `on` and
//! `onEnd`, each a kernel operation the emitter lowers to the runtime adapter. The rules on their
//! arguments (a literal selector, constant edits, an append-only `.onEnd`) are
//! [`super::rewriter::check_rewriter_call`].

use super::calls::{check_arg, record_kernel};
use super::{Ctx, Ty, TyId, type_of};
use crate::checker::ExprId;
use crate::kernel_op::{HtmlRewriterOp, HtmlRewriterStatic, KernelOp, StaticOp};
use crate::templates::{self, EDIT_ITEM, ELEMENT_ITEM, REWRITE_ERROR_ITEM};
use bynk_syntax::ast::{BaseType, Expr, Ident, TypeRef};
use bynk_syntax::error::CompileError;
use bynk_syntax::span::Span;

/// The unit's type `item` (`Edit`, `Element`, `RewriteError`), as `bynk.html.rewriter` declares it,
/// when the program can see it.
fn unit_type(item: &str, ctx: &Ctx) -> Option<TyId> {
    let decl = ctx
        .input
        .types
        .values()
        .find(|d| templates::rewriter_item(d) == Some(item))?;
    crate::checker::resolve_type_ref(
        &TypeRef::Named(decl.name.clone()),
        &ctx.input.types,
        ctx.tys,
    )
}

/// `HtmlRewriter.empty()`: a rewriter with no steps. `None` when `type_name` is not the rewriter.
pub(super) fn check_rewriter_static(
    type_name: &Ident,
    method: &Ident,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    if !templates::is_rewriter_type(&type_name.name, &ctx.input.types) {
        return None;
    }
    let Some(op) = HtmlRewriterStatic::from_name(&method.name) else {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "`HtmlRewriter` has no static `{}` — it has `empty()`",
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    };
    if !args.is_empty() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`HtmlRewriter.empty` takes no arguments, got {}",
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    }
    ctx.callees.insert(
        expr_id,
        super::Callee::intrinsic(StaticOp::HtmlRewriter(op)),
    );
    Some(crate::checker::resolve_type_ref(
        &TypeRef::Named(type_name.clone()),
        &ctx.input.types,
        ctx.tys,
    ))
}

/// A method call on an `HtmlRewriter`, or `None` when the receiver is not one. Each method answers a
/// new rewriter, so a rewriter is built by chaining.
pub(super) fn check_rewriter_method(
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
    if !templates::is_rewriter_type(name, &ctx.input.types) {
        return None;
    }
    let tys = ctx.tys;
    let string = tys.intern(Ty::Base(BaseType::String));
    let edit = unit_type(EDIT_ITEM, ctx);
    let edits = edit.map(|e| tys.intern(Ty::List(e)));
    let callback = unit_type(ELEMENT_ITEM, ctx).zip(edits).map(|(el, edits)| {
        tys.intern(Ty::Fn {
            params: vec![el],
            ret: edits,
        })
    });
    let bytes = tys.intern(Ty::Base(BaseType::Bytes));
    let op = HtmlRewriterOp::from_name(&method.name);
    let params: Vec<(TyId, &str)> = match (op, edits) {
        (Some(HtmlRewriterOp::On), Some(edits)) => vec![(string, "selector"), (edits, "edits")],
        (Some(HtmlRewriterOp::OnEnd), Some(edits)) => vec![(edits, "edits")],
        (Some(HtmlRewriterOp::Handle), _) => callback
            .map(|f| vec![(string, "selector"), (f, "callback")])
            .unwrap_or_default(),
        (Some(HtmlRewriterOp::Transform), _) => vec![(bytes, "input")],
        _ => vec![],
    };
    if op.is_none() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "`HtmlRewriter` has no method `{}` — it has `on(selector, edits)`, `onEnd(edits)`, `handle(selector, callback)` and `transform(input)`",
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    }
    // `on` and `onEnd` take `List[Edit]`, so `Edit` must be nameable here: a rewriter that arrives from
    // another unit's function does not bring `Edit` into scope with it.
    if edits.is_none() || (op == Some(HtmlRewriterOp::Handle) && callback.is_none()) {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "`HtmlRewriter.{}` takes the rewriter unit's types, but they are not in scope here",
                    method.name
                ),
            )
            .with_note("add `uses bynk.html.rewriter` to this unit"),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    }
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`HtmlRewriter.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    }
    let errors_before = ctx.errors.len();
    for (a, (p, what)) in args.iter().zip(&params) {
        check_arg(a, *p, &format!("the `{what}`"), ctx);
    }
    // Only a call whose arguments are well typed is judged: a type error is reported alone.
    if ctx.errors.len() == errors_before {
        super::rewriter::check_rewriter_call(method, args, ctx);
    }
    // `on`, `onEnd` and `handle` answer the new rewriter; `transform` answers the bytes, in an effect.
    let result = if op == Some(HtmlRewriterOp::Transform) {
        unit_type(REWRITE_ERROR_ITEM, ctx).map(|err| {
            let ok = tys.intern(Ty::Result(bytes, err));
            tys.intern(Ty::Effect(ok))
        })
    } else {
        Some(recv_ty)
    };
    Some(record_kernel(
        ctx,
        expr_id,
        recv_ty,
        op.map(KernelOp::HtmlRewriter),
        method,
        result,
    ))
}
