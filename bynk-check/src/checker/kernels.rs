//! Kernel methods and collection / JSON statics.
//!
//! Split out of `checker.rs` (v0.29.10) verbatim; the parent module
//! re-exports these via `use kernels::*`.

use super::kernel_hint::{self, MAX_KERNEL_RETRY_DEPTH, TypingMark};
use super::keying::{KeySite, check_key};
use super::*;
use crate::kernel_methods::{
    EFFECT_RESULT_METHODS, KernelMethod, LIST_METHODS, MAP_METHODS, QUERY_METHODS, SET_METHODS,
};

/// Render a kernel's method names for a `method_not_found` message —
/// `` `map`, `filter`, … `` — generated from a `KernelMethod` table rather
/// than hand-listed at each call site, so the message can't drift from the
/// table the way `Query`'s once did (T1.6′).
pub(super) fn kernel_vocabulary(methods: &[KernelMethod]) -> String {
    methods
        .iter()
        .map(|k| format!("`{}`", k.name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// v0.20b: `List.empty()` / `Map.empty()` — the built-in collection statics.
/// Their element/key/value types are exactly as uninferable as an empty
/// `[]`, so they share `bynk.types.uninferable_element_type`. The resolver
/// has already rejected any static other than `empty`.
pub(crate) fn check_collection_static(
    type_name: &Ident,
    method: &Ident,
    args: &[Expr],
    span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // K6a (#2596): `Set.of(xs)` builds a set from a list; its element type
    // comes from the list, or from the expected `Set`.
    if type_name.name == SET && method.name == "of" {
        return check_set_of(args, span, expected, ctx);
    }
    // #3961: `Map.of(entries)` builds a map from a list of `MapEntry`.
    if type_name.name == MAP && method.name == "of" {
        return super::collections::check_map_of(args, span, expected, ctx);
    }
    // #5158: `List.range(start, end)`.
    if type_name.name == LIST && method.name == "range" {
        return super::list_basics::check_list_range(args, span, ctx);
    }
    for a in args {
        let _ = type_of(a, None, ctx);
    }
    if method.name != "empty" {
        // The resolver owns the unknown-static diagnostic; don't double up.
        return None;
    }
    if !args.is_empty() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`{}.empty` takes no arguments", type_name.name),
        ));
        return None;
    }
    let inferred = match type_name.name.as_str() {
        LIST => expected
            .and_then(|t| peel_to_list(t, tys))
            .map(|t| tys.intern(Ty::List(t))),
        SET => expected
            .and_then(|t| peel_to_set(t, tys))
            .map(|t| tys.intern(Ty::Set(t))),
        _ => expected
            .and_then(|t| peel_to_map(t, tys))
            .map(|(k, v)| tys.intern(Ty::Map(k, v))),
    };
    // A `Map`/`Set` built here is keyed by its (possibly generic) key type.
    match inferred.map(|t| (*tys.get(t)).clone()) {
        Some(Ty::Map(k, _)) => {
            check_key(ctx, k, span, &KeySite::MapKey);
        }
        Some(Ty::Set(e)) => {
            check_key(ctx, e, span, &KeySite::SetElement);
        }
        _ => {}
    }
    if inferred.is_none() {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.uninferable_element_type",
                span,
                format!(
                    "`{}.empty()` has no expected type to infer its type arguments from",
                    type_name.name
                ),
            )
            .with_note(
                "annotate the binding (`let xs: List[T] = List.empty()`) or use it where the collection type is expected; for a `fold`, annotate its result (`let tags: Set[String] = xs.fold(Set.empty(), …)`) or pass a typed seed",
            ),
        );
    }
    inferred
}

/// K6a (#2596): `Set.of(xs: List[T]) -> Set[T]`. An inferred element type
/// never passes the resolver's `Set[T]` check, so the key rule is applied here.
fn check_set_of(args: &[Expr], span: Span, expected: Option<TyId>, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`Set.of` takes 1 argument, got {}", args.len()),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    // An expected element still holding a type variable (a generic `Set[T]`
    // parameter) is no expectation yet: the list literal infers its own.
    let expected_list = expected
        .and_then(|t| peel_to_set(t, tys))
        .filter(|t| !contains_var(*t, tys))
        .map(|t| tys.intern(Ty::List(t)));
    let list = type_of(&args[0], expected_list, ctx)?;
    let Some(elem) = peel_to_list(list, tys) else {
        ctx.errors.push(CompileError::new(
            "bynk.types.type_mismatch",
            args[0].span,
            format!(
                "the `Set.of` argument has type `{}`, but a `List` is required",
                list.display(tys)
            ),
        ));
        return None;
    };
    check_key(ctx, elem, args[0].span, &KeySite::SetElement);
    Some(tys.intern(Ty::Set(elem)))
}

/// K6a (#2596): the `Set` kernel — `length`, `contains`, `insert`, `remove`
/// and `toList`. Every operation returns a new set; none mutates.
pub(crate) fn check_set_kernel_method(
    method: &Ident,
    op: Option<SetOp>,
    args: &[Expr],
    elem: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    if let Some(r) =
        op.and_then(|o| super::collections::check_set_more(method, o, args, elem, span, ctx))
    {
        return r;
    }
    let sig: Option<(Vec<TyId>, Ty)> = match op {
        Some(SetOp::Length) => Some((vec![], Ty::Base(BaseType::Int))),
        Some(SetOp::Contains) => Some((vec![elem], Ty::Base(BaseType::Bool))),
        Some(SetOp::Insert | SetOp::Remove) => Some((vec![elem], Ty::Set(elem))),
        Some(SetOp::ToList) => Some((vec![], Ty::List(elem))),
        Some(_) => unreachable!("the #3961 methods return before this match"),
        None => None,
    };
    let Some((params, ret)) = sig else {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "the built-in `Set[{}]` type has no method `{}` — the kernel is {}",
                elem.display(tys),
                method.name,
                kernel_vocabulary(SET_METHODS)
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Set.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(params.iter()) {
        check_arg(a, *p, &format!("the `Set.{}` element", method.name), ctx);
    }
    Some(tys.intern(ret))
}

/// v0.88 (ADR 0116 D3): the numeric keys `sum`/`average` accept.
fn is_numeric(t: TyId, tys: &Types) -> bool {
    matches!(
        t.base(tys),
        Some(BaseType::Int | BaseType::Float | BaseType::Duration)
    )
}

/// A `sortBy`/`min`/`max` key, on a `List` or a `Query`, is any `Ord` type
/// (constrained-generics slice 1, DECISION H; `Query` since #2787).
fn require_key_ord(key: TyId, method: &str, span: Span, ctx: &mut Ctx) {
    super::ordering::check_ord(ctx, key, span, &super::ordering::OrdSite::Key(method));
}

/// The type of `sum(key)` on a `List` or a `Query`: a `Decimal` key sums exactly
/// to a plain `Decimal` (#2622, and on a `Query` too, #3421); any other key must
/// be numeric and the sum has its type.
fn sum_result(key: TyId, method: &str, span: Span, ctx: &mut Ctx) -> TyId {
    let tys = ctx.tys;
    if key.base(tys) == Some(BaseType::Decimal) {
        return tys.intern(Ty::Base(BaseType::Decimal));
    }
    require_numeric(key, method, span, ctx);
    key
}

fn require_numeric(key: TyId, method: &str, span: Span, ctx: &mut Ctx) {
    let tys = ctx.tys;
    if is_numeric(key, tys) {
        return;
    }
    // #3421: `sum` takes a `Decimal` key (it returns before reaching here), but
    // `average` does not: a mean is a division, and `Decimal` division needs a
    // scale and a rounding mode that `average` has no place for.
    let note = if key.base(tys) == Some(BaseType::Decimal) {
        "averaging a `Decimal` needs an explicit scale and rounding mode: `sum` the key, then \
         `div(Decimal.fromInt(n), scale, mode)` by the count"
    } else if method.ends_with(".sum") {
        "numeric keys are `Int`, `Float`, `Duration` and `Decimal` (and refined types over them)"
    } else {
        "numeric keys are `Int`, `Float`, `Duration` (and refined types over them)"
    };
    ctx.errors.push(
        CompileError::new(
            "bynk.query.sum_needs_numeric",
            span,
            format!(
                "`{method}` needs a numeric key, but the key function returns `{}`",
                key.display(tys)
            ),
        )
        .with_note(note),
    );
}

/// The element or key of `distinct`, `distinctBy`, `groupBy` or a join: any `Key`
/// type, on a `List` and on a `Query` alike (constrained-generics #2789).
fn require_keyable(key: TyId, method: &str, span: Span, ctx: &mut Ctx) {
    check_key(ctx, key, span, &KeySite::Kernel(method));
}

/// v0.94 (ADR 0120): the element type `U` of a join's `other` collection — it
/// MUST match the receiver's shape (`List` joins `List`, `Query` joins `Query`).
fn join_other_elem(other: TyId, shape_is_query: bool, tys: &Types) -> Option<TyId> {
    match (shape_is_query, &*tys.get(other)) {
        (false, Ty::List(e)) => Some(*e),
        (true, Ty::Query(e)) => Some(*e),
        _ => None,
    }
}

/// v0.94 (ADR 0116/0120): the wrong join-method arity, with the args still typed
/// for error recovery.
fn join_arity_err(kind: &str, name: &str, want: usize, args: &[Expr], span: Span, ctx: &mut Ctx) {
    ctx.errors.push(CompileError::new(
        "bynk.types.method_arity",
        span,
        format!("`{kind}.{name}` takes {want} arguments, got {}", args.len()),
    ));
    for a in args {
        let _ = type_of(a, None, ctx);
    }
}

/// v0.94 (ADR 0120): the shared checker for `joinOn`/`leftJoin` — an `other` of
/// the receiver's shape, `left: T -> K` / `right: U -> K` (value-keyable and
/// matching), and a combiner `into: (T, U) -> V` (or `(T, Option[U]) -> V` for
/// `leftJoin`). Returns the result element `V`; the caller wraps it (`List[V]`
/// eager / `Query[V]` lazy). Arguments are positional (labelled call arguments
/// are a deferred general feature — ADR 0120).
fn check_equi_join(
    args: &[Expr],
    elem: TyId,
    span: Span,
    shape_is_query: bool,
    is_left: bool,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let kind = if shape_is_query { "Query" } else { "List" };
    let name = if is_left { "leftJoin" } else { "joinOn" };
    if args.len() != 4 {
        join_arity_err(kind, name, 4, args, span, ctx);
        return None;
    }
    let other = type_of(&args[0], None, ctx)?;
    let Some(u) = join_other_elem(other, shape_is_query, tys) else {
        ctx.errors.push(CompileError::new(
            "bynk.types.argument_mismatch",
            args[0].span,
            format!(
                "`{kind}.{name}` joins another `{kind}`, but got `{}`",
                other.display(tys)
            ),
        ));
        return None;
    };
    let left = check_kernel_fn_arg(
        &args[1],
        vec![elem],
        &format!("the `{kind}.{name}` left key"),
        ctx,
    )?;
    require_keyable(left, &format!("{kind}.{name}"), args[1].span, ctx);
    let right = check_kernel_fn_arg(
        &args[2],
        vec![u],
        &format!("the `{kind}.{name}` right key"),
        ctx,
    )?;
    if !compatible(left, right, tys) {
        ctx.errors.push(CompileError::new(
            "bynk.query.join_key_mismatch",
            args[2].span,
            format!(
                "`{kind}.{name}` join keys must have the same type — the left key is `{}` but the right key is `{}`",
                left.display(tys),
                right.display(tys)
            ),
        ));
    }
    let other_param = if is_left {
        tys.intern(Ty::Option(u))
    } else {
        u
    };
    let v = check_kernel_fn_arg(
        &args[3],
        vec![elem, other_param],
        &format!("the `{kind}.{name}` combiner"),
        ctx,
    )?;
    Some(v)
}

/// v0.94 (ADR 0120): `join(other, on: (T, U) -> Bool, into: (T, U) -> V)` — a
/// predicate (nested-loop) join. Returns `V`.
fn check_pred_join(
    args: &[Expr],
    elem: TyId,
    span: Span,
    shape_is_query: bool,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let kind = if shape_is_query { "Query" } else { "List" };
    if args.len() != 3 {
        join_arity_err(kind, "join", 3, args, span, ctx);
        return None;
    }
    let other = type_of(&args[0], None, ctx)?;
    let Some(u) = join_other_elem(other, shape_is_query, tys) else {
        ctx.errors.push(CompileError::new(
            "bynk.types.argument_mismatch",
            args[0].span,
            format!(
                "`{kind}.join` joins another `{kind}`, but got `{}`",
                other.display(tys)
            ),
        ));
        return None;
    };
    let on = Ty::Fn {
        params: vec![elem, u],
        ret: tys.intern(Ty::Base(BaseType::Bool)),
    };
    check_arg(
        &args[1],
        tys.intern(on.clone()),
        &format!("the `{kind}.join` predicate"),
        ctx,
    );
    let v = check_kernel_fn_arg(
        &args[2],
        vec![elem, u],
        &format!("the `{kind}.join` combiner"),
        ctx,
    )?;
    Some(v)
}

/// v0.94 (ADR 0116 D7 / 0120): `groupBy(key: T -> K, into: (K, List[T]) -> V)` —
/// partition by a value-keyable key, projecting each group through `into`.
/// Returns `V`.
fn check_group_by(
    args: &[Expr],
    elem: TyId,
    span: Span,
    shape_is_query: bool,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let kind = if shape_is_query { "Query" } else { "List" };
    if args.len() != 2 {
        join_arity_err(kind, "groupBy", 2, args, span, ctx);
        return None;
    }
    let key = check_kernel_fn_arg(
        &args[0],
        vec![elem],
        &format!("the `{kind}.groupBy` key"),
        ctx,
    )?;
    require_keyable(key, &format!("{kind}.groupBy"), args[0].span, ctx);
    let v = check_kernel_fn_arg(
        &args[1],
        vec![key, tys.intern(Ty::List(elem))],
        &format!("the `{kind}.groupBy` combiner"),
        ctx,
    )?;
    Some(v)
}

/// v0.20b: type a built-in `List[T]` kernel method. The fold accumulator is
/// inferred from the `init` argument, then the step function checks against
/// the fully-instantiated function type (params type contextually, v0.20a).
pub(crate) fn check_list_kernel_method(
    method: &Ident,
    op: Option<ListOp>,
    args: &[Expr],
    elem: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let arity = |n: usize, ctx: &mut Ctx| {
        if args.len() != n {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`List.{}` takes {n} argument{}, got {}",
                    method.name,
                    if n == 1 { "" } else { "s" },
                    args.len()
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return false;
        }
        true
    };
    match op {
        Some(ListOp::Length) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(tys.intern(Ty::Base(BaseType::Int)))
        }
        Some(ListOp::Get) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(
                &args[0],
                tys.intern(Ty::Base(BaseType::Int)),
                "the `List.get` index",
                ctx,
            );
            Some(tys.intern(Ty::Option(elem)))
        }
        Some(ListOp::Prepend) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(&args[0], elem, "the `List.prepend` element", ctx);
            Some(tys.intern(Ty::List(elem)))
        }
        // #1889: `append(x)` mirrors `prepend`, putting the item on the end.
        // Pure and non-mutating: it returns a new list.
        Some(ListOp::Append) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(&args[0], elem, "the `List.append` element", ctx);
            Some(tys.intern(Ty::List(elem)))
        }
        // #1889: `concat(other)` joins two lists of one element type, the
        // receiver's elements first. `other` checks against the receiver's
        // `List[T]`, so an empty `[]` argument takes its `T` from it.
        Some(ListOp::Concat) => {
            if !arity(1, ctx) {
                return None;
            }
            let list = tys.intern(Ty::List(elem));
            check_arg(&args[0], list, "the `List.concat` argument", ctx);
            Some(list)
        }
        Some(ListOp::Fold) => {
            if !arity(2, ctx) {
                return None;
            }
            let acc = type_of(
                &args[0],
                super::collections::fold_seed_expected(&args[0], ctx),
                ctx,
            )?;
            let step = Ty::Fn {
                params: vec![acc, elem],
                ret: acc,
            };
            check_arg(
                &args[1],
                tys.intern(step.clone()),
                "the `List.fold` step function",
                ctx,
            );
            Some(acc)
        }
        Some(ListOp::FoldEff) => {
            if !arity(2, ctx) {
                return None;
            }
            let acc = type_of(&args[0], None, ctx)?;
            let step = Ty::Fn {
                params: vec![acc, elem],
                ret: tys.intern(Ty::Effect(acc)),
            };
            check_arg(
                &args[1],
                tys.intern(step.clone()),
                "the `List.foldEff` step function",
                ctx,
            );
            // `foldEff` runs its effectful step function — like any
            // effectful function-value call, it is confined to effectful
            // contexts (0031).
            if !ctx.effectful {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.effect.fn_value_in_pure_context",
                        span,
                        "`List.foldEff` runs an effectful step function and cannot be called in a pure context",
                    )
                    .with_note(
                        "effectful function values may only be called where the enclosing body is effectful (its return type is an Effect)",
                    ),
                );
            }
            Some(tys.intern(Ty::Effect(acc)))
        }
        // v0.146 (ADR 0170) `forEach`, v0.147 (ADR 0171) `parForEach` (#3967: was
        // `parTraverse`), and the value-returning `parTraverse` (#3967).
        Some(o @ (ListOp::ForEach | ListOp::ParForEach | ListOp::ParTraverse)) => {
            super::list_par::check_effect_iter(method, o, args, elem, span, ctx)
        }
        // #3968: the bounded concurrent forms.
        Some(
            o @ (ListOp::ParForEachWith
            | ListOp::ParTraverseWith
            | ListOp::ParTraverseAllWith
            | ListOp::ParTraverseTryWith),
        ) => super::list_par_with::check_par_with(method, o, args, elem, span, ctx),
        // v0.148 (ADR 0172): the collect-all effectful iterators.
        // `traverseAll(f: A -> Effect[Result[B, E]]) -> Effect[List[Result[B, E]]]`
        // runs `f` over each element **in order**; `parTraverseAll` runs them
        // **concurrently**. Neither short-circuits: every element's outcome
        // (`Ok` or `Err`) is collected into the result list — a `Result` `Err` is
        // a value, not a fault, so nothing is discarded. Like `forEach`, each
        // runs an effectful function value and is confined to effectful contexts.
        Some(ListOp::TraverseAll | ListOp::ParTraverseAll) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::traverse_all_ret(ctx);
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![elem],
                hint,
                &format!("the `List.{}` function", method.name),
                ctx,
            )?;
            // The function must return `Effect[Result[B, E]]`; peel to the
            // `Result[B, E]` element the result list collects.
            let result_ty = match &*tys.get(ret) {
                Ty::Effect(inner) => match &*tys.get(*inner) {
                    Ty::Result(_, _) => *inner,
                    _ => {
                        ctx.errors.push(CompileError::new(
                            "bynk.types.combinator_return_mismatch",
                            args[0].span,
                            format!(
                                "the `List.{}` function must return `Effect[Result[B, E]]`, but returns `Effect[{}]`",
                                method.name,
                                inner.display(tys)
                            ),
                        ));
                        return None;
                    }
                },
                _ => {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.combinator_return_mismatch",
                        args[0].span,
                        format!(
                            "the `List.{}` function must return `Effect[Result[B, E]]`, but returns `{}`",
                            method.name,
                            ret.display(tys)
                        ),
                    ));
                    return None;
                }
            };
            if !ctx.effectful {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.effect.fn_value_in_pure_context",
                        span,
                        format!(
                            "`List.{}` runs an effectful function and cannot be called in a pure context",
                            method.name
                        ),
                    )
                    .with_note(
                        "effectful function values may only be called where the enclosing body is effectful (its return type is an Effect)",
                    ),
                );
            }
            Some(tys.intern(Ty::Effect(tys.intern(Ty::List(result_ty)))))
        }
        // v0.150 (ADR 0174): the **short-circuit** collect iterators.
        // `traverseTry(f: A -> Effect[Result[B, E]]) -> Effect[Result[List[B], E]]`
        // runs `f` over each element **in order**, stopping at the first `Err` and
        // returning it; `parTraverseTry` issues all concurrently, awaits them, and
        // returns the first `Err` in input order (or `Ok` of the collected values).
        // The fault-propagating counterpart to `traverseAll` (which gathers every
        // outcome). Like `forEach`, each runs an effectful function value and is
        // confined to effectful contexts.
        Some(ListOp::TraverseTry | ListOp::ParTraverseTry) => {
            if !arity(1, ctx) {
                return None;
            }
            let (ok_ty, err_ty) = check_try_fn_arg(&args[0], elem, &method.name, "List", ctx)?;
            if !ctx.effectful {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.effect.fn_value_in_pure_context",
                        span,
                        format!(
                            "`List.{}` runs an effectful function and cannot be called in a pure context",
                            method.name
                        ),
                    )
                    .with_note(
                        "effectful function values may only be called where the enclosing body is effectful (its return type is an Effect)",
                    ),
                );
            }
            Some(tys.intern(Ty::Effect(
                tys.intern(Ty::Result(tys.intern(Ty::List(ok_ty)), err_ty)),
            )))
        }
        // #2806: pure `Result` accumulation. `sequenceAll` gathers every `Err`
        // (`Result[List[T], List[E]]`); `sequenceTry` stops at the first
        // (`Result[List[T], E]`, `traverseTry`'s shape). The receiver must be a
        // `List[Result[T, E]]`; nothing runs a function value, so both are pure.
        Some(ListOp::SequenceAll | ListOp::SequenceTry) => {
            if !arity(0, ctx) {
                return None;
            }
            let Ty::Result(ok, err) = &*tys.get(elem) else {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.sequence_needs_result",
                        span,
                        format!(
                            "`List.{}` needs a `List[Result[T, E]]`, but the elements are `{}`",
                            method.name,
                            elem.display(tys)
                        ),
                    )
                    .with_note("`xs.map(f).sequenceAll()` collects the results of a fallible `f`"),
                );
                return None;
            };
            let ok_list = tys.intern(Ty::List(*ok));
            let err_ty = if op == Some(ListOp::SequenceAll) {
                tys.intern(Ty::List(*err))
            } else {
                *err
            };
            Some(tys.intern(Ty::Result(ok_list, err_ty)))
        }
        // v0.88 (ADR 0116, query-algebra slice 1): the eager in-memory builder
        // and terminal vocabulary as kernel methods. Lazy storage queries reuse
        // these names over a `Query[T]` receiver (slice 2); here every chain is
        // eager — builders return the collection, terminals return `T`.
        Some(ListOp::Map) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::ret_hint(ctx, kernel_hint::list_elem);
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![elem],
                hint,
                "the `List.map` function",
                ctx,
            )?;
            Some(tys.intern(Ty::List(ret)))
        }
        Some(ListOp::Filter) => {
            if !arity(1, ctx) {
                return None;
            }
            let p = Ty::Fn {
                params: vec![elem],
                ret: tys.intern(Ty::Base(BaseType::Bool)),
            };
            check_arg(
                &args[0],
                tys.intern(p.clone()),
                "the `List.filter` predicate",
                ctx,
            );
            Some(tys.intern(Ty::List(elem)))
        }
        Some(ListOp::FlatMap) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::same_shape(ctx, |t| matches!(t, Ty::List(_)));
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![elem],
                hint,
                "the `List.flatMap` function",
                ctx,
            )?;
            match &*tys.get(ret) {
                Ty::List(_) => Some(ret),
                _ => {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.combinator_return_mismatch",
                        args[0].span,
                        format!(
                            "the `List.flatMap` function must return a `List`, but returns `{}`",
                            ret.display(tys)
                        ),
                    ));
                    None
                }
            }
        }
        Some(ListOp::Take | ListOp::Skip) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(
                &args[0],
                tys.intern(Ty::Base(BaseType::Int)),
                &format!("the `List.{}` count", method.name),
                ctx,
            );
            Some(tys.intern(Ty::List(elem)))
        }
        Some(ListOp::Any | ListOp::All) => {
            if !arity(1, ctx) {
                return None;
            }
            let p = Ty::Fn {
                params: vec![elem],
                ret: tys.intern(Ty::Base(BaseType::Bool)),
            };
            check_arg(
                &args[0],
                tys.intern(p.clone()),
                &format!("the `List.{}` predicate", method.name),
                ctx,
            );
            Some(tys.intern(Ty::Base(BaseType::Bool)))
        }
        // v0.88 (ADR 0116 D2/D3/D4): ordering and aggregate vocabulary. The
        // key is the projection's return type; orderable/numeric widen through
        // `Ty::base()` (so Opaque keys, whose base is hidden, are rejected —
        // ordering an opaque id is meaningless). Empty aggregates are total:
        // min/max/average -> Option, sum -> the zero (D4).
        Some(ListOp::SortBy | ListOp::SortByDescending) => {
            if !arity(1, ctx) {
                return None;
            }
            let name = &method.name;
            let what = format!("the `List.{name}` key");
            let key = check_kernel_fn_arg(&args[0], vec![elem], &what, ctx)?;
            require_key_ord(key, &format!("List.{name}"), args[0].span, ctx);
            Some(tys.intern(Ty::List(elem)))
        }
        Some(ListOp::SortWith) => check_sort_with(args, elem, span, ctx),
        Some(ListOp::Distinct) => {
            if !arity(0, ctx) {
                return None;
            }
            require_keyable(elem, "List.distinct", span, ctx);
            Some(tys.intern(Ty::List(elem)))
        }
        Some(ListOp::DistinctBy) => {
            if !arity(1, ctx) {
                return None;
            }
            let key = check_kernel_fn_arg(&args[0], vec![elem], "the `List.distinctBy` key", ctx)?;
            require_keyable(key, "List.distinctBy", args[0].span, ctx);
            Some(tys.intern(Ty::List(elem)))
        }
        Some(ListOp::Sum) => {
            if !arity(1, ctx) {
                return None;
            }
            let key = check_kernel_fn_arg(&args[0], vec![elem], "the `List.sum` key", ctx)?;
            Some(sum_result(key, "List.sum", args[0].span, ctx))
        }
        Some(o @ (ListOp::FilterMap | ListOp::ZipWith | ListOp::TakeWhile | ListOp::SkipWhile)) => {
            super::list_more::check_list_more(method, o, args, elem, span, ctx)
        }
        Some(o @ ListOp::Count) if !args.is_empty() => {
            super::list_more::check_list_more(method, o, args, elem, span, ctx)
        }
        Some(o @ (ListOp::Min | ListOp::Max)) if args.is_empty() => {
            super::list_basics::check_list_basic(method, o, args, elem, span, ctx)
        }
        Some(
            o @ (ListOp::Reverse
            | ListOp::Find
            | ListOp::Contains
            | ListOp::Last
            | ListOp::LastOrElse
            | ListOp::IsEmpty
            | ListOp::Sort
            | ListOp::Traverse
            | ListOp::First
            | ListOp::FirstOrElse
            | ListOp::Count),
        ) => super::list_basics::check_list_basic(method, o, args, elem, span, ctx),
        Some(ListOp::Min | ListOp::Max) => {
            if !arity(1, ctx) {
                return None;
            }
            let key = check_kernel_fn_arg(
                &args[0],
                vec![elem],
                &format!("the `List.{}` key", method.name),
                ctx,
            )?;
            require_key_ord(key, &format!("List.{}", method.name), args[0].span, ctx);
            Some(tys.intern(Ty::Option(key)))
        }
        Some(ListOp::Average) => {
            if !arity(1, ctx) {
                return None;
            }
            let key = check_kernel_fn_arg(&args[0], vec![elem], "the `List.average` key", ctx)?;
            require_numeric(key, "List.average", args[0].span, ctx);
            // D3: average of a Duration is a Duration (integer-rounded millis);
            // average of Int/Float is a Float (no truncation).
            let result = match key.base(tys) {
                Some(BaseType::Duration) => Ty::Base(BaseType::Duration),
                _ => Ty::Base(BaseType::Float),
            };
            Some(tys.intern(Ty::Option(tys.intern(result))))
        }
        // v0.94 (ADR 0116/0120): joins & grouping, combiner form. Each projects
        // its result through `into` (no pair type); the result is `List[V]`.
        Some(ListOp::JoinOn) => Some(tys.intern(Ty::List(check_equi_join(
            args, elem, span, false, false, ctx,
        )?))),
        Some(ListOp::LeftJoin) => Some(tys.intern(Ty::List(check_equi_join(
            args, elem, span, false, true, ctx,
        )?))),
        Some(ListOp::Join) if args.len() == 1 => {
            super::string_more::check_list_join(method, args, elem, ctx)
        }
        Some(ListOp::Join) => {
            Some(tys.intern(Ty::List(check_pred_join(args, elem, span, false, ctx)?)))
        }
        Some(ListOp::GroupBy) => {
            Some(tys.intern(Ty::List(check_group_by(args, elem, span, false, ctx)?)))
        }
        // v0.119 (ADR 0155, DECISION C-a): `run.upTo(step)` — the history strictly
        // before `step`. A history-scoped accessor: admitted only when the element
        // is a synthesised history `Step`, so it never leaks onto ordinary lists
        // (it collapses into a general `List` slice if one ever lands). Returns the
        // prefix as an ordinary `List[Step]`.
        Some(ListOp::UpTo)
            if matches!(&*tys.get(elem), Ty::Named { name, kind: NamedKind::Record, .. }
                if name.starts_with("__History_") && name.ends_with("_Step")) =>
        {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(&args[0], elem, "the `History.upTo` step", ctx);
            Some(tys.intern(Ty::List(elem)))
        }
        None | Some(ListOp::UpTo) => {
            // Generated from `LIST_METHODS` (v0.30.2, ADR 0063) rather than
            // hand-listed here, so the two can't drift the way this message
            // and the table's `join`/`joinOn`/`leftJoin`/`groupBy` once did.
            let kernel = kernel_vocabulary(LIST_METHODS);
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "the built-in `List[{}]` type has no method `{}` — the kernel is {kernel}",
                    elem.display(tys),
                    method.name
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            None
        }
    }
}

/// v0.91 (ADR 0115): the lazy query vocabulary names — the builders/terminals a
/// `store` map receiver lifts into a `Query` (vs the entry ops `put`/`get`/…).
/// `count` is the query terminal; the map's entry-count op is `size`.
pub(crate) fn is_query_op(name: &str) -> bool {
    // Generated from the typed operations (#3164), so a `QueryOp` can't be left
    // out of the store-lift gate.
    QueryOp::from_name(name).is_some()
}

/// v0.91 (ADR 0115/0119, query-algebra slice 2): type a **lazy** storage-query
/// method on a `Query[T]` receiver (or a `store` field lifted into one). The
/// vocabulary mirrors the eager `List` one (ADR 0116), but **builders return
/// `Query[U]`** (still lazy, chainable) and **terminals return `Effect[T]`** (the
/// storage read folds into the agent's storage capability, ADR 0115 D5). `elem`
/// is the query's element type. Joins and `groupBy` arrive with slice 4.
pub(crate) fn check_query_kernel_method(
    method: &Ident,
    op: Option<QueryOp>,
    args: &[Expr],
    elem: TyId,
    receiver: Option<&Expr>,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let arity = |n: usize, ctx: &mut Ctx| {
        if args.len() != n {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`Query.{}` takes {n} argument{}, got {}",
                    method.name,
                    if n == 1 { "" } else { "s" },
                    args.len()
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return false;
        }
        true
    };
    // T3.6b: both wrappers take and return interned ids.
    let query = |t: TyId| tys.intern(Ty::Query(t));
    let eff = |t: TyId| tys.intern(Ty::Effect(t));
    match op {
        // -- builders (return Query) --
        Some(QueryOp::Filter) => {
            if !arity(1, ctx) {
                return None;
            }
            let p = Ty::Fn {
                params: vec![elem],
                ret: tys.intern(Ty::Base(BaseType::Bool)),
            };
            check_arg(
                &args[0],
                tys.intern(p.clone()),
                "the `Query.filter` predicate",
                ctx,
            );
            Some(query(elem))
        }
        Some(QueryOp::SortBy | QueryOp::SortByDescending) => {
            if !arity(1, ctx) {
                return None;
            }
            let name = &method.name;
            let what = format!("the `Query.{name}` key");
            let key = check_kernel_fn_arg(&args[0], vec![elem], &what, ctx)?;
            require_key_ord(key, &format!("Query.{name}"), args[0].span, ctx);
            Some(query(elem))
        }
        Some(QueryOp::Take | QueryOp::Skip) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(
                &args[0],
                tys.intern(Ty::Base(BaseType::Int)),
                &format!("the `Query.{}` count", method.name),
                ctx,
            );
            Some(query(elem))
        }
        Some(QueryOp::Distinct) => {
            if !arity(0, ctx) {
                return None;
            }
            require_keyable(elem, "Query.distinct", span, ctx);
            Some(query(elem))
        }
        Some(QueryOp::DistinctBy) => {
            if !arity(1, ctx) {
                return None;
            }
            let key = check_kernel_fn_arg(&args[0], vec![elem], "the `Query.distinctBy` key", ctx)?;
            require_keyable(key, "Query.distinctBy", args[0].span, ctx);
            Some(query(elem))
        }
        // -- terminals (return Effect) --
        Some(QueryOp::Collect) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(eff(tys.intern(Ty::List(elem))))
        }
        Some(QueryOp::First) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(eff(tys.intern(Ty::Option(elem))))
        }
        Some(QueryOp::FirstOrElse) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(&args[0], elem, "the `Query.firstOrElse` fallback", ctx);
            Some(eff(elem))
        }
        Some(
            o @ (QueryOp::Map
            | QueryOp::FlatMap
            | QueryOp::FilterMap
            | QueryOp::TakeWhile
            | QueryOp::SkipWhile),
        ) => super::query_more::check_query_more(method, o, args, elem, receiver, span, ctx),
        Some(o @ QueryOp::Count) if !args.is_empty() => {
            super::query_more::check_query_more(method, o, args, elem, receiver, span, ctx)
        }
        Some(QueryOp::Count) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(eff(tys.intern(Ty::Base(BaseType::Int))))
        }
        Some(QueryOp::Fold) => {
            if !arity(2, ctx) {
                return None;
            }
            let acc = type_of(&args[0], None, ctx)?;
            let step = Ty::Fn {
                params: vec![acc, elem],
                ret: acc,
            };
            check_arg(
                &args[1],
                tys.intern(step.clone()),
                "the `Query.fold` step function",
                ctx,
            );
            Some(eff(acc))
        }
        Some(QueryOp::Any | QueryOp::All) => {
            if !arity(1, ctx) {
                return None;
            }
            let p = Ty::Fn {
                params: vec![elem],
                ret: tys.intern(Ty::Base(BaseType::Bool)),
            };
            check_arg(
                &args[0],
                tys.intern(p.clone()),
                &format!("the `Query.{}` predicate", method.name),
                ctx,
            );
            Some(eff(tys.intern(Ty::Base(BaseType::Bool))))
        }
        Some(QueryOp::Sum) => {
            if !arity(1, ctx) {
                return None;
            }
            let key = check_kernel_fn_arg(&args[0], vec![elem], "the `Query.sum` key", ctx)?;
            Some(eff(sum_result(key, "Query.sum", args[0].span, ctx)))
        }
        Some(QueryOp::Min | QueryOp::Max) => {
            if !arity(1, ctx) {
                return None;
            }
            let key = check_kernel_fn_arg(
                &args[0],
                vec![elem],
                &format!("the `Query.{}` key", method.name),
                ctx,
            )?;
            require_key_ord(key, &format!("Query.{}", method.name), args[0].span, ctx);
            Some(eff(tys.intern(Ty::Option(key))))
        }
        Some(QueryOp::Average) => {
            if !arity(1, ctx) {
                return None;
            }
            let key = check_kernel_fn_arg(&args[0], vec![elem], "the `Query.average` key", ctx)?;
            require_numeric(key, "Query.average", args[0].span, ctx);
            let result = match key.base(tys) {
                Some(BaseType::Duration) => Ty::Base(BaseType::Duration),
                _ => Ty::Base(BaseType::Float),
            };
            Some(eff(tys.intern(Ty::Option(tys.intern(result)))))
        }
        // `forEach` (in turn), `parForEach` (concurrently: the broadcast form) and, #4177,
        // the retired `parTraverse` spelling. They share one type; see `query_par`.
        Some(op @ (QueryOp::ForEach | QueryOp::ParForEach | QueryOp::ParTraverse)) => {
            super::query_par::report_old_name(op, method, ctx);
            if !arity(1, ctx) {
                return None;
            }
            Some(super::query_par::check_step(method, args, elem, ctx))
        }
        // v0.149 (ADR 0173): the collect-all terminals over a lazy `Query`/a
        // lifted storage collection (the broadcast form for a held
        // `Map[K, Connection]`). `f: T -> Effect[Result[U, E]]`; every outcome is
        // gathered (no short-circuit) into `Effect[List[Result[U, E]]]`. The
        // `List.traverseAll`/`parTraverseAll` shape (ADR 0172) over the query
        // vocabulary, so the same fan-out reaches live connections.
        Some(QueryOp::TraverseAll | QueryOp::ParTraverseAll) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::traverse_all_ret(ctx);
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![elem],
                hint,
                &format!("the `Query.{}` function", method.name),
                ctx,
            )?;
            let result_ty = match &*tys.get(ret) {
                Ty::Effect(inner) => match &*tys.get(*inner) {
                    Ty::Result(_, _) => *inner,
                    _ => {
                        ctx.errors.push(CompileError::new(
                            "bynk.types.combinator_return_mismatch",
                            args[0].span,
                            format!(
                                "the `Query.{}` function must return `Effect[Result[U, E]]`, but returns `Effect[{}]`",
                                method.name,
                                inner.display(tys)
                            ),
                        ));
                        return None;
                    }
                },
                _ => {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.combinator_return_mismatch",
                        args[0].span,
                        format!(
                            "the `Query.{}` function must return `Effect[Result[U, E]]`, but returns `{}`",
                            method.name,
                            ret.display(tys)
                        ),
                    ));
                    return None;
                }
            };
            Some(eff(tys.intern(Ty::List(result_ty))))
        }
        // v0.150 (ADR 0174): the short-circuit collect terminals over a lazy
        // `Query`/a lifted storage collection — stop at the first `Err`, returning
        // `Effect[Result[List[U], E]]`. The `List.traverseTry`/`parTraverseTry`
        // shape over the query broadcast, so the fan-out reaches live connections.
        Some(QueryOp::TraverseTry | QueryOp::ParTraverseTry) => {
            if !arity(1, ctx) {
                return None;
            }
            let (ok_ty, err_ty) = check_try_fn_arg(&args[0], elem, &method.name, "Query", ctx)?;
            let list = tys.intern(Ty::List(ok_ty));
            Some(eff(tys.intern(Ty::Result(list, err_ty))))
        }
        // v0.94 (ADR 0116/0120): joins & grouping are lazy builders — they project
        // through `into` and stay chainable as `Query[V]`.
        Some(QueryOp::JoinOn) => Some(query(check_equi_join(args, elem, span, true, false, ctx)?)),
        Some(QueryOp::LeftJoin) => Some(query(check_equi_join(args, elem, span, true, true, ctx)?)),
        Some(QueryOp::Join) => Some(query(check_pred_join(args, elem, span, true, ctx)?)),
        Some(QueryOp::GroupBy) => Some(query(check_group_by(args, elem, span, true, ctx)?)),
        None => {
            // Generated from `QUERY_METHODS` (T1.6′) rather than hand-listed
            // here, so the two can't drift the way this message once did —
            // it fell behind when `join`/`joinOn`/`leftJoin`/`groupBy`
            // (ADR 0116/0120) landed in the table but not in this string.
            let kernel = kernel_vocabulary(QUERY_METHODS);
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "the built-in `Query[{}]` type has no method `{}` — the kernel is {kernel}",
                    elem.display(tys),
                    method.name
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            None
        }
    }
}

/// v0.100: type a built-in `Stream[T]` kernel method (real-time track slice 0).
/// The vocabulary is deliberately minimal at v1 — the lazy builders `map` and a
/// bounded `take` return `Stream[U]`/`Stream[T]`, and the single terminal
/// `collect` drains the stream into `Effect[List[T]]` (the observation point a
/// test asserts on). A fuller algebra (`filter`/`scan`/fan-in) earns its own
/// slice + ADR, as the query algebra did. `elem` is the stream's element type.
pub(crate) fn check_stream_kernel_method(
    method: &Ident,
    op: Option<StreamOp>,
    args: &[Expr],
    elem: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let arity = |n: usize, ctx: &mut Ctx| {
        if args.len() != n {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`Stream.{}` takes {n} argument{}, got {}",
                    method.name,
                    if n == 1 { "" } else { "s" },
                    args.len()
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return false;
        }
        true
    };
    let stream = |t: TyId| tys.intern(Ty::Stream(t));
    let eff = |t: TyId| tys.intern(Ty::Effect(t));
    match op {
        // -- builders (return Stream) --
        Some(StreamOp::Map) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::ret_hint(ctx, kernel_hint::stream_inner);
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![elem],
                hint,
                "the `Stream.map` function",
                ctx,
            )?;
            Some(stream(ret))
        }
        Some(StreamOp::Take) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(
                &args[0],
                tys.intern(Ty::Base(BaseType::Int)),
                "the `Stream.take` count",
                ctx,
            );
            Some(stream(elem))
        }
        // -- terminal (returns Effect) --
        Some(StreamOp::Collect) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(eff(tys.intern(Ty::List(elem))))
        }
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "the built-in `Stream[{}]` type has no method `{}` — builders are `map`/`take`, the terminal is `collect`",
                    elem.display(tys),
                    method.name
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            None
        }
    }
}

/// v0.100: the `Stream.of(xs)` static constructor — builds a deterministic
/// `Stream[T]` from a `List[T]` (the in-memory source v1 ships; live runtime
/// sources arrive with their consumers, e.g. the streaming-HTTP terminal). The
/// element type is inferred from the argument list. Mirrors the
/// `Duration.millis` / `Instant.fromEpochMillis` static-constructor shape.
pub(crate) fn check_stream_static(
    method: &Ident,
    args: &[Expr],
    span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    if method.name != OF {
        // The resolver owns the unknown-static diagnostic; don't double up.
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`Stream.of` takes 1 argument, got {}", args.len()),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    // #4637: an empty `[]` has no element type of its own, so the expected `Stream[T]` gives it
    // one, as the expected `Set`/`Map` do for `Set.of`/`Map.of`. Only an empty literal takes it: a
    // non-empty list keeps inferring from its elements, because `Streaming(Stream.of([...]))`
    // is checked against `Stream[String]` and also admits `SseEvent` elements. An element still
    // holding a type variable (a generic parameter) is no expectation yet.
    let expected_list = matches!(&args[0].kind, ExprKind::ListLit(items, ..) if items.is_empty())
        .then_some(expected)
        .flatten()
        .and_then(|t| super::peel_to_stream(t, tys))
        .filter(|t| !super::contains_var(*t, tys))
        .map(|t| tys.intern(Ty::List(t)));
    let arg_ty = type_of(&args[0], expected_list, ctx)?;
    match &*tys.get(arg_ty) {
        Ty::List(elem) => Some(tys.intern(Ty::Stream(*elem))),
        _ => {
            ctx.errors.push(CompileError::new(
                "bynk.types.argument_mismatch",
                args[0].span,
                format!(
                    "`Stream.of` expects a `List[T]`, but the argument is `{}`",
                    arg_ty.display(tys)
                ),
            ));
            None
        }
    }
}

/// v0.102: type a held-resource operation on a `Connection[F]` (real-time track
/// slice 2). `send(f: F)` writes a frame and is **non-consuming** (the binding
/// stays owned); `close()` is **consuming** (ends the connection's life). Both
/// are effectful (`Effect[()]`). The *ownership* transitions these imply are
/// enforced by the linearity pass (§3 step 11); this only types the call.
/// `frame` is the connection's `F` (the server→client frame type).
pub(crate) fn check_connection_method(
    method: &Ident,
    op: Option<ConnectionOp>,
    args: &[Expr],
    frame: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let eff_unit = || Ty::Effect(tys.intern(Ty::Unit));
    match op {
        Some(ConnectionOp::Send) => {
            if args.len() != 1 {
                ctx.errors.push(CompileError::new(
                    "bynk.types.method_arity",
                    span,
                    format!("`Connection.send` takes 1 argument, got {}", args.len()),
                ));
                for a in args {
                    let _ = type_of(a, None, ctx);
                }
                return None;
            }
            // The channel is typed: the frame must match `F` (a wrong-shaped
            // frame is a compile error at the `.send` site, §2.9.1).
            check_arg(&args[0], frame, "the `Connection.send` frame", ctx);
            Some(tys.intern(eff_unit()))
        }
        Some(ConnectionOp::Close) => {
            check_close_arguments(args, span, ctx).then(|| tys.intern(eff_unit()))
        }
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "the built-in `Connection[{}]` type has no method `{}` — the operations are `send` and `close`",
                    frame.display(tys),
                    method.name
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            None
        }
    }
}

/// #3902: `connection.close(code?, reason?)`. An application may send `1000` or `3000`-`4999`
/// (RFC 6455 reserves the rest, and `1004`, `1005`, `1006` and `1015` are never sent), and a reason
/// is at most 123 bytes of UTF-8. A literal outside either is a compile error; a computed one is
/// held to the same at run time (a code faults, a reason is cut on a character boundary).
fn check_close_arguments(args: &[Expr], span: Span, ctx: &mut Ctx) -> bool {
    let tys = ctx.tys;
    if args.len() > 2 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Connection.close` takes at most 2 arguments (`close(code?, reason?)`), got {}",
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return false;
    }
    if let Some(code) = args.first() {
        let int = tys.intern(Ty::Base(BaseType::Int));
        check_arg(code, int, "the `Connection.close` code", ctx);
        if let ExprKind::IntLit { value, .. } = &code.kind
            && !(*value == 1000 || (3000..=4999).contains(value))
        {
            ctx.errors.push(
                CompileError::new(
                    "bynk.ws.bad_close_code",
                    code.span,
                    format!("`{value}` is not a close code an application may send"),
                )
                .with_note(
                    "close with `1000` (normal) or a code from `3000` to `4999` for the application's own reasons; `1001` to `2999` are the protocol's, and `1004`, `1005`, `1006` and `1015` are never sent",
                ),
            );
        }
    }
    if let Some(reason) = args.get(1) {
        let string = tys.intern(Ty::Base(BaseType::String));
        check_arg(reason, string, "the `Connection.close` reason", ctx);
        if let ExprKind::StrLit(text, ..) = &reason.kind
            && text.len() > 123
        {
            ctx.errors.push(
                CompileError::new(
                    "bynk.ws.bad_close_reason",
                    reason.span,
                    format!(
                        "the close reason is {} bytes of UTF-8, but the protocol allows at most 123",
                        text.len()
                    ),
                )
                .with_note("shorten the reason; a computed reason is cut to 123 bytes on a character boundary"),
            );
        }
    }
    true
}

/// #3051: the operations on a case's `TestConnection[F]`. `sent()` is the frames
/// the server wrote, `closed()` whether the server closed it, `connection()` the
/// owned `Connection[F]` an agent receives (once per handle).
pub(crate) fn check_test_connection_method(
    method: &Ident,
    op: Option<TestConnectionOp>,
    args: &[Expr],
    frame: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let ret = match op {
        Some(TestConnectionOp::Sent) => Some(tys.intern(Ty::List(frame))),
        Some(TestConnectionOp::Closed) => Some(tys.intern(Ty::Base(BaseType::Bool))),
        // #3902: the code and reason the server closed with, when it gave them.
        Some(TestConnectionOp::CloseCode) => {
            let int = tys.intern(Ty::Base(BaseType::Int));
            Some(tys.intern(Ty::Option(int)))
        }
        Some(TestConnectionOp::CloseReason) => {
            let string = tys.intern(Ty::Base(BaseType::String));
            Some(tys.intern(Ty::Option(string)))
        }
        // #3901: the status a `system` case's upgrade was refused with (`401`, `403`, `400`), when it was.
        Some(TestConnectionOp::RefusedWith) => {
            let int = tys.intern(Ty::Base(BaseType::Int));
            Some(tys.intern(Ty::Option(int)))
        }
        Some(TestConnectionOp::Connection) => Some(tys.intern(Ty::Connection(frame))),
        None => None,
    };
    let Some(ret) = ret else {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "`TestConnection[{}]` has no method `{}` — it has `sent()`, `closed()`, `closeCode()`, `closeReason()`, `refusedWith()` and `connection()`",
                frame.display(tys),
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if !args.is_empty() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`TestConnection.{}` takes no arguments, got {}",
                method.name,
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    Some(ret)
}

/// v0.21: type a built-in numeric kernel method (ADR 0041). Conversions are
/// value methods on the bare base types: `Int -> Float` is total
/// (`toFloat`); `Float -> Int` is one of four named, lossy roundings — there
/// is deliberately no ambiguous `toInt`. v0.22a (ADR 0048) extends the
/// kernel with `abs`/`min`/`max`/`clamp` on both numeric types and
/// `isNaN`/`isFinite` on `Float`.
pub(crate) fn check_numeric_kernel_method(
    method: &Ident,
    op: Option<KernelOp>,
    args: &[Expr],
    base: BaseType,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let b = Ty::Base(base);
    // (parameter types, return type)
    let one = || vec![tys.intern(b.clone())];
    let sig: Option<(Vec<TyId>, Ty)> = match op {
        Some(KernelOp::Int(op)) => Some(match op {
            IntOp::ToFloat => (vec![], Ty::Base(BaseType::Float)),
            IntOp::Abs => (vec![], b.clone()),
            IntOp::Min | IntOp::Max => (one(), b.clone()),
            IntOp::Clamp => (
                vec![tys.intern(b.clone()), tys.intern(b.clone())],
                b.clone(),
            ),
            // v0.42 (ADR 0074): render a number as text — the missing direction
            // (`Int.parse` covers parsing). Total on both `Int` and `Float`.
            IntOp::ToString => (vec![], Ty::Base(BaseType::String)),
            // K6b (#2598): integer division companions and an exact power, each
            // faulting on a zero divisor or a result past the safe-integer range.
            IntOp::Div
            | IntOp::Rem
            | IntOp::Mod
            | IntOp::Pow
            | IntOp::And
            | IntOp::Or
            | IntOp::Xor
            | IntOp::AndNot
            | IntOp::Shl
            | IntOp::Shr => (one(), b.clone()),
        }),
        Some(KernelOp::Float(op)) => Some(match op {
            FloatOp::Round | FloatOp::Floor | FloatOp::Ceil | FloatOp::Truncate => {
                (vec![], Ty::Base(BaseType::Int))
            }
            FloatOp::Abs => (vec![], b.clone()),
            FloatOp::Min | FloatOp::Max => (one(), b.clone()),
            FloatOp::Clamp => (
                vec![tys.intern(b.clone()), tys.intern(b.clone())],
                b.clone(),
            ),
            FloatOp::ToString => (vec![], Ty::Base(BaseType::String)),
            FloatOp::IsNaN | FloatOp::IsFinite => (vec![], Ty::Base(BaseType::Bool)),
            // K6b (#2598): the `Float` functions over JS `Math`, host-defined
            // outside their domains as `Float` arithmetic is (ADR 0042).
            FloatOp::Sqrt
            | FloatOp::Exp
            | FloatOp::Ln
            | FloatOp::Log10
            | FloatOp::Log2
            | FloatOp::Sin
            | FloatOp::Cos
            | FloatOp::Tan
            | FloatOp::Asin
            | FloatOp::Acos
            | FloatOp::Atan => (vec![], b.clone()),
            FloatOp::Pow | FloatOp::Atan2 => (one(), b.clone()),
        }),
        // Not an operation of this kernel (`None`), or of another base.
        _ => None,
    };
    let Some((params, ret)) = sig else {
        let kernel = match base {
            BaseType::Int => {
                "`toFloat`, `toString`, `abs`, `min`, `max`, `clamp`, `div`, `rem`, `mod`, `pow`, `and`, `or`, `xor`, `andNot`, `shl`, `shr`"
            }
            _ => {
                "`round`, `floor`, `ceil`, `truncate`, `toString`, `abs`, `min`, `max`, \
                 `clamp`, `isNaN`, `isFinite`, `sqrt`, `pow`, `exp`, `ln`, `log10`, `log2`, \
                 `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`"
            }
        };
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "the built-in `{}` type has no method `{}` — the kernel is {kernel}",
                base.name(),
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`{}.{}` takes {} argument{}, got {}",
                base.name(),
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(&params) {
        check_arg(
            a,
            *p,
            &format!("the `{}.{}` argument", base.name(), method.name),
            ctx,
        );
    }
    Some(tys.intern(ret))
}

/// v0.86 (ADR 0112): type a `Duration` kernel method. `Duration` arithmetic and
/// comparison are operators (D3/D4); the kernel is the explicit escape to raw
/// milliseconds (`toMillis`) plus `toString`.
pub(crate) fn check_duration_kernel_method(
    method: &Ident,
    op: Option<DurationOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let sig: Option<(Vec<TyId>, Ty)> = match op {
        Some(
            DurationOp::ToMillis
            | DurationOp::ToSeconds
            | DurationOp::ToMinutes
            | DurationOp::ToHours
            | DurationOp::ToDays,
        ) => Some((vec![], Ty::Base(BaseType::Int))),
        Some(DurationOp::ToString | DurationOp::ToIso) => {
            Some((vec![], Ty::Base(BaseType::String)))
        }
        None => None,
    };
    let Some((params, ret)) = sig else {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "the built-in `Duration` type has no method `{}` — the kernel is `toMillis`, `toSeconds`, `toMinutes`, `toHours`, `toDays`, `toString`, `toIso`",
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Duration.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    Some(tys.intern(ret))
}

/// v0.90 (ADR 0114 D6): the `Instant` kernel — the explicit escape to raw epoch
/// milliseconds. Comparison/arithmetic are operators (D3); the static
/// `Instant.fromEpochMillis(n)` (the build-from-`Int` direction) is resolved
/// separately as a type static.
pub(crate) fn check_instant_kernel_method(
    method: &Ident,
    op: Option<InstantOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let sig: Option<(Vec<TyId>, Ty)> = match op {
        Some(InstantOp::ToEpochMillis) => Some((vec![], Ty::Base(BaseType::Int))),
        Some(InstantOp::ToString) => Some((vec![], Ty::Base(BaseType::String))),
        // K3 (#2592): RFC 3339 text in UTC.
        Some(InstantOp::ToIso) => Some((vec![], Ty::Base(BaseType::String))),
        None => None,
    };
    let Some((params, ret)) = sig else {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "the built-in `Instant` type has no method `{}` — the kernel is `toEpochMillis`, `toString`, `toIso`",
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Instant.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    Some(tys.intern(ret))
}

/// v0.110 (ADR 0142 D3/D4): the `Bytes` kernel — `length` (octet count) plus
/// the String-interop bridge. `toBase64` is total; `decodeUtf8` is partial
/// (`None` on an invalid UTF-8 sequence). Equality is an operator (D4, content
/// compare); the statics `Bytes.fromUtf8`/`fromBase64`/`empty` (the
/// build-from-`String` direction) are resolved separately as type statics.
///
/// #2016 (standard-library K1): `concat`, `slice` (clamped like
/// `String.slice`), `toHex` and `toBase64Url`. `compare` is no longer a `Bytes`
/// kernel: #3955 made it the universal `Ordering`-returning method.
pub(crate) fn check_bytes_kernel_method(
    method: &Ident,
    op: Option<BytesOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let bytes = Ty::Base(BaseType::Bytes);
    let int = Ty::Base(BaseType::Int);
    let sig: Option<(Vec<TyId>, Ty)> = match op {
        Some(BytesOp::Length) => Some((vec![], int.clone())),
        Some(BytesOp::ToBase64 | BytesOp::ToBase64Url | BytesOp::ToHex) => {
            Some((vec![], Ty::Base(BaseType::String)))
        }
        Some(BytesOp::DecodeUtf8) => {
            Some((vec![], Ty::Option(tys.intern(Ty::Base(BaseType::String)))))
        }
        Some(BytesOp::Concat) => Some((vec![tys.intern(bytes.clone())], bytes)),
        Some(BytesOp::Slice) => Some((
            vec![tys.intern(int.clone()), tys.intern(int.clone())],
            bytes,
        )),
        None => None,
    };
    let Some((params, ret)) = sig else {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "the built-in `Bytes` type has no method `{}` — the kernel is `length`, \
                 `concat`, `slice`, `toHex`, `toBase64`, `toBase64Url`, `decodeUtf8`",
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Bytes.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(&params) {
        check_arg(a, *p, &format!("the `Bytes.{}` argument", method.name), ctx);
    }
    Some(tys.intern(ret))
}

/// #3277: refuse, at compile time, the unsafe `Cookie { … }` literals the runtime
/// would otherwise fault on, and warn about a script-readable cookie. Only a
/// literal is judged: a computed field is left to the runtime backstop.
fn lint_cookie_literal(arg: &Expr, ctx: &mut Ctx) {
    use bynk_syntax::ast::ExprKind;
    let Some(shape) = super::cookie_lints::CookieShape::of(arg, ctx) else {
        return;
    };
    let fields = shape.fields;
    let field = |name: &str| {
        fields
            .iter()
            .find(|f| f.name.name == name)
            .and_then(|f| f.value.as_ref())
    };
    let bool_of = |name: &str| match field(name).map(|e| &e.kind) {
        Some(ExprKind::BoolLit(b)) => Some(*b),
        _ => None,
    };
    let insecure = bool_of("secure") == Some(false);
    let mut refuse = |code: &'static str, span: Span, msg: String, note: &str| {
        ctx.errors
            .push(CompileError::new(code, span, msg).with_note(note));
    };
    if insecure
        && matches!(
            field("sameSite").map(|e| &e.kind),
            Some(ExprKind::FieldAccess { field, .. }) if field.name == "Unrestricted"
        )
    {
        refuse(
            "bynk.http.cookie_samesite_none_insecure",
            arg.span,
            "a cookie with `sameSite: SameSite.Unrestricted` must be `secure`".to_string(),
            "browsers reject `SameSite=None` without `Secure`; remove `secure: false`",
        );
    }
    if insecure && bool_of("partitioned") == Some(true) {
        refuse(
            "bynk.http.cookie_partitioned_insecure",
            arg.span,
            "a `partitioned` cookie must be `secure`".to_string(),
            "`Partitioned` requires `Secure`; remove `secure: false`",
        );
    }
    if let Some(name) = shape.name.as_deref() {
        if name.to_ascii_lowercase().starts_with("__host-") {
            let has_domain = matches!(
                field("domain").map(|e| &e.kind),
                Some(ExprKind::Some(_) | ExprKind::Call { .. })
            );
            let bad_path = matches!(
                field("path").map(|e| &e.kind),
                Some(ExprKind::StrLit(p, ..)) if p != "/"
            );
            if insecure || has_domain || bad_path {
                refuse(
                    "bynk.http.cookie_host_prefix",
                    arg.span,
                    format!(
                        "the `__Host-` cookie `{name}` must be `secure`, have no `domain`, and use `path: \"/\"`"
                    ),
                    "a `__Host-` name binds the cookie to one origin; browsers drop it otherwise",
                );
            }
        } else if name.to_ascii_lowercase().starts_with("__secure-") && insecure {
            refuse(
                "bynk.http.cookie_secure_prefix",
                arg.span,
                format!("the `__Secure-` cookie `{name}` must be `secure`"),
                "browsers drop a `__Secure-` cookie that is not `Secure`; remove `secure: false`",
            );
        }
    }
    // #3329: a `Domain` attribute opens the cookie to every subdomain. A literal
    // `__Host-` name is already judged above (an error), so only the rest warn.
    let host_named = shape
        .name
        .as_deref()
        .is_some_and(|n| n.to_ascii_lowercase().starts_with("__host-"));
    if !host_named
        && let Some(d) = field("domain")
        && matches!(d.kind, ExprKind::Some(_) | ExprKind::Call { .. })
    {
        ctx.errors.push(
            CompileError::new(
                "bynk.http.cookie_domain_widens",
                d.span,
                "this cookie sets a `domain`, so every subdomain of it receives the cookie".to_string(),
            )
            .with_note(
                "drop `domain` to keep the cookie to this host, or name it `__Host-…` to have the compiler enforce that",
            ),
        );
    }
    if bool_of("httpOnly") == Some(false) {
        ctx.errors.push(
            CompileError::new(
                "bynk.http.cookie_script_readable",
                arg.span,
                "this cookie is readable by page scripts (`httpOnly: false`)".to_string(),
            )
            .with_note("keep `httpOnly` on unless a script genuinely needs to read the cookie"),
        );
    }
    super::cookie_lints::check(&shape, arg, ctx);
}

/// A type of the `bynk` adapter by name, from its embedded source (parsed once).
pub(crate) fn std_decl(name: &str) -> Option<std::sync::Arc<bynk_syntax::ast::TypeDecl>> {
    std_type_decls()
        .iter()
        .find(|t| t.name.name == name)
        .cloned()
}

/// The type the `bynk` adapter declares as `name`, as this unit names it: under its own name, or
/// the one the unit gave it (#5757, `consumes bynk { Cookie as Biscuit }`). A unit that names it
/// neither way gets the embedded declaration: a system suite sees only the types of the context
/// it tests (#3277).
pub(crate) fn std_decl_in(
    name: &str,
    types: &HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
) -> Option<std::sync::Arc<bynk_syntax::ast::TypeDecl>> {
    let embedded = std_decl(name)?;
    let is_it = |d: &&std::sync::Arc<bynk_syntax::ast::TypeDecl>| d.span == embedded.span;
    if let Some(own) = types.get(name).filter(is_it) {
        return Some(own.clone());
    }
    let renamed = types
        .iter()
        .filter(|(_, d)| is_it(d))
        .min_by_key(|(k, _)| *k);
    Some(renamed.map_or_else(|| embedded.clone(), |(_, d)| d.clone()))
}

/// Whether `name` is how this unit names the `bynk` adapter's `Cookie` (#5757).
pub(super) fn names_std_cookie(name: &str, ctx: &Ctx) -> bool {
    std_decl("Cookie")
        .zip(ctx.input.types.get(name))
        .is_some_and(|(std, own)| std.span == own.span)
}

/// Whether `ty` is the `bynk` adapter's `Cookie`, whatever name it is held under (#5757).
fn is_std_cookie(ty: TyId, ctx: &Ctx) -> bool {
    let Ty::Named { name, .. } = &*ctx.tys.get(ty) else {
        return false;
    };
    std_decl("Cookie")
        .zip(crate::checker::lookup_type_decl(name, ctx))
        .is_some_and(|(std, held)| std.span == held.span)
}

/// Every type the `bynk` adapter declares, from its embedded source (parsed once).
pub(crate) fn std_type_decls() -> &'static [std::sync::Arc<bynk_syntax::ast::TypeDecl>] {
    use bynk_syntax::ast::{CommonsItem, SourceUnit};
    type Decls = Vec<std::sync::Arc<bynk_syntax::ast::TypeDecl>>;
    static TYPES: std::sync::OnceLock<Decls> = std::sync::OnceLock::new();
    TYPES.get_or_init(|| {
        let parsed_types = || -> Option<Decls> {
            let unit = crate::firstparty::unit(bynk_std::BYNK_UNIT)?;
            let file = crate::project_model::firstparty_file_id(unit);
            let tokens = bynk_syntax::lexer::tokenize_in(unit.source, file).ok()?;
            let mut next_id = crate::project_model::FIRSTPARTY_ID_BASE
                + unit.id_block * crate::project_model::FIRSTPARTY_ID_BLOCK;
            let (parsed, _) = bynk_syntax::parser::parse_unit_with_warnings_from(
                &tokens,
                unit.source,
                &mut next_id,
            )
            .ok()?;
            let SourceUnit::Adapter(a) = &parsed else {
                return None;
            };
            Some(
                a.items
                    .iter()
                    .filter_map(|i| match i {
                        CommonsItem::Type(t) => Some(std::sync::Arc::new(t.clone())),
                        _ => None,
                    })
                    .collect(),
            )
        };
        parsed_types().unwrap_or_default()
    })
}

/// #3386: the `SignedCookie` actor `name` declared in this context (in any of its files), if it is one.
fn signed_cookie_actor<'a>(name: &str, ctx: &Ctx<'a>) -> Option<&'a bynk_syntax::ast::ActorDecl> {
    use bynk_syntax::ast::CommonsItem;
    let signed_cookie = |a: &bynk_syntax::ast::ActorDecl| {
        a.auth
            .as_ref()
            .and_then(|x| crate::actors::Scheme::from_name(&x.name))
            == Some(crate::actors::Scheme::SignedCookie)
    };
    // The context's actor table first (an actor of any file of the context, as a handler's `by`
    // resolves it), then this file's own items (a unit that has no table, such as a system suite).
    ctx.input
        .context
        .actors
        .get(name)
        .filter(|a| signed_cookie(a))
        .or_else(|| {
            ctx.input.commons.items.iter().find_map(|i| match i {
                CommonsItem::Actor(a) if a.name.name == name && signed_cookie(a) => Some(a),
                _ => None,
            })
        })
}

/// A principal bound by `by u: User` answers only `.identity`; `issue`, `expire` and `revokeAll` belong to
/// the actor, written by its name. For `u.expire()` on such a binding, the message and note that
/// name the fix, when the context declares a `SignedCookie` actor with the binding's identity.
pub(crate) fn method_on_non_named_type(recv_ty: TyId, method: &Ident, ctx: &Ctx) -> CompileError {
    match signed_cookie_binding_fix(recv_ty, method, ctx) {
        Some((message, note)) => {
            CompileError::new("bynk.types.method_on_non_named_type", method.span, message)
                .with_note(note)
        }
        None => CompileError::new(
            "bynk.types.method_on_non_named_type",
            method.span,
            format!(
                "type `{}` has no methods — only user-declared types support method calls",
                recv_ty.display(ctx.tys)
            ),
        ),
    }
}

fn signed_cookie_binding_fix(recv_ty: TyId, method: &Ident, ctx: &Ctx) -> Option<(String, String)> {
    if !matches!(method.name.as_str(), "issue" | "expire" | "revokeAll") {
        return None;
    }
    let tys = ctx.tys;
    let Ty::Actor(identity) = &*tys.get(recv_ty) else {
        return None;
    };
    let mut names: Vec<&str> = ctx
        .input
        .context
        .actors
        .values()
        .filter(|a| {
            a.auth
                .as_ref()
                .and_then(|x| crate::actors::Scheme::from_name(&x.name))
                == Some(crate::actors::Scheme::SignedCookie)
        })
        .filter(|a| {
            matches!(&a.identity, Some(bynk_syntax::ast::TypeRef::Named(id))
            if ctx.input.types.get(&id.name).is_some_and(|t| {
                crate::checker::named_ty(t, tys) == *identity
            }))
        })
        .map(|a| a.name.name.as_str())
        .collect();
    names.sort_unstable();
    let call = match names.as_slice() {
        [] => return None,
        [one] => format!("{one}.{}(…)", method.name),
        _ => format!("<Actor>.{}(…)", method.name),
    };
    let call = if method.name == "expire" {
        call.replace("(…)", "()")
    } else {
        call
    };
    Some((
        format!(
            "`{}` is not a method of a `by` binding: the binding is the verified caller and has `.identity` only",
            method.name
        ),
        format!(
            "write `{call}`, naming the actor, instead of calling `{}` on the binding",
            method.name
        ),
    ))
}

/// The `bynk` `Cookie` type: the caller's own, or, in a system suite that sees only the
/// context it tests, the embedded one.
fn bynk_cookie_ty(ctx: &Ctx) -> Option<TyId> {
    let found = std_decl_in("Cookie", &ctx.input.types)?;
    Some(crate::checker::named_ty(&found, ctx.tys))
}

/// #3386: type `Actor.issue(identity)` and `Actor.expire()` on a local `SignedCookie` actor.
/// `issue` takes the actor's identity type and answers `Effect[Cookie]` (it reads the `Clock`,
/// which the handler must list in `given`); `expire` answers the matching deletion `Cookie`.
/// Returns `None` when `receiver` is not such an actor, leaving the call to the other rules.
/// The actor is sealed by scope: another context cannot name it, so it cannot mint its identity.
pub(crate) fn check_signed_cookie_call(
    receiver: &Expr,
    method: &Ident,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    let ExprKind::Ident(actor) = &receiver.kind else {
        return None;
    };
    if ctx.lookup(actor.name.as_str()).is_some() {
        return None;
    }
    let decl = signed_cookie_actor(&actor.name, ctx)?;
    let tys = ctx.tys;
    ctx.refs.record(actor.span, SymbolKind::Actor, &actor.name);
    if method.name == "revokeAll" {
        return super::session_calls::check_revoke_all(decl, actor, args, span, expr_id, ctx);
    }
    let issue = method.name == "issue";
    if !issue && method.name != "expire" {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "a `SignedCookie` actor has no member `{}`: it has `issue(identity)`, `expire()` and, with `sessions = true`, `revokeAll(identity)`",
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    }
    let want = usize::from(issue);
    if args.len() != want {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`{}.{}` takes {want} argument{}, got {}",
                actor.name,
                method.name,
                if want == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    }
    let cookie = bynk_cookie_ty(ctx)?;
    ctx.callees.insert(
        expr_id,
        Callee::SignedCookie {
            actor: actor.name.clone(),
            issue,
            seam: Box::new(crate::actors::signed_cookie_seam_of(decl, None)?),
        },
    );
    if !issue {
        // #3938: with `sessions = true`, `expire()` also ends the current session server-side, so
        // it is an effect that runs in a handler (the session agent is reached from there).
        let sessions = crate::actors::signed_cookie_seam_of(decl, None).is_some_and(|s| s.sessions);
        if !sessions {
            return Some(Some(cookie));
        }
        if !ctx.effectful {
            ctx.errors.push(CompileError::new(
                "bynk.effect.capability_in_pure_context",
                span,
                format!(
                    "`{}.expire` ends the session in its session agent, so it can only be called inside an effectful body (one returning `Effect[T]`)",
                    actor.name
                ),
            ));
        }
        if ctx.in_fn_body {
            ctx.errors.push(super::session_calls::session_call_in_fn(
                span,
                &actor.name,
                "expire",
            ));
        } else if !ctx.in_service_handler && !ctx.in_test_body {
            ctx.errors.push(CompileError::new(
                "bynk.actor.signed_cookie_issue_outside_handler",
                span,
                format!(
                    "`{}.expire` can only be called in a service handler",
                    actor.name
                ),
            ));
        }
        return Some(Some(tys.intern(Ty::Effect(cookie))));
    }
    // The identity the cookie will carry is the actor's own type, so a handler can only issue a
    // session for a value that is already a valid, sealed identity.
    if let Some(bynk_syntax::ast::TypeRef::Named(id)) = &decl.identity
        && let Some(t) = ctx.input.types.get(&id.name).cloned()
    {
        let identity = crate::checker::named_ty(&t, tys);
        check_arg(
            &args[0],
            identity,
            &format!("the `{}.issue` identity", actor.name),
            ctx,
        );
    } else {
        let _ = type_of(&args[0], None, ctx);
    }
    if !ctx.effectful {
        ctx.errors.push(CompileError::new(
            "bynk.effect.capability_in_pure_context",
            span,
            format!(
                "`{}.issue` reads the clock, so it can only be called inside an effectful body (one returning `Effect[T]`)",
                actor.name
            ),
        ));
    }
    // The signing keys travel in a handler's deps; a provider's or an agent's carry only its
    // `given` capabilities, so there the call would fault on every request.
    if !ctx.in_service_handler && !ctx.in_fn_body && !ctx.in_test_body {
        ctx.errors.push(
            CompileError::new(
                "bynk.actor.signed_cookie_issue_outside_handler",
                span,
                format!("`{}.issue` can only be called in a service handler", actor.name),
            )
            .with_note(
                "the signing key reaches a handler, not a provider or an agent: issue the cookie in the handler and pass what a provider needs",
            ),
        );
    }
    if ctx.caps.capabilities.contains_key("Clock") {
        ctx.caps.given_used.insert("Clock".to_string());
    } else {
        ctx.errors.push(
            CompileError::new(
                "bynk.actor.signed_cookie_issue_needs_clock",
                span,
                format!(
                    "`{}.issue` reads the clock, but the {} does not list `Clock` in `given`",
                    actor.name,
                    if ctx.in_fn_body { "function" } else { "handler" },
                ),
            )
            .with_note(
                "add `consumes bynk { Clock }` to the context and `given Clock` to the handler or function, so the dependency is visible and a test can stub it",
            ),
        );
    }
    Some(Some(tys.intern(Ty::Effect(cookie))))
}

/// A call that mints or removes a cookie: `Actor.issue`/`Actor.expire` on a `SignedCookie` actor
/// (#3386) or `Record.field.cookie(v)`/`.expire()` on a cookie record (#3446).
pub(crate) fn check_cookie_call(
    receiver: &Expr,
    method: &Ident,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    check_signed_cookie_call(receiver, method, args, span, expr_id, ctx)
        .or_else(|| {
            super::api_key_calls::check_api_key_call(receiver, method, args, span, expr_id, ctx)
        })
        .or_else(|| check_cookie_field_call(receiver, method, args, span, expr_id, ctx))
}

/// #3446: type `Record.field.cookie(value)` and `Record.field.expire()` on a cookie record: the
/// `Cookie` whose name is the field's wire name and whose value is the field's value as its
/// decoder reads it, and the matching deletion. The call is recognised syntactically, ahead of
/// cross-context resolution, as `Actor.issue` is; `Record.field` on its own is not a value.
/// Returns `None` when the receiver is not such a form, leaving the call to the other rules; a
/// record's own static `cookie`/`expire` takes precedence, as anywhere else.
pub(crate) fn check_cookie_field_call(
    receiver: &Expr,
    method: &Ident,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    use bynk_syntax::ast::TypeBody;
    let expire = match method.name.as_str() {
        "cookie" => false,
        "expire" => true,
        _ => return None,
    };
    let ExprKind::FieldAccess {
        receiver: head,
        field,
    } = &receiver.kind
    else {
        return None;
    };
    let ExprKind::Ident(record) = &head.kind else {
        return None;
    };
    if ctx.lookup(record.name.as_str()).is_some() {
        return None;
    }
    let decl = ctx.input.types.get(&record.name).cloned()?;
    let TypeBody::Record(body) = &decl.body else {
        return None;
    };
    if ctx
        .input
        .methods
        .get(&record.name)
        .is_some_and(|m| m.statics.contains_key(&method.name))
    {
        return None;
    }
    let tys = ctx.tys;
    let skip_args = |ctx: &mut Ctx| {
        for a in args {
            let _ = type_of(a, None, ctx);
        }
    };
    let call = format!("{}.{}.{}", record.name, field.name, method.name);
    if !ctx
        .input
        .cross_context
        .cookie_records
        .contains(&record.name)
    {
        ctx.errors.push(
            CompileError::new(
                "bynk.http.cookie_field_not_cookie_record",
                receiver.span,
                format!(
                    "`{}` is not the `cookies` record of an `on http` handler in this unit, so `{call}` has no decoder to agree with",
                    record.name
                ),
            )
            .with_note(
                "a typed cookie is named and encoded as its record's decoder reads it; write an untyped `Cookie { name, value }` for a cookie in no record",
            ),
        );
        skip_args(ctx);
        return Some(None);
    }
    let Some(f) = body.fields.iter().find(|f| f.name.name == field.name) else {
        let names: Vec<&str> = body.fields.iter().map(|f| f.name.name.as_str()).collect();
        ctx.errors.push(
            CompileError::new(
                "bynk.http.cookie_field_unknown",
                field.span,
                format!("`{}` has no field `{}`", record.name, field.name),
            )
            .with_note(format!("its fields are {}", names.join(", "))),
        );
        skip_args(ctx);
        return Some(None);
    };
    // The field segment is an ordinary use of the field: rename and go-to-definition follow it.
    ctx.refs.record(record.span, SymbolKind::Type, &record.name);
    ctx.refs.record(
        field.span,
        SymbolKind::Field,
        &format!("{}.{}", record.name, f.name.name),
    );
    let want = usize::from(!expire);
    if args.len() != want {
        ctx.errors.push(
            CompileError::new(
                "bynk.http.cookie_field_arity",
                span,
                format!(
                    "`{call}` takes {}, got {}",
                    if expire {
                        "no arguments".to_string()
                    } else {
                        "one argument: the value to write".to_string()
                    },
                    args.len()
                ),
            )
            .with_note("write `Prefs.theme.cookie(Dark)` to set it and `Prefs.theme.expire()` to remove it"),
        );
        skip_args(ctx);
        return Some(None);
    }
    if matches!(f.type_ref, bynk_syntax::ast::TypeRef::List(..)) {
        ctx.errors.push(
            CompileError::new(
                "bynk.http.cookie_field_list",
                field.span,
                format!(
                    "`{}` is a `List` field: a repeated cookie name is several `Set-Cookie` lines, which one `Cookie` cannot be",
                    field.name
                ),
            )
            .with_note("write an untyped `Cookie { name, value }` for each, with `withCookie`"),
        );
        skip_args(ctx);
        return Some(None);
    }
    let cookie = bynk_cookie_ty(ctx)?;
    ctx.callees.insert(
        expr_id,
        Callee::CookieField {
            record: record.name.clone(),
            field: field.name.clone(),
            expire,
        },
    );
    if !expire {
        // An `Option[T]` field takes a `T`: the call is a *set*; `None` is `expire`.
        let value_ref = match &f.type_ref {
            bynk_syntax::ast::TypeRef::Option(inner, _) => inner.as_ref(),
            other => other,
        };
        if let Some(want) = resolve_type_ref(value_ref, &ctx.input.types, tys) {
            check_arg(&args[0], want, &format!("the value of `{call}`"), ctx);
        } else {
            let _ = type_of(&args[0], None, ctx);
        }
    }
    Some(Some(cookie))
}

/// #3277: type a method on an `HttpResult[T]`. `withCookie(c)` and `clearCookie(c)`
/// take a `bynk` `Cookie` and answer the same `HttpResult[T]` with the cookie
/// attached (the router sends one `Set-Cookie` per cookie); `cookies()` is the
/// `List[Cookie]` a result carries, which is how a test reads what a handler sets.
pub(crate) fn check_http_result_method(
    method: &Ident,
    op: Option<HttpResultOp>,
    receiver: &Expr,
    recv_ty: TyId,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // #3915: the response-header methods have their own rules.
    if let Some(op) = op.filter(|op| super::response_headers::is_response_header_op(*op)) {
        return super::response_headers::check_response_header_method(
            op, method, receiver, recv_ty, args, span, ctx,
        );
    }
    let Some(op) = op else {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "`HttpResult` has no method `{}` — it has `withCookie(c)`, `clearCookie(c)`, `cookies()`, `withHeader(name, value)`, `retryAfter(d)`, `at(url)`, `download(filename)` and `headers()`",
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    // The embedded declaration always parses, so there is one; a miss
    // would be a toolchain fault, answered by typing nothing.
    let Some(cookie) = bynk_cookie_ty(ctx) else {
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    let expected_args = usize::from(!matches!(op, HttpResultOp::Cookies));
    if args.len() != expected_args {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`HttpResult.{}` takes {} argument{}, got {}",
                method.name,
                expected_args,
                if expected_args == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    if let Some(a) = args.first() {
        // #5757: a cookie from a context that renamed `Cookie` is held under that context's key
        // for it where this unit names the type otherwise, or not at all. It is `bynk`'s either way.
        let what = format!("the `HttpResult.{}` cookie", method.name);
        if let Some(actual) = type_of(a, Some(cookie), ctx)
            && !is_std_cookie(actual, ctx)
        {
            check_arg_type(a, actual, cookie, &what, ctx);
        }

        lint_cookie_literal(a, ctx);
    }
    Some(match op {
        HttpResultOp::Cookies => tys.intern(Ty::List(cookie)),
        // The response-header methods returned above.
        _ => recv_ty,
    })
}

/// #2341 (decision A): type a method on an HTTP handler's `headers`
/// (`RequestHeaders`). `get(name)` reads a header case-insensitively, joining
/// repeated ones with `", "`; `bearer()` is the token of an
/// `Authorization: Bearer …` header; `clientIp()` is the client's address. Each
/// is `Option[String]`. `entries()` (#3752, experimental) is every header, as a
/// `Map[String, String]` of lower-case names.
pub(crate) fn check_request_headers_method(
    method: &Ident,
    op: Option<RequestHeadersOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let string = tys.intern(Ty::Base(BaseType::String));
    let params: Vec<TyId> = match op {
        Some(RequestHeadersOp::Get) => vec![string],
        Some(RequestHeadersOp::Bearer | RequestHeadersOp::ClientIp | RequestHeadersOp::Entries) => {
            vec![]
        }
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "`RequestHeaders` has no method `{}` — it has `get(name)`, `bearer()`, `clientIp()` and `entries()`",
                    method.name
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return None;
        }
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`RequestHeaders.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(&params) {
        check_arg(
            a,
            *p,
            &format!("the `RequestHeaders.{}` argument", method.name),
            ctx,
        );
    }
    if op == Some(RequestHeadersOp::Entries) {
        super::calls::refuse_experimental("bynk.RequestHeaders.entries", method.span, ctx);
        return Some(tys.intern(Ty::Map(string, string)));
    }
    Some(tys.intern(Ty::Option(string)))
}

/// #2854 (decision B): type a method on an HTTP handler's `query`
/// (`RequestQuery`). `get(name)` is the first value of a key, `all(name)` every
/// value in order, `params()` every key with its values.
pub(crate) fn check_request_query_method(
    method: &Ident,
    op: Option<RequestQueryOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let string = tys.intern(Ty::Base(BaseType::String));
    let strings = tys.intern(Ty::List(string));
    let (params, ret): (Vec<TyId>, TyId) = match op {
        Some(RequestQueryOp::Get) => (vec![string], tys.intern(Ty::Option(string))),
        Some(RequestQueryOp::All) => (vec![string], strings),
        Some(RequestQueryOp::Params) => (vec![], tys.intern(Ty::Map(string, strings))),
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "`RequestQuery` has no method `{}` — it has `get(name)`, `all(name)` and `params()`",
                    method.name
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return None;
        }
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`RequestQuery.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(&params) {
        check_arg(
            a,
            *p,
            &format!("the `RequestQuery.{}` argument", method.name),
            ctx,
        );
    }
    Some(ret)
}

/// #3277: type a method on an HTTP handler's raw `cookies` (`RequestCookies`).
/// `get(name)` is the first cookie of that name, `all(name)` every one in header
/// order, `names()` every distinct name.
pub(crate) fn check_request_cookies_method(
    method: &Ident,
    op: Option<RequestCookiesOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let string = tys.intern(Ty::Base(BaseType::String));
    let strings = tys.intern(Ty::List(string));
    let (params, ret): (Vec<TyId>, TyId) = match op {
        Some(RequestCookiesOp::Get) => (vec![string], tys.intern(Ty::Option(string))),
        Some(RequestCookiesOp::All) => (vec![string], strings),
        Some(RequestCookiesOp::Names) => (vec![], strings),
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "`RequestCookies` has no method `{}` — it has `get(name)`, `all(name)` and `names()`",
                    method.name
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return None;
        }
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`RequestCookies.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(&params) {
        check_arg(
            a,
            *p,
            &format!("the `RequestCookies.{}` argument", method.name),
            ctx,
        );
    }
    Some(ret)
}

/// #2380 (L5): type a method on an `Oidc` binder's `claims` (`TokenClaims`).
/// `get(name)` is the claim when it is a JSON string (`Option[String]`);
/// `getBool(name)` is the claim when it is a JSON boolean (`Option[Bool]`);
/// `getList(name)` is the claim when it is a JSON array of strings (`Option[List[String]]`,
/// `Some([])` for an empty array); `has(name)` is whether the claim is present, of any type.
pub(crate) fn check_token_claims_method(
    method: &Ident,
    op: Option<TokenClaimsOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let string = tys.intern(Ty::Base(BaseType::String));
    let ret = match op {
        Some(TokenClaimsOp::Get) => Ty::Option(string),
        Some(TokenClaimsOp::Has) => Ty::Base(BaseType::Bool),
        Some(TokenClaimsOp::GetBool) => Ty::Option(tys.intern(Ty::Base(BaseType::Bool))),
        Some(TokenClaimsOp::GetList) => Ty::Option(tys.intern(Ty::List(string))),
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "`TokenClaims` has no method `{}` — it has `get(name)`, `getBool(name)`, `getList(name)` and `has(name)`",
                    method.name
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return None;
        }
    };
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`TokenClaims.{}` takes 1 argument, got {}",
                method.name,
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    check_arg(
        &args[0],
        string,
        &format!("the `TokenClaims.{}` argument", method.name),
        ctx,
    );
    Some(tys.intern(ret))
}

/// #4111: type a method on a `Secret`. `reveal()` hands the text back as a `String`, the one
/// deliberate exit; `matches(candidate)` compares in constant time and answers a `Bool`;
/// `bearer()` and `basic(user)` make the `Authorization` a request carries.
///
/// #5365: an `Authorization` has `matches(other: Authorization)`, constant-time and available
/// everywhere, so a suite can assert on the credential a request carries; and `reveal()` inside a
/// test case only, for structured checks such as reading a JWT's claims. `Fetch` is the one place a
/// program reveals one.
pub(crate) fn check_secret_method(
    kind: crate::context_checks::SecretKind,
    method: &Ident,
    op: Option<SecretOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    use crate::context_checks::SecretKind;
    let tys = ctx.tys;
    let string = tys.intern(Ty::Base(BaseType::String));
    let has_method = match kind {
        SecretKind::Secret => op.is_some(),
        SecretKind::Authorization => matches!(op, Some(SecretOp::Matches | SecretOp::Reveal)),
        SecretKind::ApiKeyValue => false,
    };
    let Some(op) = op.filter(|_| has_method) else {
        let (name, has) = match kind {
            SecretKind::Secret => (
                "Secret",
                " — it has `reveal()`, `matches(candidate)`, `bearer()` and `basic(user)`",
            ),
            SecretKind::Authorization => (
                "Authorization",
                " — it has `matches(other)`, and `reveal()` inside a test case: it is set as a request's `authorization` and revealed only by `Fetch`",
            ),
            SecretKind::ApiKeyValue => (
                "ApiKeyValue",
                " — it has none: a handler returns the `ApiKeySecret` that `mint` answered, which shows the key once",
            ),
        };
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!("`{name}` has no method `{}`{has}", method.name),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    // #5365: an `Authorization`'s `reveal()` is for a test case; elsewhere its text stays inside the
    // `Authorization` until `Fetch` sends it.
    if kind == SecretKind::Authorization && op == SecretOp::Reveal && !ctx.in_test_body {
        ctx.errors.push(
            CompileError::new(
                "bynk.secret.authorization_reveal_outside_test",
                method.span,
                "`Authorization.reveal()` is valid only inside a test case",
            )
            .with_note(
                "a program sends an `Authorization` with `Fetch` and never reads its text; to check one, compare it with `matches(other)`, which is available everywhere, or read it with `reveal()` inside a test case",
            ),
        );
    }
    let expected_args = match op {
        SecretOp::Reveal | SecretOp::Bearer => 0,
        SecretOp::Matches | SecretOp::Basic => 1,
    };
    if args.len() != expected_args {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Secret.{}` takes {expected_args} argument{}, got {}",
                method.name,
                if expected_args == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    if let Some(a) = args.first() {
        if kind == SecretKind::Authorization {
            // #5365: `matches` takes the other `Authorization`, which a test builds as
            // `Secret.of("…").bearer()`.
            let other = authorization_ty(ctx)?;
            check_arg(a, other, "the `Authorization.matches` argument", ctx);
        } else {
            let what = match op {
                SecretOp::Matches => "the `Secret.matches` candidate",
                _ => "the `Secret.basic` user",
            };
            check_arg(a, string, what, ctx);
        }
    }
    Some(match op {
        SecretOp::Reveal => string,
        SecretOp::Matches => tys.intern(Ty::Base(BaseType::Bool)),
        SecretOp::Bearer | SecretOp::Basic => authorization_ty(ctx)?,
    })
}

/// The `Authorization` the `bynk` adapter exports: the caller's own entry for it, or its embedded
/// declaration when the caller consumes no `Authorization` by name.
fn authorization_ty(ctx: &Ctx) -> Option<TyId> {
    let decl = ctx
        .input
        .types
        .values()
        .find(|d| {
            crate::context_checks::secret_kind(d)
                == Some(crate::context_checks::SecretKind::Authorization)
        })
        .cloned()
        .or_else(|| std_decl("Authorization"))?;
    Some(crate::checker::named_ty(&decl, ctx.tys))
}

/// v0.22a: type a built-in `String` kernel method (ADR 0046). `String` is
/// opaque (no char access), so its operations are compiler built-ins
/// lowering to TS string methods — the 0034/0037 hybrid posture. Semantics
/// are UTF-16 code units, except `chars()` (code points, normatively).
pub(crate) fn check_string_kernel_method(
    method: &Ident,
    op: Option<StringOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let s = Ty::Base(BaseType::String);
    let int = Ty::Base(BaseType::Int);
    let boolean = Ty::Base(BaseType::Bool);
    let strings = Ty::List(tys.intern(s.clone()));
    // (parameter types, return type)
    let sig: Option<(Vec<TyId>, Ty)> = match op {
        Some(StringOp::Length) => Some((vec![], int.clone())),
        Some(StringOp::Split) => Some((vec![tys.intern(s.clone())], strings.clone())),
        Some(StringOp::Trim | StringOp::ToUpper | StringOp::ToLower) => Some((vec![], s.clone())),
        Some(StringOp::Contains | StringOp::StartsWith | StringOp::EndsWith) => {
            Some((vec![tys.intern(s.clone())], boolean.clone()))
        }
        // K6c (#2600): the regex methods. The pattern is a checked literal
        // (below); the rest of the signature is ordinary.
        Some(StringOp::MatchesRegex | StringOp::ContainsRegex) => {
            Some((vec![tys.intern(s.clone())], boolean))
        }
        Some(StringOp::FindRegex) => Some((
            vec![tys.intern(s.clone())],
            Ty::Option(tys.intern(Ty::List(tys.intern(Ty::Option(tys.intern(s.clone())))))),
        )),
        Some(StringOp::FindAllRegex) => Some((
            vec![tys.intern(s.clone())],
            Ty::List(tys.intern(Ty::List(tys.intern(Ty::Option(tys.intern(s.clone())))))),
        )),
        // #3979: the named groups of the first match, by name.
        Some(StringOp::FindRegexNamed) => {
            let group = tys.intern(Ty::Option(tys.intern(s.clone())));
            Some((
                vec![tys.intern(s.clone())],
                Ty::Option(tys.intern(Ty::Map(tys.intern(s.clone()), group))),
            ))
        }
        Some(StringOp::ReplaceRegex) => Some((
            vec![tys.intern(s.clone()), tys.intern(s.clone())],
            s.clone(),
        )),
        Some(StringOp::SplitRegex) => Some((vec![tys.intern(s.clone())], strings.clone())),
        Some(StringOp::Replace) => Some((
            vec![tys.intern(s.clone()), tys.intern(s.clone())],
            s.clone(),
        )),
        Some(StringOp::Slice) => Some((
            vec![tys.intern(int.clone()), tys.intern(int.clone())],
            s.clone(),
        )),
        Some(StringOp::IndexOf) => Some((vec![tys.intern(s.clone())], Ty::Option(tys.intern(int)))),
        Some(StringOp::Chars) => Some((vec![], strings)),
        Some(StringOp::Concat) => Some((vec![tys.intern(s.clone())], s.clone())),
        Some(
            o @ (StringOp::IsEmpty
            | StringOp::TrimStart
            | StringOp::TrimEnd
            | StringOp::PadStart
            | StringOp::PadEnd
            | StringOp::Repeat
            | StringOp::Lines
            | StringOp::LastIndexOf
            | StringOp::ReplaceFirst),
        ) => Some(super::string_more::signature(o, tys)),
        // #5488: Unicode normalisation, experimental.
        Some(StringOp::Nfc | StringOp::Nfd | StringOp::Nfkc | StringOp::Nfkd) => {
            let path = format!("bynk.String.{}", method.name);
            super::calls::refuse_experimental(&path, method.span, ctx);
            Some((vec![], s.clone()))
        }
        // K2 (#2594): percent-encoding over the UTF-8 bytes.
        Some(StringOp::PercentEncode) => Some((vec![], s.clone())),
        Some(StringOp::PercentDecode) => Some((vec![], Ty::Option(tys.intern(s.clone())))),
        None => None,
    };
    let Some((params, ret)) = sig else {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "the built-in `String` type has no method `{}` — the kernel is \
                 `length`, `split`, `trim`, `contains`, `startsWith`, `endsWith`, \
                 `replace`, `slice`, `indexOf`, `toUpper`, `toLower`, `chars`, `concat`, \
                 `percentEncode`, `percentDecode`, `matchesRegex`, `containsRegex`, `findRegex`, \
                 `findAllRegex`, `findRegexNamed`, `replaceRegex`, `splitRegex`, `isEmpty`, `trimStart`, `trimEnd`, \
                 `padStart`, `padEnd`, `repeat`, `lines`, `lastIndexOf`, `replaceFirst`, \
                 `nfc`, `nfd`, `nfkc`, `nfkd`",
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`String.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(&params) {
        check_arg(
            a,
            *p,
            &format!("the `String.{}` argument", method.name),
            ctx,
        );
    }
    if matches!(op, Some(StringOp::PadStart | StringOp::PadEnd)) {
        super::string_more::check_pad_fill(method, args, ctx);
    }
    // K6c (#2600): a regex method's pattern must be a string literal, so the
    // compile-time ReDoS checks can see it; then it is checked as a `Matches`
    // pattern is.
    if (method.name.ends_with("Regex") || matches!(op, Some(StringOp::FindRegexNamed)))
        && let Some(pattern) = args.first()
    {
        match &pattern.kind {
            ExprKind::StrLit(literal, ..) => {
                if let Err(e) = super::refinements::check_regex_literal(literal, pattern.span) {
                    ctx.errors.push(e);
                } else {
                    ctx.errors.extend(super::refinements::inline_flags_refusal(
                        literal,
                        pattern.span,
                    ));
                    if matches!(op, Some(StringOp::FindRegexNamed)) {
                        if let Some(name) = crate::regex_groups::duplicate_group_name(literal) {
                            ctx.errors.push(duplicate_group_name(&name, pattern.span));
                        } else if crate::regex_groups::group_names(literal).is_empty() {
                            ctx.errors.push(no_named_groups(pattern.span));
                        }
                    } else {
                        ctx.errors
                            .extend(super::refinements::repeated_group_name_refusal(
                                literal,
                                pattern.span,
                            ));
                    }
                }
            }
            _ => ctx.errors.push(
                CompileError::new(
                    "bynk.types.regex_not_literal",
                    pattern.span,
                    format!(
                        "the pattern of `String.{}` must be a string literal",
                        method.name
                    ),
                )
                .with_note(
                    "a pattern is checked for catastrophic backtracking (ReDoS) at compile \
                     time, which a pattern built at run time would escape; write it as a literal",
                ),
            ),
        }
    }
    Some(tys.intern(ret))
}

/// #3979: a group name used twice is refused by the runtimes, even across
/// alternatives, so the pattern would throw when it is built.
fn duplicate_group_name(name: &str, span: Span) -> CompileError {
    CompileError::new(
        "bynk.types.regex_duplicate_group_name",
        span,
        format!("the pattern of `String.findRegexNamed` names the group `{name}` more than once"),
    )
    .with_note("give each group its own name; a repeated name is refused when the pattern is built")
}

/// #3979: `findRegexNamed` reads a pattern's named groups, so a pattern with
/// none has nothing to key the result by.
fn no_named_groups(span: Span) -> CompileError {
    CompileError::new(
        "bynk.types.regex_no_named_groups",
        span,
        "the pattern of `String.findRegexNamed` has no named capture group",
    )
    .with_note(
        "name a group with `(?<name>…)`, or use `findRegex`, which returns the groups by position",
    )
}

/// #2683, #2711: the execution-context check shared by `e.within(d)` and
/// `a.race(b)`. Both hand an abandoned effect to the execution context's
/// `waitUntil` (it is never cancelled, track Q7), so each is legal only where a
/// service handler's `deps` supply that context: a service handler's body,
/// lambdas included, or a function's (#2719), which takes it as a hidden
/// trailing parameter. An agent handler (#2017), a WebSocket
/// handler and a provider body are refused. The check order is agent handler, pure context,
/// then outside a handler, so each position reports the remedy that applies to
/// it. Returns whether the call was refused; `codes` are the agent-handler,
/// pure-context and outside-handler diagnostics, in that order.
fn check_exec_context(name: &str, codes: [&'static str; 3], span: Span, ctx: &mut Ctx) -> bool {
    let [agent_code, pure_code, outside_code] = codes;
    let tys = ctx.tys;
    if ctx.in_agent_handler {
        let remedy = if name == "within" {
            "move the `within` to the service handler that calls the agent, or bound the work another way, such as `FetchOptions.timeout`"
        } else {
            "move the `race` to the service handler that calls the agent"
        };
        let what = if name == "within" {
            "the abandoned effect"
        } else {
            "the losing effect"
        };
        ctx.errors.push(
            CompileError::new(
                agent_code,
                span,
                format!("`{name}` cannot be used in an agent handler: an agent handler has no execution context to hand {what} to"),
            )
            .with_note(remedy),
        );
        true
    } else if !ctx.effectful {
        ctx.errors.push(
            CompileError::new(
                pure_code,
                span,
                format!(
                    "`{name}` can only be used inside an effectful body (one returning `Effect[T]`)"
                ),
            )
            .with_label(
                ctx.return_ty_span,
                format!("enclosing return type is `{}`", ctx.return_ty.display(tys)),
            )
            .with_note("change the enclosing handler's return type to `Effect[...]`"),
        );
        true
    } else if !ctx.in_service_handler && !ctx.in_fn_body {
        let what = if name == "within" {
            "the abandoned effect"
        } else {
            "the losing effect"
        };
        let case = if name == "within" {
            "a test `case` body is not a service handler either: address a service whose handler calls `within`, or call a function that does, and test it with `stub … after`."
        } else {
            "a test `case` body is not a service handler either: address a service whose handler calls `race`, or call a function that does, and test it with `stub … after`."
        };
        let advice = if name == "within" {
            "call the `within` from a service handler (not a WebSocket one), or from a function that one calls"
        } else {
            "call the `race` from a service handler (not a WebSocket one), or from a function that one calls"
        };
        ctx.errors.push(
            CompileError::new(
                outside_code,
                span,
                format!("`{name}` can only be used in a service handler's body or a function's: a provider operation, a WebSocket handler or a test `case` body has no execution context to hand {what} to"),
            )
            .with_note(format!(
                "{case} A WebSocket handler runs in the connection's Durable Object, which has no execution context, and a provider operation has none either; {advice}"
            )),
        );
        true
    } else {
        false
    }
}

/// The methods every `Effect[T]` has: `within` (#2683), `race` (#2711) and
/// `detach` (#3437), each checked by its own function.
pub(crate) fn check_effect_method(
    method: &Ident,
    receiver: &Expr,
    args: &[Expr],
    inner: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let checked = match method.name.as_str() {
        "within" => check_effect_within_method(method, args, inner, span, ctx),
        "race" => check_effect_race_method(args, inner, span, ctx),
        "map" | "andThen" => super::effect_more::check_map_and_then(method, args, inner, span, ctx),
        _ => check_effect_detach_method(receiver, args, span, ctx),
    };
    // #3518: what runs on in the background must not name a `Tcp` connection.
    if matches!(method.name.as_str(), "within" | "race" | "detach") {
        super::tcp_calls::refuse_connection_in_background(method, receiver, args, ctx);
    }
    checked
}

/// #2683: `e.within(d)` on any `Effect[T]` — `within(d: Duration) ->
/// Effect[Result[T, TimedOut]]`. It races `e` against a deadline and hands the
/// abandoned effect to the execution context's `waitUntil` (it is never
/// cancelled, track Q7); see [`check_exec_context`] for where it is legal.
pub(crate) fn check_effect_within_method(
    method: &Ident,
    args: &[Expr],
    inner: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let refused = check_exec_context(
        "within",
        [
            "bynk.within.in_agent_handler",
            "bynk.within.in_pure_context",
            "bynk.within.outside_handler",
        ],
        span,
        ctx,
    );
    let duration = tys.intern(Ty::Base(BaseType::Duration));
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`Effect.within` takes 1 argument, got {}", args.len()),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    check_arg(&args[0], duration, "the `Effect.within` deadline", ctx);
    let timed_out_ref = TypeRef::Named(Ident {
        name: "TimedOut".to_string(),
        span: method.span,
    });
    let Some(timed_out) = resolve_type_ref(&timed_out_ref, &ctx.input.types, tys) else {
        if !refused {
            ctx.errors.push(
                CompileError::new(
                    "bynk.within.timed_out_not_in_scope",
                    method.span,
                    "`within` yields `Result[_, TimedOut]`, but `TimedOut` is not in scope here",
                )
                .with_note(
                    "add the line `consumes bynk { TimedOut }` to this unit, or add `TimedOut` to its existing `consumes bynk { … }` list",
                ),
            );
        }
        return None;
    };
    let result = tys.intern(Ty::Result(inner, timed_out));
    Some(tys.intern(Ty::Effect(result)))
}

/// #3437: `e.detach()` on any `Effect[T]` — `detach() -> Effect[()]`. It stops
/// waiting: the effect is already running (effects are eager promises), so the
/// call registers it with the execution context's `waitUntil` and completes at
/// once. A failure (a fault, or an `Err` for a `Result` payload) is reported by
/// the runtime, never lost. It is refused in an agent
/// handler (no execution context; ADR 0487), in a store operation (a store write
/// is part of the handler's atomic commit) and outside an effectful body. A
/// function using it joins the needs-context set beside `within` and `race`.
pub(crate) fn check_effect_detach_method(
    receiver: &Expr,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    if ctx.in_agent_handler {
        if let Some(Callee::Store { field, op, .. }) = ctx.callees.get(&receiver.id) {
            let op = op.name();
            ctx.errors.push(
                CompileError::new(
                    "bynk.detach.store_op",
                    span,
                    format!(
                        "`{field}.{op}(…).detach()` detaches a store operation, but a store write is part of the agent handler's atomic commit — there is nothing to detach without waiting for"
                    ),
                )
                .with_note(format!(
                    "drop the `.detach()` and perform the write as a plain statement, `do {field}.{op}(…)`; it is staged and committed with the rest of the handler"
                )),
            );
        } else {
            ctx.errors.push(
                CompileError::new(
                    "bynk.detach.in_agent_handler",
                    span,
                    "`detach` cannot be used in an agent handler: an agent handler has no execution context to keep a detached effect alive",
                )
                .with_note(
                    "await the effect instead with `let _ <- ...` (or `do ...`), or move the `detach` to the service handler that calls the agent",
                ),
            );
        }
    } else if !ctx.effectful {
        ctx.errors.push(
            CompileError::new(
                "bynk.detach.in_pure_context",
                span,
                "`detach` can only be used inside an effectful body (one returning `Effect[T]`)",
            )
            .with_label(
                ctx.return_ty_span,
                format!("enclosing return type is `{}`", ctx.return_ty.display(tys)),
            )
            .with_note("change the enclosing function/handler's return type to `Effect[...]`"),
        );
    }
    if !args.is_empty() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`Effect.detach` takes 0 arguments, got {}", args.len()),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    Some(tys.intern(Ty::Effect(tys.intern(Ty::Unit))))
}

/// #2711: `a.race(b)` on `a: Effect[T]` — `race(other: Effect[T]) -> Effect[T]`.
/// The first side to succeed wins; the other is handed, uncancelled, to the
/// execution context's `waitUntil` (track Q7 option (b)), so it is legal exactly
/// where `within` is ([`check_exec_context`]). `race` is the first kernel method
/// to take an `Effect` as an argument: `other` is typed against `Effect[T]`, so a
/// mismatched `T` is an ordinary type error, and the argument is consumed by the
/// call rather than built and abandoned (#1658 does not descend into arguments).
pub(crate) fn check_effect_race_method(
    args: &[Expr],
    inner: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    check_exec_context(
        "race",
        [
            "bynk.race.in_agent_handler",
            "bynk.race.in_pure_context",
            "bynk.race.outside_handler",
        ],
        span,
        ctx,
    );
    let effect = tys.intern(Ty::Effect(inner));
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`Effect.race` takes 1 argument, got {}", args.len()),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    if let Some(actual) = type_of(&args[0], Some(effect), ctx)
        && !compatible(actual, effect, tys)
    {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.type_mismatch",
                args[0].span,
                format!(
                    "the `Effect.race` other side has type `{}`, but `{}` is required",
                    actual.display(tys),
                    effect.display(tys)
                ),
            )
            .with_note(
                "both sides of a `race` must produce the same type; map each side into a shared type first with `.map`, `.mapOk` or a lambda",
            ),
        );
    }
    Some(effect)
}

/// v0.22a: type a function-valued kernel argument (the 0048 combinators —
/// `map`/`andThen`/`mapErr`). Parameter types are known from the receiver;
/// the return is read from the actual: an expected return carrying a
/// flexible variable lets a lambda type bottom-up (the v0.20a pass-2 rule),
/// and `unify` captures it here. Returns the function's return type.
pub(super) fn check_kernel_fn_arg(
    arg: &Expr,
    params: Vec<TyId>,
    label: &str,
    ctx: &mut Ctx,
) -> Option<TyId> {
    check_kernel_fn_arg_hinted(arg, params, None, label, ctx)
}

/// [`check_kernel_fn_arg`] for a combinator whose result is built from the lambda's return
/// (`map`, `andThen`, …): `ret_hint`, read from the call's declared expected type by
/// [`super::kernel_hint::ret_hint`], is the expected return the lambda body is typed against
/// (#5145), so `Ok(x)` in it takes its type parameters from a declared `List[Result[Int, String]]`.
/// Without one the return is read bottom-up from the lambda, as before.
pub(super) fn check_kernel_fn_arg_hinted(
    arg: &Expr,
    params: Vec<TyId>,
    ret_hint: Option<TyId>,
    label: &str,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    const RET_VAR: &str = "__kernel_ret";
    let expected = Ty::Fn {
        params: params.clone(),
        ret: tys.intern(Ty::Var(RET_VAR.to_string())),
    };
    // The hint only ever adds. The lambda is typed first exactly as it was before the hint
    // existed; a program that types that way keeps its outcome and its diagnostics (an `Effect`
    // expected for a pure body would otherwise lift it, a faulting body would satisfy any shape).
    // It is typed again against the hint in two cases: it reports an error that way, because it has
    // no type for its `Ok`/`Err`/`None`; or it types cleanly but returns something the declared type
    // does not accept (an `Int` where a refined element is declared), so a literal the refinement
    // admits can be typed from it. The retry is accepted only if it is clean and the body is typed
    // as written; otherwise the lambda is typed once more as before.
    let mark = TypingMark::take(ctx);
    let mut actual = type_of(arg, Some(tys.intern(expected.clone())), ctx);
    let returns_off_hint = |actual: Option<TyId>, ctx: &Ctx| {
        ret_hint.is_some_and(|hint| match actual.map(|a| tys.get(a)).as_deref() {
            Some(Ty::Fn { ret, .. }) => !compatible(*ret, hint, ctx.tys),
            _ => false,
        })
    };
    // A retry inside a retry is bounded: the nested lambdas of a program that is wrong
    // anyway would otherwise be typed once more at each level.
    if let Some(ret) = ret_hint
        && (mark.has_error_since(ctx) || returns_off_hint(actual, ctx))
        && ctx.kernel_retry_depth < MAX_KERNEL_RETRY_DEPTH
    {
        mark.rollback(ctx);
        let against = tys.intern(Ty::Fn {
            params: params.clone(),
            ret,
        });
        ctx.kernel_retry_depth += 1;
        let hinted = type_of(arg, Some(against), ctx);
        ctx.kernel_retry_depth -= 1;
        match hinted {
            Some(h)
                if !mark.has_error_since(ctx) && kernel_hint::typed_as_written(arg, ret, ctx) =>
            {
                actual = Some(h);
            }
            _ => {
                // Not accepted: type it once more as before, so the errors, hints, references and
                // requirements are exactly those of a lambda that was never retried.
                mark.rollback(ctx);
                ctx.kernel_retry_depth += 1;
                actual = type_of(arg, Some(tys.intern(expected.clone())), ctx);
                ctx.kernel_retry_depth -= 1;
            }
        }
    }
    let actual = actual?;
    let mut subst: HashMap<String, TyId> = HashMap::new();
    // #2727: `unify` never binds a variable to the bottom type, so a lambda
    // that only faults leaves the return unbound; its return is `Never`, and the
    // combinator's result takes its type from the position it appears in.
    let faulting_ret = match &*tys.get(actual) {
        Ty::Fn { ret, .. } if matches!(&*tys.get(*ret), Ty::Never) => Some(*ret),
        _ => None,
    };
    if unify(tys.intern(expected), actual, &mut subst, tys)
        && let Some(ret) = subst.get(RET_VAR).cloned().or(faulting_ret)
    {
        // `unify` is permissive ground-vs-ground; re-check the whole shape.
        let want = Ty::Fn { params, ret };
        if compatible(actual, tys.intern(want), tys) {
            return Some(ret);
        }
    }
    ctx.errors.push(CompileError::new(
        "bynk.types.argument_mismatch",
        arg.span,
        format!(
            "{label} expects a function over the receiver's value, but got `{}`",
            actual.display(tys)
        ),
    ));
    None
}

/// v0.150 (ADR 0174): infer a `traverseTry`/`parTraverseTry` function argument's
/// return type, which MUST be `Effect[Result[U, E]]`, and peel it to `(U, E)`.
/// `recv` is the collection's element type; `kind` is `"List"` or `"Query"` (for
/// the diagnostic). A non-`Result` effect is `bynk.types.combinator_return_mismatch`.
fn check_try_fn_arg(
    arg: &Expr,
    elem: TyId,
    method: &str,
    kind: &str,
    ctx: &mut Ctx,
) -> Option<(TyId, TyId)> {
    let tys = ctx.tys;
    let hint = kernel_hint::traverse_try_ret(ctx);
    let ret = check_kernel_fn_arg_hinted(
        arg,
        vec![elem],
        hint,
        &format!("the `{kind}.{method}` function"),
        ctx,
    )?;
    match &*tys.get(ret) {
        Ty::Effect(inner) => match &*tys.get(*inner) {
            Ty::Result(ok, err) => Some((*ok, *err)),
            _ => {
                ctx.errors.push(CompileError::new(
                    "bynk.types.combinator_return_mismatch",
                    arg.span,
                    format!(
                        "the `{kind}.{method}` function must return `Effect[Result[U, E]]`, but returns `Effect[{}]`",
                        inner.display(tys)
                    ),
                ));
                None
            }
        },
        _ => {
            ctx.errors.push(CompileError::new(
                "bynk.types.combinator_return_mismatch",
                arg.span,
                format!(
                    "the `{kind}.{method}` function must return `Effect[Result[U, E]]`, but returns `{}`",
                    ret.display(tys)
                ),
            ));
            None
        }
    }
}

/// v0.22a: type a built-in `Option[T]` kernel method (ADR 0048) — the
/// combinators as value methods on the compiler-known receiver (collision-
/// free, unlike free functions imported by bare name).
pub(crate) fn check_option_kernel_method(
    method: &Ident,
    op: Option<OptionOp>,
    args: &[Expr],
    inner: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let arity = |n: usize, ctx: &mut Ctx| {
        if args.len() != n {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`Option.{}` takes {n} argument{}, got {}",
                    method.name,
                    if n == 1 { "" } else { "s" },
                    args.len()
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return false;
        }
        true
    };
    match op {
        Some(OptionOp::Map) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::ret_hint(ctx, kernel_hint::option_inner);
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![inner],
                hint,
                "the `Option.map` function",
                ctx,
            )?;
            Some(tys.intern(Ty::Option(ret)))
        }
        Some(OptionOp::AndThen) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::same_shape(ctx, |t| matches!(t, Ty::Option(_)));
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![inner],
                hint,
                "the `Option.andThen` function",
                ctx,
            )?;
            match &*tys.get(ret) {
                Ty::Option(_) => Some(ret),
                _ => {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.combinator_return_mismatch",
                        args[0].span,
                        format!(
                            "the `Option.andThen` function must return an `Option`, but returns `{}`",
                            ret.display(tys)
                        ),
                    ));
                    None
                }
            }
        }
        Some(OptionOp::GetOrElse) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(&args[0], inner, "the `Option.getOrElse` fallback", ctx);
            Some(inner)
        }
        Some(OptionOp::IsSome) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(tys.intern(Ty::Base(BaseType::Bool)))
        }
        Some(OptionOp::OkOr) => {
            if !arity(1, ctx) {
                return None;
            }
            let err = type_of(&args[0], None, ctx)?;
            Some(tys.intern(Ty::Result(inner, err)))
        }
        Some(OptionOp::IsNone) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(tys.intern(Ty::Base(BaseType::Bool)))
        }
        Some(OptionOp::OrElse) => {
            if !arity(1, ctx) {
                return None;
            }
            // #2838: the fallback is a thunk, so it is only run on `None`.
            let want = tys.intern(Ty::Option(inner));
            // The fallback returns the receiver's own type, which the combinator fixes.
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![],
                Some(want),
                "the `Option.orElse` function",
                ctx,
            )?;
            if compatible(ret, want, tys) {
                Some(want)
            } else {
                ctx.errors.push(CompileError::new(
                    "bynk.types.combinator_return_mismatch",
                    args[0].span,
                    format!(
                        "the `Option.orElse` function must return `{}`, but returns `{}`",
                        want.display(tys),
                        ret.display(tys)
                    ),
                ));
                None
            }
        }
        Some(OptionOp::Filter) => {
            if !arity(1, ctx) {
                return None;
            }
            let p = Ty::Fn {
                params: vec![inner],
                ret: tys.intern(Ty::Base(BaseType::Bool)),
            };
            check_arg(
                &args[0],
                tys.intern(p),
                "the `Option.filter` predicate",
                ctx,
            );
            Some(tys.intern(Ty::Option(inner)))
        }
        // #5408: `Option.any(p)`, as `List.any(p)` over zero or one element.
        Some(OptionOp::Any) => {
            if !arity(1, ctx) {
                return None;
            }
            let p = Ty::Fn {
                params: vec![inner],
                ret: tys.intern(Ty::Base(BaseType::Bool)),
            };
            check_arg(&args[0], tys.intern(p), "the `Option.any` predicate", ctx);
            Some(tys.intern(Ty::Base(BaseType::Bool)))
        }
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "the built-in `Option[{}]` type has no method `{}` — the kernel is \
                     `map`, `andThen`, `getOrElse`, `isSome`, `isNone`, `orElse`, `filter`, `any`, `okOr`",
                    inner.display(tys),
                    method.name
                ),
            ));
            if method.name == "flatMap" {
                // #2838 (decision B): one name per operation, no alias.
                if let Some(last) = ctx.errors.last_mut() {
                    *last = last
                        .clone()
                        .with_note("`flatMap` is spelled `andThen` on `Option`");
                }
            }
            // #5408: the name `Option` shares with `List` for this question is `any`.
            if matches!(method.name.as_str(), "exists" | "isSomeAnd")
                && let Some(last) = ctx.errors.last_mut()
            {
                *last = last.clone().with_note(
                    "this is spelled `any` on `Option`, as it is on `List`: `opt.any((x) => …)`",
                );
            }
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            None
        }
    }
}

/// v0.22a: type a built-in `Result[T, E]` kernel method (ADR 0048).
pub(crate) fn check_result_kernel_method(
    method: &Ident,
    op: Option<ResultOp>,
    args: &[Expr],
    ok: TyId,
    err: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let arity = |n: usize, ctx: &mut Ctx| {
        if args.len() != n {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`Result.{}` takes {n} argument{}, got {}",
                    method.name,
                    if n == 1 { "" } else { "s" },
                    args.len()
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return false;
        }
        true
    };
    match op {
        Some(ResultOp::Map) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::ret_hint(ctx, kernel_hint::result_ok);
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![ok],
                hint,
                "the `Result.map` function",
                ctx,
            )?;
            Some(tys.intern(Ty::Result(ret, err)))
        }
        Some(ResultOp::AndThen) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::same_shape(ctx, |t| matches!(t, Ty::Result(..)));
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![ok],
                hint,
                "the `Result.andThen` function",
                ctx,
            )?;
            match &*tys.get(ret) {
                Ty::Result(b, e2) => {
                    let (b, e2) = (*b, *e2);
                    if !compatible(e2, err, tys) && !compatible(err, e2, tys) {
                        ctx.errors.push(CompileError::new(
                            "bynk.types.combinator_return_mismatch",
                            args[0].span,
                            format!(
                                "the `Result.andThen` function's error type `{}` does not match the receiver's `{}`",
                                e2.display(tys),
                                err.display(tys)
                            ),
                        ));
                        return None;
                    }
                    Some(tys.intern(Ty::Result(b, err)))
                }
                _ => {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.combinator_return_mismatch",
                        args[0].span,
                        format!(
                            "the `Result.andThen` function must return a `Result`, but returns `{}`",
                            ret.display(tys)
                        ),
                    ));
                    None
                }
            }
        }
        Some(ResultOp::MapErr) => {
            if !arity(1, ctx) {
                return None;
            }
            let hint = kernel_hint::ret_hint(ctx, kernel_hint::result_err);
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![err],
                hint,
                "the `Result.mapErr` function",
                ctx,
            )?;
            Some(tys.intern(Ty::Result(ok, ret)))
        }
        Some(ResultOp::GetOrElse) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(&args[0], ok, "the `Result.getOrElse` fallback", ctx);
            Some(ok)
        }
        Some(ResultOp::IsOk) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(tys.intern(Ty::Base(BaseType::Bool)))
        }
        Some(ResultOp::IsErr) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(tys.intern(Ty::Base(BaseType::Bool)))
        }
        Some(ResultOp::Ok) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(tys.intern(Ty::Option(ok)))
        }
        // #3969: recovery from an `Err`, and the `Err` side as an `Option`.
        Some(o @ (ResultOp::OrElse | ResultOp::Err)) => {
            super::result_more::check_result_more(o, method, args, ok, err, span, ctx)
        }
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "the built-in `Result[{}, {}]` type has no method `{}` — the kernel is \
                     `map`, `andThen`, `mapErr`, `orElse`, `getOrElse`, `isOk`, `isErr`, `ok`, `err`",
                    ok.display(tys),
                    err.display(tys),
                    method.name
                ),
            ));
            if method.name == "flatMap" {
                // #2838 (decision B): one name per operation, no alias.
                if let Some(last) = ctx.errors.last_mut() {
                    *last = last
                        .clone()
                        .with_note("`flatMap` is spelled `andThen` on `Result`");
                }
            }
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            None
        }
    }
}

/// The `Effect[Result[T, E]]` combinators (design doc §2.8.3) — the
/// compiler-synthesised methods on the universal cross-context shape. Each is
/// syntactic sugar for a composition of Effect's `.map`/`.flatMap` with
/// Result's success/error split; the desugaring is the semantics (the emitter
/// inlines it). `ok`/`err` are the peeled `Result` parameters of the receiver's
/// `Effect[Result[ok, err]]`.
///
/// - `mapOk(f: T -> U)         : Effect[Result[U, E]]` — map the success value.
/// - `mapErr(f: E -> F)        : Effect[Result[T, F]]` — map the error.
/// - `flatMapOk(f: T -> Effect[Result[U, E]]) : Effect[Result[U, E]]` — chain a
///   further effectful-fallible step on success (same `E`).
/// - `flatMapErr(f: E -> Effect[Result[T, F]]): Effect[Result[T, F]]` — attempt
///   an effectful recovery on error (same `T`).
///
/// These produce an `Effect` value (they do not *run* it), so — unlike the
/// eager `List.forEach`/`traverseTry` iterators — they are not confined to
/// effectful contexts: a pure helper may transform an `Effect[Result[…]]` it was
/// handed and return it.
pub(crate) fn check_effect_result_kernel_method(
    method: &Ident,
    op: Option<EffectResultOp>,
    args: &[Expr],
    ok: TyId,
    err: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let arity = |n: usize, ctx: &mut Ctx| {
        if args.len() != n {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`Effect[Result].{}` takes {n} argument{}, got {}",
                    method.name,
                    if n == 1 { "" } else { "s" },
                    args.len()
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return false;
        }
        true
    };
    match op {
        Some(EffectResultOp::MapOk) => {
            if !arity(1, ctx) {
                return None;
            }
            // The expected `Effect[Result[U, E]]`'s `U`.
            let tys_ = ctx.tys;
            let hint = kernel_hint::ret_hint(ctx, |t| {
                kernel_hint::effect_inner(t).and_then(|i| kernel_hint::result_ok(&tys_.get(i)))
            });
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![ok],
                hint,
                "the `Effect[Result].mapOk` function",
                ctx,
            )?;
            Some(tys.intern(Ty::Effect(tys.intern(Ty::Result(ret, err)))))
        }
        Some(EffectResultOp::MapErr) => {
            if !arity(1, ctx) {
                return None;
            }
            // The expected `Effect[Result[T, F]]`'s `F`.
            let tys_ = ctx.tys;
            let hint = kernel_hint::ret_hint(ctx, |t| {
                kernel_hint::effect_inner(t).and_then(|i| kernel_hint::result_err(&tys_.get(i)))
            });
            let ret = check_kernel_fn_arg_hinted(
                &args[0],
                vec![err],
                hint,
                "the `Effect[Result].mapErr` function",
                ctx,
            )?;
            Some(tys.intern(Ty::Effect(tys.intern(Ty::Result(ok, ret)))))
        }
        Some(EffectResultOp::FlatMapOk) => {
            if !arity(1, ctx) {
                return None;
            }
            // `f: T -> Effect[Result[U, E]]` — peel the effectful `Result` and
            // require its error to match the receiver's `E` (the chain keeps a
            // single error type, exactly as `?` does).
            let (u, e2) = check_effect_result_fn_arg(&args[0], ok, &method.name, ctx)?;
            if !compatible(e2, err, tys) && !compatible(err, e2, tys) {
                ctx.errors.push(CompileError::new(
                    "bynk.types.combinator_return_mismatch",
                    args[0].span,
                    format!(
                        "the `Effect[Result].flatMapOk` function's error type `{}` does not match the receiver's `{}`",
                        e2.display(tys),
                        err.display(tys)
                    ),
                ));
                return None;
            }
            Some(tys.intern(Ty::Effect(tys.intern(Ty::Result(u, err)))))
        }
        Some(EffectResultOp::FlatMapErr) => {
            if !arity(1, ctx) {
                return None;
            }
            // `f: E -> Effect[Result[T, F]]` — the recovery must produce the
            // receiver's success type `T`; its error `F` becomes the result's.
            let (t2, f) = check_effect_result_fn_arg(&args[0], err, &method.name, ctx)?;
            if !compatible(t2, ok, tys) && !compatible(ok, t2, tys) {
                ctx.errors.push(CompileError::new(
                    "bynk.types.combinator_return_mismatch",
                    args[0].span,
                    format!(
                        "the `Effect[Result].flatMapErr` recovery must produce the receiver's success type `{}`, but produces `{}`",
                        ok.display(tys),
                        t2.display(tys)
                    ),
                ));
                return None;
            }
            Some(tys.intern(Ty::Effect(tys.intern(Ty::Result(ok, f)))))
        }
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "the built-in `Effect[Result[{}, {}]]` type has no method `{}` — the kernel is {}",
                    ok.display(tys),
                    err.display(tys),
                    method.name,
                    kernel_vocabulary(EFFECT_RESULT_METHODS)
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            None
        }
    }
}

/// Infer an `Effect[Result[T, E]]`-combinator function argument whose return
/// MUST be `Effect[Result[U, F]]`, peeling it to `(U, F)`. `param` is the
/// single parameter type the receiver dictates (the `Ok` type for `flatMapOk`,
/// the `Err` type for `flatMapErr`). A non-`Effect[Result]` return is
/// `bynk.types.combinator_return_mismatch`. Mirrors [`check_try_fn_arg`], with
/// the `Effect[Result]` diagnostic wording.
fn check_effect_result_fn_arg(
    arg: &Expr,
    param: TyId,
    method: &str,
    ctx: &mut Ctx,
) -> Option<(TyId, TyId)> {
    let tys = ctx.tys;
    let ret = check_kernel_fn_arg(
        arg,
        vec![param],
        &format!("the `Effect[Result].{method}` function"),
        ctx,
    )?;
    match &*tys.get(ret) {
        Ty::Effect(inner) => match &*tys.get(*inner) {
            Ty::Result(ok, err) => Some((*ok, *err)),
            _ => {
                ctx.errors.push(CompileError::new(
                    "bynk.types.combinator_return_mismatch",
                    arg.span,
                    format!(
                        "the `Effect[Result].{method}` function must return `Effect[Result[U, E]]`, but returns `Effect[{}]`",
                        inner.display(tys)
                    ),
                ));
                None
            }
        },
        _ => {
            ctx.errors.push(CompileError::new(
                "bynk.types.combinator_return_mismatch",
                arg.span,
                format!(
                    "the `Effect[Result].{method}` function must return `Effect[Result[U, E]]`, but returns `{}`",
                    ret.display(tys)
                ),
            ));
            None
        }
    }
}

/// v0.22b: whether a type can pass through the typed JSON codec — every
/// boundary-serialisable shape: bases, named types, and the built-in
/// generic containers over them. Functions, effects, `HttpResult`, the
/// error builtins, and type variables cannot.
/// #3192: the diagnostic for a recursive generic type reaching a codec target
/// — a `Json.encode`/`decode` target or a `Codable` witness here, the same
/// use-site refusal `reject_fn_types` makes for a declared position.
pub(crate) fn recursive_generic_error(
    rg: &bynk_syntax::ast::RecursiveGenericPath,
    span: bynk_syntax::span::Span,
) -> CompileError {
    crate::context_checks::recursive_generic_at_boundary(rg, span, "a position that needs a codec")
}

/// v0.174 (#592): a recursive generic type reachable anywhere in `t` (as a codec
/// target, nested inside one, or contained in a named type's fields), with the
/// field path it is reached through, or `None`. A recursive generic has no
/// codec yet, so it cannot cross a boundary — this reports it with a specific
/// diagnostic rather than the generic `json_uncodable` (#3192: the walk now
/// follows named types into their declarations).
pub(crate) fn first_recursive_generic(
    t: TyId,
    types: &std::collections::HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<bynk_syntax::ast::RecursiveGenericPath> {
    match &*tys.get(t) {
        Ty::Named { name, args, .. } => {
            let ident = Ident {
                name: name.clone(),
                span: Span::default(),
            };
            let head = if args.is_empty() {
                TypeRef::Named(ident)
            } else {
                TypeRef::App {
                    name: ident,
                    args: Vec::new(),
                    span: Span::default(),
                }
            };
            bynk_syntax::ast::recursive_generic_path(&head, types).or_else(|| {
                args.iter()
                    .find_map(|a| first_recursive_generic(*a, types, tys))
            })
        }
        Ty::Result(a, b) | Ty::Map(a, b) => first_recursive_generic(*a, types, tys)
            .or_else(|| first_recursive_generic(*b, types, tys)),
        Ty::Option(a)
        | Ty::List(a)
        | Ty::Set(a)
        | Ty::Effect(a)
        | Ty::HttpResult(a, _)
        | Ty::HttpOutcome(a)
        | Ty::Query(a)
        | Ty::Stream(a)
        | Ty::TestConnection(a)
        | Ty::Connection(a) => first_recursive_generic(*a, types, tys),
        Ty::Fn { params, ret } => params
            .iter()
            .find_map(|p| first_recursive_generic(*p, types, tys))
            .or_else(|| first_recursive_generic(*ret, types, tys)),
        _ => None,
    }
}

/// #3276: whether `t` is a record of form fields (the legal body of a `@form`
/// route), reporting `bynk.types.form_uncodable` when it is not.
fn form_codec_target(t: TyId, span: Span, verb: &str, ctx: &mut Ctx) -> bool {
    let tys = ctx.tys;
    let reason = match &*tys.get(t) {
        Ty::Named { name: n, .. } => {
            match ctx.input.types.get(n.as_str()).map(|d| d.body.clone()) {
                Some(bynk_syntax::ast::TypeBody::Record(rec)) => rec
                    .fields
                    .iter()
                    .find(|f| {
                        !crate::context_checks::is_query_field_type(&f.type_ref, &ctx.input.types)
                    })
                    .map(|f| {
                        format!(
                            "field `{}` has type `{}`, which a form cannot carry",
                            f.name.name,
                            crate::context_checks::ts_type_ref_display(&f.type_ref)
                        )
                    }),
                _ => Some("it is not a record".to_string()),
            }
        }
        _ => Some("it is not a record".to_string()),
    };
    match reason {
        None => true,
        Some(why) => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.form_uncodable",
                    span,
                    format!("`Form` {verb} a record of form fields, but {why}"),
                )
                .with_note(
                    "a form field is a `String`, `Int`, `Bool`, `Decimal`, an enum, or a refined or opaque type over one, optionally in an `Option` or a `List`; form keys are flat, so a nested record is not allowed. The target is a record type named directly (an alias of a record is not accepted)",
                ),
            );
            false
        }
    }
}

/// v0.22b: type the `Json` codec statics (ADR 0045). `encode(v) -> String`
/// over any codable value (it throws on a non-finite `Float`, per 0040 —
/// documented, not typed); `decode[T](s) -> Result[T, DecodeError]` with `T`
/// explicit (`Json.decode[Order](s)`) or inferred from an expected
/// `Result[T, DecodeError]`. #3214: `Yaml.decode[T]` is typed by the same code
/// (`ns` is `Json` or `Yaml`; `Yaml` has no `encode`): the YAML text parses to the
/// same JSON-shaped tree, so the target domain and the result are `Json.decode`'s.
pub(crate) fn check_json_static(
    ns: &str,
    method: &Ident,
    type_args: &[TypeRef],
    args: &[Expr],
    span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let arity1 = |ctx: &mut Ctx| {
        if args.len() != 1 {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`Json.{}` takes 1 argument, got {}",
                    method.name,
                    args.len()
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return false;
        }
        true
    };
    match method.name.as_str() {
        // #3276 (decision G): `Form.encode(v)`, the text a `@form` route reads, for a
        // record of form fields.
        "encode" if ns == "Form" => {
            if !type_args.is_empty() {
                ctx.errors.push(CompileError::new(
                    "bynk.generics.type_arg_mismatch",
                    span,
                    "`Form.encode` takes no type arguments — its type comes from the value",
                ));
            }
            if !arity1(ctx) {
                return None;
            }
            let t = type_of(&args[0], None, ctx)?;
            if !form_codec_target(t, args[0].span, "encodes", ctx) {
                return None;
            }
            Some(tys.intern(Ty::Base(BaseType::String)))
        }
        "encode" | "encodePlain" if ns == "Json" => {
            // #2991: `encodePlain` is `encode` writing `Option` as `v` / `null`.
            let plain = method.name == "encodePlain";
            if !type_args.is_empty() {
                ctx.errors.push(CompileError::new(
                    "bynk.generics.type_arg_mismatch",
                    span,
                    format!(
                        "`Json.{}` takes no type arguments — its type comes from the value",
                        method.name
                    ),
                ));
            }
            if !arity1(ctx) {
                return None;
            }
            let t = type_of(&args[0], None, ctx)?;
            if let Some(rec) = first_recursive_generic(t, &ctx.input.types, tys) {
                ctx.errors.push(recursive_generic_error(&rec, args[0].span));
                return None;
            }
            if let Some(statement) = super::d1::carried_statement(t, &ctx.input.types, tys) {
                ctx.errors.push(super::d1::statement_at_boundary(
                    args[0].span,
                    "a `Json` codec target",
                    &statement,
                ));
                return None;
            }
            if let Some(err) =
                crate::templates::html_codec_error(t, &ctx.input.types, tys, args[0].span)
            {
                ctx.errors.push(err);
                return None;
            }
            let codec_types = super::codable::codec_types(ctx).into_owned();
            if !super::codable::json_codable(t, &codec_types, tys, &ctx.type_vars) {
                let mut err =
                    CompileError::new(
                        "bynk.types.json_uncodable",
                        args[0].span,
                        format!("`{}` cannot be encoded as JSON", t.display(tys)),
                    )
                    .with_note(
                        "the codec covers base types, named types, and the built-in \
                         containers over them — not functions, effects, streams (or a type that carries one), `bynk.crypto` keys, or error builtins",
                    );
                if let Some(n) = super::codable::key_note(t, &ctx.input.types, tys)
                    .or_else(|| super::codable::secret_note(t, &codec_types, tys))
                {
                    err = err.with_note(n);
                }
                ctx.errors.push(err);
                return None;
            }
            if !super::codable::require_codable_rigid(
                ctx,
                t,
                args[0].span,
                "`Json.encode` encodes this value",
            ) {
                return None;
            }
            if plain {
                // #2991 (decision D): the generic codec witness always writes the
                // tagged form, so plain encoding is for concrete types.
                if super::contains_var(t, tys) {
                    ctx.errors.push(
                        CompileError::new(
                            "bynk.json.encode_plain_generic",
                            args[0].span,
                            format!(
                                "`Json.encodePlain` cannot encode `{}`: its type mentions a type parameter",
                                t.display(tys)
                            ),
                        )
                        .with_note(
                            "a generic value encodes through its `Codable` witness, which writes `Option` tagged; encode at a concrete type, or use `Json.encode`",
                        ),
                    );
                    return None;
                }
                // #2991 (decision C): the ambiguity rule of #2858's plain routes.
                if let Some(payload) =
                    super::codable::null_payload_option_ty(t, &ctx.input.types, tys)
                {
                    ctx.errors.push(
                        CompileError::new(
                            "bynk.json.nested_option_plain",
                            args[0].span,
                            format!(
                                "`Option[{payload}]`: `Some({some})` and `None` would both write `null` in plain JSON",
                                some = if payload == "()" { "()" } else { "…" },
                            ),
                        )
                        .with_note(
                            "an `Option` payload that can itself be `null` (`Option[T]` or `()`) is ambiguous; model it as a sum type, or use `Json.encode`",
                        ),
                    );
                    return None;
                }
            }
            Some(tys.intern(Ty::Base(BaseType::String)))
        }
        // P4c (#2628): `decodeSql` is `decode` over a SQLite row, whose
        // `Bool` columns arrive as `0`/`1`.
        "decode" | "decodeSql" if ns == "Json" || method.name == "decode" => {
            let op = method.name.as_str();
            if !arity1(ctx) {
                return None;
            }
            check_arg(
                &args[0],
                tys.intern(Ty::Base(BaseType::String)),
                &format!("the `{ns}.{op}` input"),
                ctx,
            );
            let t = match type_args {
                // #712: report (not silently swallow) an unknown target type —
                // `Json.decode[Typo]("{}")` previously compiled clean.
                [one] => resolve_expr_type_ref(one, ctx)?,
                [] => match expected.map(|e| tys.get(e)).as_deref() {
                    Some(Ty::Result(t, e)) if *e == tys.intern(Ty::DecodeError) => *t,
                    _ => {
                        ctx.errors.push(
                            CompileError::new(
                                "bynk.generics.uninferable_type_arg",
                                span,
                                format!("cannot infer the target type of `{ns}.{op}`"),
                            )
                            .with_note(format!(
                                "give it explicitly (`{ns}.decode[Order](s)`) or use the \
                                     result where a `Result[T, DecodeError]` is expected"
                            )),
                        );
                        return None;
                    }
                },
                _ => {
                    ctx.errors.push(CompileError::new(
                        "bynk.generics.type_arg_mismatch",
                        span,
                        format!(
                            "`{ns}.{op}` takes exactly one type argument, got {}",
                            type_args.len()
                        ),
                    ));
                    return None;
                }
            };
            if let Some(rec) = first_recursive_generic(t, &ctx.input.types, tys) {
                ctx.errors.push(recursive_generic_error(&rec, span));
                return None;
            }
            if let Some(statement) = super::d1::carried_statement(t, &ctx.input.types, tys) {
                ctx.errors.push(super::d1::statement_at_boundary(
                    span,
                    &format!("a `{ns}` codec target"),
                    &statement,
                ));
                return None;
            }
            if op == "decodeSql"
                && let Err(why) = super::d1::check_row_shape(t, &ctx.input.types, tys)
            {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.sql_row_shape",
                        span,
                        format!("`Json.decodeSql` decodes SQL rows, but {why}"),
                    )
                    .with_note(
                        "the target is a record whose fields are `Int`, `Float`, `String`, \
                         `Bool` or `Bytes` (or a refined or opaque type over one, or an \
                         `Option` of either), or a `List` of such records",
                    ),
                );
                return None;
            }
            if op == "decodeSql" {
                super::d1::record_decode(&args[0], span, t, ctx);
            }
            if let Some(err) = crate::templates::html_codec_error(t, &ctx.input.types, tys, span) {
                ctx.errors.push(err);
                return None;
            }
            // #5363: `Json.decode` may fill a `Secret` field from a JSON string; `Yaml`, `Form` and the SQL
            // row decoders may not.
            let codec_types = super::codable::codec_types(ctx).into_owned();
            let decodable = if ns == "Json" && op != "decodeSql" {
                super::codable::json_decodable(t, &codec_types, tys, &ctx.type_vars)
            } else {
                super::codable::json_codable(t, &codec_types, tys, &ctx.type_vars)
            };
            if !decodable || t == tys.intern(Ty::Unit) {
                let mut err =
                    CompileError::new(
                        "bynk.types.json_uncodable",
                        span,
                        format!(
                            "`{}` cannot be decoded from {}",
                            t.display(tys),
                            match ns {
                                "Yaml" => "YAML",
                                "Form" => "a form",
                                _ => "JSON",
                            }
                        ),
                    )
                    .with_note(
                        "the codec covers base types, named types, and the built-in \
                         containers over them — not functions, effects, streams (or a type that carries one), `bynk.crypto` keys, or error builtins",
                    );
                if let Some(n) = super::codable::key_note(t, &ctx.input.types, tys) {
                    err = err.with_note(n);
                }
                ctx.errors.push(err);
                return None;
            }
            if ns == "Form" && !form_codec_target(t, span, "decodes into", ctx) {
                return None;
            }
            if !super::codable::require_codable_rigid(
                ctx,
                t,
                span,
                &format!("`{ns}.{op}` decodes into this type"),
            ) {
                return None;
            }
            Some(tys.intern(Ty::Result(t, tys.intern(Ty::DecodeError))))
        }
        _ => {
            // The resolver owns the unknown-static diagnostic.
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            None
        }
    }
}

/// v0.22a: type the numeric parse statics — `Int.parse(s)` /
/// `Float.parse(s)` (`-> Option[T]`, ADR 0048). Parsing is full-string
/// (trailing garbage is `None`, unlike `parseFloat`); an out-of-safe-range
/// `Int` or non-finite `Float` is `None`.
pub(crate) fn check_numeric_parse_static(
    type_name: &Ident,
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // K6b (#2598): `Float.pi()` and `Float.e()`, the two constants.
    if type_name.name == FLOAT && matches!(method.name.as_str(), "pi" | "e") {
        if !args.is_empty() {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`Float.{}` takes no arguments, got {}",
                    method.name,
                    args.len()
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return None;
        }
        return Some(tys.intern(Ty::Base(BaseType::Float)));
    }
    if method.name != "parse" {
        // The resolver owns the unknown-static diagnostic; don't double up.
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`{}.parse` takes 1 argument, got {}",
                type_name.name,
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    check_arg(
        &args[0],
        tys.intern(Ty::Base(BaseType::String)),
        &format!("the `{}.parse` argument", type_name.name),
        ctx,
    );
    let inner = if type_name.name == INT {
        BaseType::Int
    } else {
        BaseType::Float
    };
    Some(tys.intern(Ty::Option(tys.intern(Ty::Base(inner)))))
}

/// v0.86 (ADR 0112): type the `Duration.millis(n: Int) -> Duration` static
/// constructor — building a `Duration` from a runtime `Int` of milliseconds.
pub(crate) fn check_duration_static(
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    if method.name != "millis" {
        // The resolver owns the unknown-static diagnostic; don't double up.
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`Duration.millis` takes 1 argument, got {}", args.len()),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    check_arg(
        &args[0],
        tys.intern(Ty::Base(BaseType::Int)),
        "the `Duration.millis` argument",
        ctx,
    );
    Some(tys.intern(Ty::Base(BaseType::Duration)))
}

/// v0.90 (ADR 0114 D6): the `Instant.fromEpochMillis(n)` static constructor —
/// the way to build an `Instant` from a runtime `Int` (a wire/stored epoch
/// value); instants are otherwise minted only by `Clock.now()`. K3 (#2592):
/// `Instant.fromIso(s)` reads RFC 3339 text, `None` on anything else.
pub(crate) fn check_instant_static(
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // (param, return) keyed on the static name; `None` = unknown (the resolver
    // owns the unknown-static diagnostic; don't double up).
    let sig: Option<(Ty, Ty)> = match method.name.as_str() {
        "fromEpochMillis" => Some((Ty::Base(BaseType::Int), Ty::Base(BaseType::Instant))),
        "fromIso" => Some((
            Ty::Base(BaseType::String),
            Ty::Option(tys.intern(Ty::Base(BaseType::Instant))),
        )),
        _ => None,
    };
    let Some((param, ret)) = sig else {
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Instant.{}` takes 1 argument, got {}",
                method.name,
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    check_arg(
        &args[0],
        tys.intern(param),
        &format!("the `Instant.{}` argument", method.name),
        ctx,
    );
    Some(tys.intern(ret))
}

/// v0.110 (ADR 0142 D2): the `Bytes` static constructors — the only way to
/// build a `Bytes` (no source literal). `fromUtf8(s)` is total (the UTF-8
/// encoding of a string); `fromBase64(s)` is partial (`None` on invalid
/// base64); `empty()` is the zero value (the empty octet sequence).
/// #2016: `fromHex(s)` and `fromBase64Url(s)` are partial in the same way.
pub(crate) fn check_bytes_static(
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // (params, return) keyed on the static name; `None` = unknown (the
    // resolver owns the unknown-static diagnostic; don't double up).
    let sig: Option<(Vec<TyId>, Ty)> = match method.name.as_str() {
        "fromUtf8" => Some((
            vec![tys.intern(Ty::Base(BaseType::String))],
            Ty::Base(BaseType::Bytes),
        )),
        "fromBase64" => Some((
            vec![tys.intern(Ty::Base(BaseType::String))],
            Ty::Option(tys.intern(Ty::Base(BaseType::Bytes))),
        )),
        "fromHex" | "fromBase64Url" => Some((
            vec![tys.intern(Ty::Base(BaseType::String))],
            Ty::Option(tys.intern(Ty::Base(BaseType::Bytes))),
        )),
        "empty" => Some((vec![], Ty::Base(BaseType::Bytes))),
        _ => None,
    };
    let Some((params, ret)) = sig else {
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Bytes.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(params.iter()) {
        check_arg(a, *p, &format!("the `Bytes.{}` argument", method.name), ctx);
    }
    Some(tys.intern(ret))
}

/// #2341 (L4): the `RequestHeaders` static constructors, the test-side way to
/// build the headers an HTTP handler reads. `of(lines)` takes `"name: value"`
/// lines (a line without a colon is ignored); `empty()` has no headers.
pub(crate) fn check_request_headers_static(
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let params: Vec<TyId> = match method.name.as_str() {
        "of" => vec![tys.intern(Ty::List(tys.intern(Ty::Base(BaseType::String))))],
        "empty" => vec![],
        _ => {
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return None;
        }
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`RequestHeaders.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(params.iter()) {
        check_arg(
            a,
            *p,
            &format!("the `RequestHeaders.{}` argument", method.name),
            ctx,
        );
    }
    Some(tys.intern(Ty::RequestHeaders))
}

/// #2854: the `RequestQuery` static constructors, the test-side way to build
/// the query a raw-view handler reads. `of(pairs)` takes `"name=value"` pairs
/// (percent-encoded as on the wire); `empty()` has none.
pub(crate) fn check_request_query_static(
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let params: Vec<TyId> = match method.name.as_str() {
        "of" => vec![tys.intern(Ty::List(tys.intern(Ty::Base(BaseType::String))))],
        "empty" => vec![],
        _ => {
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return None;
        }
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`RequestQuery.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(params.iter()) {
        check_arg(
            a,
            *p,
            &format!("the `RequestQuery.{}` argument", method.name),
            ctx,
        );
    }
    Some(tys.intern(Ty::RequestQuery))
}

/// #3277: the `RequestCookies` static constructors, the test-side way to build
/// the cookies a raw-view handler reads. `of(pairs)` takes `"name=value"` pairs
/// as a browser sends them; `empty()` has none.
pub(crate) fn check_request_cookies_static(
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let params: Vec<TyId> = match method.name.as_str() {
        "of" => vec![tys.intern(Ty::List(tys.intern(Ty::Base(BaseType::String))))],
        "empty" => vec![],
        _ => {
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return None;
        }
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`RequestCookies.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(params.iter()) {
        check_arg(
            a,
            *p,
            &format!("the `RequestCookies.{}` argument", method.name),
            ctx,
        );
    }
    Some(tys.intern(Ty::RequestCookies))
}

/// #2380 (L5): `TokenClaims.of(lines)`, the test-side way to build the claims
/// an `Oidc` actor's handler reads: `"name: value"` lines, each a string claim.
pub(crate) fn check_token_claims_static(
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    if method.name != "of" {
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`TokenClaims.of` takes 1 argument, got {}", args.len()),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    let lines = tys.intern(Ty::List(tys.intern(Ty::Base(BaseType::String))));
    check_arg(&args[0], lines, "the `TokenClaims.of` argument", ctx);
    Some(tys.intern(Ty::TokenClaims))
}

/// v0.20b: type a built-in `Map[K, V]` kernel method.
pub(crate) fn check_map_kernel_method(
    method: &Ident,
    op: Option<MapOp>,
    args: &[Expr],
    key: TyId,
    val: TyId,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let arity = |n: usize, ctx: &mut Ctx| {
        if args.len() != n {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_arity",
                span,
                format!(
                    "`Map.{}` takes {n} argument{}, got {}",
                    method.name,
                    if n == 1 { "" } else { "s" },
                    args.len()
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return false;
        }
        true
    };
    if let Some(r) =
        op.and_then(|o| super::collections::check_map_more(method, o, args, key, val, span, ctx))
    {
        return r;
    }
    match op {
        Some(MapOp::Length) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(tys.intern(Ty::Base(BaseType::Int)))
        }
        Some(MapOp::Keys) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(tys.intern(Ty::List(key)))
        }
        // v0.149 (ADR 0173): the `keys` sibling — the values in key order.
        Some(MapOp::Values) => {
            if !arity(0, ctx) {
                return None;
            }
            Some(tys.intern(Ty::List(val)))
        }
        Some(MapOp::Get) => {
            if !arity(1, ctx) {
                return None;
            }
            check_arg(&args[0], key, "the `Map.get` key", ctx);
            Some(tys.intern(Ty::Option(val)))
        }
        Some(MapOp::Insert) => {
            if !arity(2, ctx) {
                return None;
            }
            check_arg(&args[0], key, "the `Map.insert` key", ctx);
            check_arg(&args[1], val, "the `Map.insert` value", ctx);
            Some(tys.intern(Ty::Map(key, val)))
        }
        Some(_) => unreachable!("the #3961 methods return before this match"),
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!(
                    "the built-in `Map[{}, {}]` type has no method `{}` — the kernel is {}",
                    key.display(tys),
                    val.display(tys),
                    method.name,
                    kernel_vocabulary(MAP_METHODS)
                ),
            ));
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            None
        }
    }
}

/// #2622: the `Decimal` kernel methods. `round(scale, mode)` and
/// `div(other, scale, mode)` take a `RoundingMode` that is read syntactically
/// (`RoundingMode.HalfEven`), never typed as an expression.
pub(crate) fn check_decimal_kernel_method(
    method: &Ident,
    op: Option<DecimalOp>,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let dec = Ty::Base(BaseType::Decimal);
    let int = Ty::Base(BaseType::Int);
    // (parameter types, with `None` marking a rounding-mode slot; return)
    let sig: Option<(Vec<Option<TyId>>, Ty)> = match op {
        Some(DecimalOp::Scale) => Some((vec![], int)),
        Some(DecimalOp::ToString) => Some((vec![], Ty::Base(BaseType::String))),
        Some(DecimalOp::Abs) => Some((vec![], dec)),
        Some(DecimalOp::ToInt) => Some((vec![], Ty::Option(tys.intern(int)))),
        Some(DecimalOp::ToFloat) => Some((vec![], Ty::Base(BaseType::Float))),
        Some(DecimalOp::Min | DecimalOp::Max) => Some((vec![Some(tys.intern(dec.clone()))], dec)),
        Some(DecimalOp::Round) => Some((vec![Some(tys.intern(int)), None], dec)),
        Some(DecimalOp::Div) => Some((
            vec![Some(tys.intern(dec.clone())), Some(tys.intern(int)), None],
            dec,
        )),
        None => None,
    };
    let Some((params, ret)) = sig else {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_not_found",
            method.span,
            format!(
                "the built-in `Decimal` type has no method `{}` — the kernel is `scale`, \
                 `toString`, `round`, `div`, `abs`, `min`, `max`, `toInt`, `toFloat`",
                method.name
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Decimal.{}` takes {} argument{}, got {}",
                method.name,
                params.len(),
                if params.len() == 1 { "" } else { "s" },
                args.len()
            ),
        ));
        for (a, p) in args.iter().zip(
            params
                .iter()
                .chain(std::iter::repeat(&Some(tys.intern(Ty::Unit)))),
        ) {
            if p.is_none() && bynk_syntax::ast::rounding_mode(a).is_some() {
                continue;
            }
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    for (a, p) in args.iter().zip(&params) {
        match p {
            Some(p) => check_arg(
                a,
                *p,
                &format!("the `Decimal.{}` argument", method.name),
                ctx,
            ),
            None => {
                if bynk_syntax::ast::rounding_mode(a).is_none() {
                    ctx.errors.push(
                        CompileError::new(
                            "bynk.types.unknown_rounding_mode",
                            a.span,
                            format!(
                                "`Decimal.{}` needs a rounding mode written `RoundingMode.<mode>`",
                                method.name
                            ),
                        )
                        .with_note(format!(
                            "the modes are {}",
                            bynk_syntax::ast::RoundingMode::ALL
                                .iter()
                                .map(|m| format!("`{}`", m.name()))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )),
                    );
                }
            }
        }
    }
    Some(tys.intern(ret))
}

/// #2622: the `Decimal` statics. `parse(s)` reads the canonical decimal text
/// (`"1.20"`, `"-0.5"`; no exponent, no leading `+`) and is `None` on anything
/// else; `fromInt(n)` is exact at scale 0.
pub(crate) fn check_decimal_static(
    method: &Ident,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let sig: Option<(Ty, Ty)> = match method.name.as_str() {
        "parse" => Some((
            Ty::Base(BaseType::String),
            Ty::Option(tys.intern(Ty::Base(BaseType::Decimal))),
        )),
        "fromInt" => Some((Ty::Base(BaseType::Int), Ty::Base(BaseType::Decimal))),
        _ => None,
    };
    let Some((param, ret)) = sig else {
        // The resolver owns the unknown-static diagnostic; don't double up.
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    };
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!(
                "`Decimal.{}` takes 1 argument, got {}",
                method.name,
                args.len()
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    check_arg(
        &args[0],
        tys.intern(param),
        &format!("the `Decimal.{}` argument", method.name),
        ctx,
    );
    Some(tys.intern(ret))
}

/// #3955: `xs.sortWith((a, b) => a.compare(b))`. The comparator returns an
/// `Ordering`; the sort is stable, like `sortBy`.
fn check_sort_with(args: &[Expr], elem: TyId, span: Span, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            span,
            format!("`List.sortWith` takes 1 argument, got {}", args.len()),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }
    let Some(ordering) = super::ordering::ordering_ty(ctx) else {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.method_not_found",
                span,
                "`List.sortWith` needs the `Ordering` of `bynk.ordering`, which is not in scope here",
            )
            .with_note(
                "a type of your own named `Ordering` hides it; rename yours to use the `Ordering` of `bynk.ordering`",
            ),
        );
        let _ = type_of(&args[0], None, ctx);
        return None;
    };
    let want = tys.intern(Ty::Fn {
        params: vec![elem, elem],
        ret: ordering,
    });
    let actual = type_of(&args[0], Some(want), ctx)?;
    if !compatible(actual, want, tys) {
        ctx.errors.push(CompileError::new(
            "bynk.types.argument_mismatch",
            args[0].span,
            format!(
                "the `List.sortWith` comparator has type `{}`, but `{}` is required",
                actual.display(tys),
                want.display(tys)
            ),
        ));
    }
    Some(tys.intern(Ty::List(elem)))
}

#[cfg(test)]
mod tests {
    use crate::testkit::analyse;

    /// Each kernel call is bound by an unannotated `let`, so its type is
    /// whatever the kernel's own dispatch decided, not something a declared
    /// type pushed onto it.
    const PROBE: &str = "commons demo\n\n\
fn probe(s: String, n: Int, xs: List[Int], m: Map[String, Int], o: Option[Int], r: Result[Int, String]) -> Int {
  let a = s.length()
  let b = s.split(\",\")
  let c = s.indexOf(\"x\")
  let d = xs.get(0)
  let e = xs.fold(0, (acc, x) => acc + x)
  let f = xs.prepend(1)
  let f2 = xs.append(4)
  let f3 = xs.concat([5, 6])
  let g = m.keys()
  let h = m.get(\"k\")
  let i = m.insert(\"k\", 1)
  let j = o.map((x) => x.toString())
  let k = o.okOr(\"none\")
  let l = r.mapErr((err) => err.length())
  let p = n.clamp(0, 10)
  let q = n.toFloat()
  0
}
";

    #[test]
    fn each_kernel_method_has_its_registered_result_type() {
        let a = analyse(&[("demo.bynk", PROBE)]);
        let cases = [
            ("s.length()", "Int"),
            ("s.split(\",\")", "List[String]"),
            ("s.indexOf(\"x\")", "Option[Int]"),
            ("xs.get(0)", "Option[Int]"),
            ("xs.fold(0, (acc, x) => acc + x)", "Int"),
            ("xs.prepend(1)", "List[Int]"),
            ("xs.append(4)", "List[Int]"),
            ("xs.concat([5, 6])", "List[Int]"),
            ("m.keys()", "List[String]"),
            ("m.get(\"k\")", "Option[Int]"),
            ("m.insert(\"k\", 1)", "Map[String, Int]"),
            ("o.map((x) => x.toString())", "Option[String]"),
            ("o.okOr(\"none\")", "Result[Int, String]"),
            ("r.mapErr((err) => err.length())", "Result[Int, Int]"),
            ("n.clamp(0, 10)", "Int"),
            ("n.toFloat()", "Float"),
        ];
        for (expr, want) in cases {
            assert_eq!(a.type_at("demo.bynk", expr), want, "type of `{expr}`");
        }
    }

    fn reports(body: &str, category: &str) {
        analyse(&[("demo.bynk", &format!("commons demo\n\n{body}"))]).assert_reports(category);
    }

    #[test]
    fn an_unknown_kernel_method_is_not_found() {
        reports(
            "fn f(s: String) -> Int { s.nope() }\n",
            "bynk.types.method_not_found",
        );
    }

    #[test]
    fn a_kernel_method_with_the_wrong_argument_count_is_an_arity_error() {
        reports(
            "fn f(s: String) -> String { s.trim(1) }\n",
            "bynk.types.method_arity",
        );
    }

    #[test]
    fn a_kernel_method_argument_of_the_wrong_type_is_a_mismatch() {
        reports(
            "fn f(s: String) -> Bool { s.contains(1) }\n",
            "bynk.types.type_mismatch",
        );
    }

    /// #1889: `append` checks its item against the receiver's element type.
    #[test]
    fn appending_an_item_of_the_wrong_type_is_a_mismatch() {
        reports(
            "fn f(xs: List[Int]) -> List[Int] { xs.append(\"s\") }\n",
            "bynk.types.type_mismatch",
        );
    }

    /// #1889: `concat` joins lists of one element type only.
    #[test]
    fn concatenating_a_list_of_another_element_type_is_a_mismatch() {
        reports(
            "fn f(xs: List[Int], ys: List[String]) -> List[Int] { xs.concat(ys) }\n",
            "bynk.types.type_mismatch",
        );
    }

    /// #1889: an empty receiver or argument takes its element type from the
    /// context, so a fold can start from `[]` and build in order.
    #[test]
    fn append_and_concat_infer_through_empty_lists() {
        let a = analyse(&[(
            "demo.bynk",
            "commons demo\n\n\
fn f(xs: List[Int]) -> List[Int] {
  let a: List[Int] = [].append(1)
  let b: List[Int] = [].concat([2])
  let c = xs.concat([])
  let d = xs.fold(a, (acc, x) => acc.append(x))
  let e = xs.fold(b, (acc, x) => acc.concat([x]))
  c.concat(d).concat(e)
}
",
        )]);
        a.assert_clean();
        assert_eq!(a.type_at("demo.bynk", "xs.concat([])"), "List[Int]");
    }

    /// #1889: inside a fold, the accumulator's element type fixes what
    /// `append` accepts, so appending a `String` to a `List[Int]` is caught.
    #[test]
    fn a_wrong_typed_append_inside_a_fold_is_a_mismatch() {
        reports(
            "fn f(xs: List[Int]) -> List[Int] { xs.fold([0], (acc, x) => acc.append(x.toString())) }\n",
            "bynk.types.type_mismatch",
        );
    }

    #[test]
    fn an_and_then_step_that_does_not_return_an_option_is_rejected() {
        reports(
            "fn f(o: Option[Int]) -> Option[Int] { o.andThen((x) => x) }\n",
            "bynk.types.combinator_return_mismatch",
        );
    }

    #[test]
    fn a_result_and_then_step_that_does_not_return_a_result_is_rejected() {
        reports(
            "fn f(r: Result[Int, String]) -> Result[Int, String] { r.andThen((x) => x) }\n",
            "bynk.types.combinator_return_mismatch",
        );
    }

    /// #5145: a lambda typed again against the declared type leaves nothing of its first pass:
    /// every inferred-type hint is recorded once.
    #[test]
    fn a_lambda_retyped_against_the_hint_records_each_hint_once() {
        let a = analyse(&[(
            "demo.bynk",
            "commons demo\n\nfn f(xs: List[Int]) -> List[Result[Int, String]] {\n  xs.map((x) => {\n    let n = x + 1\n    Ok(n)\n  })\n}\n",
        )]);
        a.assert_clean();
        let hints: Vec<_> = a.analysis.hints.values().flatten().collect();
        assert!(!hints.is_empty(), "the lambda's bindings have type hints");
        let mut seen = std::collections::HashSet::new();
        for h in &hints {
            assert!(
                seen.insert((h.span.start, h.span.end, h.label.clone())),
                "the hint `{}` is recorded twice",
                h.label
            );
        }
    }

    /// #5145: a warning in the lambda neither starts the retry nor spoils it, and is reported once.
    #[test]
    fn a_warning_in_a_retried_lambda_does_not_discard_the_hint() {
        let a = analyse(&[(
            "demo.bynk",
            "commons demo\n\nfn f(xs: List[Int]) -> List[Result[Int, String]] {\n  xs.map((x) => {\n    let n = match x {\n      _ as w => w\n    }\n    Ok(n)\n  })\n}\n",
        )]);
        assert!(
            a.error_categories().is_empty(),
            "{:?}",
            a.error_categories()
        );
        let warned = a
            .categories()
            .iter()
            .filter(|c| **c == "bynk.match.as_on_wildcard")
            .count();
        assert_eq!(
            warned,
            1,
            "the warning is reported once: {:?}",
            a.categories()
        );
    }

    /// #4991: what hover and the inlay hints read, the recorded type of an expression, is the
    /// propagated one: the `None` and the `Ok` in a hinted lambda, and a refined literal.
    #[test]
    fn the_recorded_types_in_a_hinted_lambda_are_the_propagated_ones() {
        let a = analyse(&[(
            "demo.bynk",
            "commons demo\n\ntype Pos = Int where Positive\n\nfn a(xs: List[Int]) -> List[Option[Int]] {\n  xs.map((x) => None)\n}\n\nfn b(xs: List[Int]) -> List[Result[Int, String]] {\n  xs.map((x) => Ok(x))\n}\n\nfn c(xs: List[Int]) -> List[Pos] {\n  xs.map((x) => 5)\n}\n",
        )]);
        a.assert_clean();
        assert_eq!(a.type_at("demo.bynk", "None"), "Option[Int]");
        assert_eq!(a.type_at("demo.bynk", "Ok(x)"), "Result[Int, String]");
        assert_eq!(a.type_at("demo.bynk", "5"), "Pos");
    }

    /// #5158: `List.range(start, end)` is a `List[Int]`, and its bounds are `Int`.
    #[test]
    fn list_range_is_a_list_of_int_and_takes_two_ints() {
        let a = analyse(&[(
            "demo.bynk",
            "commons demo\n\nfn r() -> List[Int] {\n  List.range(0, 3)\n}\n",
        )]);
        a.assert_clean();
        assert_eq!(a.type_at("demo.bynk", "List.range(0, 3)"), "List[Int]");
        let a = analyse(&[(
            "demo.bynk",
            "commons demo\n\nfn r() -> List[Int] {\n  List.range(1)\n}\n",
        )]);
        a.assert_reports("bynk.types.method_arity");
        let a = analyse(&[(
            "demo.bynk",
            "commons demo\n\nfn r() -> List[Int] {\n  List.range(1.5, 3)\n}\n",
        )]);
        a.assert_reports("bynk.types.type_mismatch");
    }
}
