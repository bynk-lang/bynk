//! Expression and pattern checking.
//!
//! Split out of `checker.rs` (v0.29.10) verbatim; the parent module
//! re-exports these via `use expressions::*`.

use super::pattern_literals::{is_float_literal, skips_duplicate_check};
use super::usefulness::{Coverage, FUTURE_VARIANT_CLOSE, FUTURE_VARIANT_OPEN};
use super::*;

/// #3918: whether `ty` is a `Stream[SseEvent]`, the `bynk` record a `Streaming` body may carry
/// beside `Stream[String]`. The element is found by name and by its first-party declaration, so a
/// user type of the same name is not mistaken for it.
fn is_sse_event_stream(ty: TyId, ctx: &Ctx) -> bool {
    let Ty::Stream(elem) = &*ctx.tys.get(ty) else {
        return false;
    };
    let Ty::Named { name, .. } = &*ctx.tys.get(*elem) else {
        return false;
    };
    name == "SseEvent"
        && ctx.input.types.get("SseEvent").is_some_and(|d| {
            crate::context_checks::is_std_bynk_type("SseEvent", &ctx.input.types, d)
        })
}

/// #3918: whether a `Streaming` body is a `Stream[String]` or a `Stream[SseEvent]`.
fn is_streaming_body(arg_ty: TyId, string_stream: TyId, tys: &Types, ctx: &Ctx) -> bool {
    compatible(arg_ty, string_stream, tys) || is_sse_event_stream(arg_ty, ctx)
}

/// v0.26 (ADR 0054): the deletion span for `given` entry `i`, list-aware so
/// the result never double-commas, leading-commas, or leaves `given ,`:
/// an entry with a successor deletes through the successor's start
/// (`C1, `); a final entry deletes from its predecessor's end (`, C2`); the
/// only entry deletes from the return type's end — the `given` keyword goes
/// with it (no dangling `given`).
pub(crate) fn given_removal_span(
    entries: &[(String, Span)],
    i: usize,
    return_ty_span: Span,
) -> Span {
    if entries.len() == 1 {
        Span::new(return_ty_span.end, entries[0].1.end)
    } else if i + 1 < entries.len() {
        Span::new(entries[i].1.start, entries[i + 1].1.start)
    } else {
        Span::new(entries[i - 1].1.end, entries[i].1.end)
    }
}

/// v0.26 (ADR 0054): the insertion edit that adds `name` to the `given`
/// clause — `, name` after the last entry, or ` given name` synthesised at
/// the anchor (the handler's return type) when the clause is absent. `None`
/// when there is no clause and no sound anchor (provider bodies — their
/// clause lives on the `provides` line, not at the op's return type).
pub(crate) fn given_insertion_edit(
    entries: &[(String, Span)],
    anchor: Option<Span>,
    name: &str,
) -> Option<(Span, String)> {
    if let Some((_, last)) = entries.last() {
        Some((Span::new(last.end, last.end), format!(", {name}")))
    } else {
        anchor.map(|a| (Span::new(a.end, a.end), format!(" given {name}")))
    }
}

// -- type-declaration validation --

/// [`check_ident`] for the identifier expression `expr_id`: a generic function
/// with `Ord` bounds used as a value is instantiated at the reference, and the
/// comparator witnesses it resolved are recorded on the expression.
pub(crate) fn check_ident_at(
    expr_id: ExprId,
    id: &Ident,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let ty = check_ident(expr_id, id, expected, ctx);
    if let Some(witnesses) = ctx.last_witness.take()
        && let Some(decl) = ctx.input.fns.get(&id.name)
    {
        let decl = Arc::clone(decl);
        require_callee_given(id, &decl, None, ctx);
        let decl = &decl;
        ctx.callees
            .insert(expr_id, Callee::FnValue(Arc::clone(decl), witnesses));
    } else if ty.is_some()
        && ctx.lookup(id.name.as_str()).is_none()
        && !ctx.input.assets.contains_key(&id.name)
        && !ctx.input.embeds.contains_key(&id.name)
        && !ctx.input.consts.contains_key(&id.name)
        && let Some(decl) = ctx.input.fns.get(&id.name)
    {
        // #2868: naming a `given` function carries its capabilities along.
        let decl = Arc::clone(decl);
        require_callee_given(id, &decl, None, ctx);
        let decl = &decl;
        // #2719: every function named as a value is recorded (with no
        // witnesses when it has no `Ord` bound), so the needs-context analysis
        // sees an edge from the naming body to the function.
        ctx.callees
            .insert(expr_id, Callee::FnValue(Arc::clone(decl), Vec::new()));
    }
    ty
}

/// Constrained generics slice 1 (DECISION E): a generic function with `Ord`
/// bounds named where a function type is expected is instantiated at the
/// reference. Its type arguments come from unifying its parameter types with the
/// expected function's; any left unresolved is
/// `bynk.generics.ambiguous_instantiation`. The returned function type is the
/// instantiation, and `ctx.last_witness` carries the comparator witnesses.
fn instantiate_bounded_value(
    id: &Ident,
    fn_decl: &FnDecl,
    expected: TyId,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let vars: HashSet<String> = fn_decl
        .type_params
        .iter()
        .map(|tp| tp.name.name.clone())
        .collect();
    let Ty::Fn {
        params: want_params,
        ret: want_ret,
    } = (*tys.get(expected)).clone()
    else {
        return None;
    };
    let patterns: Option<Vec<TyId>> = fn_decl
        .params
        .iter()
        .map(|p| resolve_type_ref_in(&p.type_ref, &ctx.input.types, &vars, tys))
        .collect();
    let patterns = patterns?;
    let ret_pattern = resolve_type_ref_in(&fn_decl.return_type, &ctx.input.types, &vars, tys)?;
    let mut subst: HashMap<String, TyId> = HashMap::new();
    if patterns.len() == want_params.len() {
        for (pat, want) in patterns.iter().zip(&want_params) {
            if !contains_var(*want, tys) {
                unify(*pat, *want, &mut subst, tys);
            }
        }
        if !contains_var(want_ret, tys) {
            unify(ret_pattern, want_ret, &mut subst, tys);
        }
    }
    if let Some(unresolved) = fn_decl
        .type_params
        .iter()
        .find(|tp| !subst.contains_key(&tp.name.name))
    {
        ctx.errors.push(
            CompileError::new(
                "bynk.generics.ambiguous_instantiation",
                id.span,
                format!(
                    "cannot determine type parameter `{}` of `{}` from where it is used",
                    unresolved.name.name, id.name
                ),
            )
            .with_note(format!(
                "annotate the expected function type, or wrap it in a lambda: `(x) => {}(x)`",
                id.name
            )),
        );
        return None;
    }
    let witnesses = super::codable::check_declared_witness_args(
        &id.name,
        id.span,
        &super::codable::witness_list(fn_decl, &ctx.input.types),
        &subst,
        ctx,
    )?;
    let key_names = super::keying::key_params(fn_decl, &ctx.input.types);
    if !super::keying::check_declared_key_args(&id.name, id.span, &key_names, &subst, ctx) {
        return None;
    }
    ctx.last_witness = Some(witnesses);
    let params: Vec<TyId> = patterns
        .iter()
        .map(|p| substitute(*p, &subst, tys))
        .collect();
    let ret = substitute(ret_pattern, &subst, tys);
    Some(tys.intern(Ty::Fn { params, ret }))
}

/// `expr_id` is the identifier expression's, so a name resolving to a
/// constant can be recorded as `Callee::Const` for the lowering (#2617).
pub(crate) fn check_ident(
    expr_id: ExprId,
    id: &Ident,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // #5297: an argument the call record leaves out, named in a `with` predicate. It is bound in the
    // predicate's own frame, so it shadows an outer name of the same spelling (a case's `let`, a
    // constant, a function); reading it is refused, because nothing holds its value.
    if let Some(ty) = ctx.unrecorded_arg(id.name.as_str()) {
        let article = if ty.starts_with(['A', 'E', 'I', 'O', 'U']) {
            "an"
        } else {
            "a"
        };
        ctx.errors.push(
            CompileError::new(
                "bynk.observe.unrecorded_argument",
                id.span,
                format!(
                    "`{}` is {article} `{ty}`, which a call record does not hold: a `with` predicate cannot read it",
                    id.name
                ),
            )
            .with_note(
                "a `Secret` or an `Authorization` an operation takes is not recorded, so a case can neither \
                 observe it with `with` nor read it from `trace`; compare the arguments that are recorded",
            ),
        );
        return None;
    }
    if let Some(ty) = ctx.lookup(id.name.as_str()) {
        // #1663: a name bound to the error type (a pattern that failed to
        // check) was already reported; typing its use as unknown (`None`)
        // lets every enclosing check absorb it instead of reporting again.
        if matches!(&*tys.get(ty), Ty::Error) {
            return None;
        }
        // #4980: a bare read of an agent `Cell` field.
        ctx.record_store_use(id);
        return Some(ty);
    }
    // #1883, slice 1a: an `asset` name is a value of type `Asset`. Locals
    // shadow it (checked above), as they shadow a function; an asset never
    // shares a name with a function or type in scope (`bynk.resolve.
    // name_conflict` at declaration).
    if ctx.input.assets.contains_key(&id.name) {
        // #1883: a use edge to the declaration, recorded here because this
        // one site sees both fn and handler bodies.
        ctx.refs.record(id.span, SymbolKind::Asset, &id.name);
        return Some(tys.intern(Ty::Asset));
    }
    // #2387, slice 1: an `embed` name is a `String`. Locals shadow it
    // (checked above); like an asset it never shares a name with a function or
    // type in scope (`bynk.resolve.name_conflict` at declaration).
    if ctx.input.embeds.contains_key(&id.name) {
        // #3927: a template's name is `Html`, or is used through `fill`.
        if let Some(ty) = super::template_calls::check_template_ident(id, ctx) {
            return ty;
        }
        // #2387: a use edge to the declaration, as for an asset.
        ctx.refs.record(id.span, SymbolKind::Embed, &id.name);
        return Some(tys.intern(Ty::Base(BaseType::String)));
    }
    // #2617: a `const` name is a value of its annotated type, resolved here.
    // Locals shadow it (checked above); it never shares a name with a
    // function, type or variant in scope (`bynk.resolve.name_conflict`).
    if let Some(c) = ctx.input.consts.get(&id.name) {
        ctx.refs.record(id.span, SymbolKind::Const, &id.name);
        // The lowering emits it as a call to the constant's function.
        // #3108: a D1 call's SQL argument was recorded first (`check_sql_argument`);
        // keep that site rather than let this entry replace it.
        let d1_site = match ctx.callees.get(&expr_id) {
            Some(Callee::D1Sql(site)) => Some(Box::new(site.clone())),
            // Typed again (a re-check of the same argument): keep what it carried.
            Some(Callee::Const(_, site)) => site.clone(),
            _ => None,
        };
        ctx.callees
            .insert(expr_id, Callee::Const(id.name.clone(), d1_site));
        let ty = resolve_type_ref(&c.ty, &ctx.input.types, tys);
        // A unit's table holds every type its constants' annotations reach
        // (`project_model::used_const_seeds`), and an annotation that does
        // not resolve in its own unit is the resolver's to report. A suite's
        // view is closed over its imported functions and types only, so a
        // constant whose type it lacks is reported here rather than typed as
        // unknown.
        if ty.is_none() && (ctx.in_test_body || ctx.test_values) {
            ctx.errors.push(
                CompileError::new(
                    "bynk.resolve.unknown_type",
                    id.span,
                    format!(
                        "the type of constant `{}`, `{}`, is not in scope here",
                        id.name,
                        crate::context_checks::type_ref_to_display(&c.ty)
                    ),
                )
                .with_note("`uses` the commons that declares the type to name the constant here"),
            );
        }
        return ty;
    }
    // v0.20a: a named function referenced as a *value* where a function type
    // is expected (the contextual relaxation of `bynk.resolve.fn_without_call`,
    // relocated here from the resolver). A Var-bearing expected (generic
    // instantiation, pass 1) counts as a function-type expectation.
    if let Some(fn_decl) = ctx.input.fns.get(&id.name).cloned() {
        let fn_expected = expected.is_some_and(|e| matches!(&*tys.get(e), Ty::Fn { .. }));
        if fn_expected {
            ctx.refs.record(id.span, SymbolKind::Fn, &id.name);
            // S3 (#1963): a function passed as a value is a use too.
            super::calls::refuse_experimental_import(id, ctx);
            if !fn_decl.type_params.is_empty()
                && !super::codable::witness_list(&fn_decl, &ctx.input.types).is_empty()
                && let Some(e) = expected
            {
                return instantiate_bounded_value(id, &fn_decl, e, ctx);
            }
            if !fn_decl.type_params.is_empty() {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.generics.uninferable_type_arg",
                        id.span,
                        format!(
                            "generic function `{}` cannot be passed as a value — its type parameters cannot be instantiated here",
                            id.name
                        ),
                    )
                    .with_note("wrap it in a lambda, or call it directly"),
                );
                return None;
            }
            let params: Option<Vec<TyId>> = fn_decl
                .params
                .iter()
                .map(|p| resolve_type_ref(&p.type_ref, &ctx.input.types, tys))
                .collect();
            let ret = resolve_type_ref(&fn_decl.return_type, &ctx.input.types, tys)?;
            return Some(tys.intern(Ty::Fn {
                params: params?,
                ret,
            }));
        }
        // Bare reference outside a function-typed position: the original
        // rule, with the checker's type knowledge behind it.
        ctx.errors.push(
            CompileError::new(
                "bynk.resolve.fn_without_call",
                id.span,
                format!(
                    "`{}` is a function — call it (`{}(…)`), or pass it where a function type is expected",
                    id.name, id.name
                ),
            )
            .with_note(
                "a bare function reference is only a value in a function-typed position",
            ),
        );
        return None;
    }
    // Bare variant of a unique-owner sum type (nullary variants).
    let owners: Vec<&std::sync::Arc<TypeDecl>> = crate::resolver::bare_variant_owners(
        &id.name,
        &ctx.input.types,
        &ctx.input.unselected_types,
    );
    // #3344: several sums in scope share the name; the expected type picks one.
    let left_out = left_out_variant_owner(
        &id.name,
        &ctx.input.types,
        &ctx.input.unselected_types,
        expected,
        ctx.tys,
    );
    if let Some(owner) = left_out
        .or_else(|| variant_owner(&owners, expected, ctx.tys))
        .map(|o| o.as_ref())
        && let TypeBody::Sum(s) = &owner.body
        && let Some(variant) = s.variants.iter().find(|v| v.name.name == id.name)
    {
        if !variant.payload.is_empty() {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.variant_missing_payload",
                    id.span,
                    format!(
                        "variant `{}` of `{}` has a payload — call it with arguments: `{}(...)`",
                        id.name, owner.name.name, id.name
                    ),
                )
                .with_label(variant.span, "variant declared here"),
            );
            return None;
        }
        return nullary_variant_ty(owner, id.name.as_str(), id.span, expected, ctx);
    }
    // Nothing owns the name. The resolver's reference walk reports these in
    // `fn`/method bodies, but handler/service/agent bodies and test bodies
    // never pass through that walk — the checker is their only backstop, and
    // a silent `None` here admitted any unknown name and emitted it verbatim.
    // Mirror the resolver's ladder.
    //
    // #1708: test bodies were exempt, because a loosely typed service-call
    // result (`let r <- svc.call(…)`, v0.25) left `r` unbound and its uses
    // misfired as unknown. Since #1663 such a binding is bound error-typed and
    // its uses absorb, so the exemption only hid real unknown names — which
    // then reached test-module emission as `Ty::Error` and panicked.
    if owners.len() > 1 {
        ctx.errors
            .push(ambiguous_variant_error(&id.name, id.span, &owners, false));
        return None;
    }
    // #1925: the local declaration of another kind (a type, event, service,
    // agent or provider) is no value here, and it hides the import.
    if let Some(err) = ctx.input.shadowed_import_error(&id.name, id.span) {
        ctx.errors.push(err);
        return None;
    }
    if ctx.input.types.contains_key(&id.name) {
        ctx.errors.push(
            CompileError::new(
                "bynk.resolve.type_in_expr",
                id.span,
                format!("`{}` is a type, not a value", id.name),
            )
            .with_note(
                "types cannot appear in expression position; \
                 use `TypeName.of(value)` or `TypeName { ... }` to construct values",
            ),
        );
        return None;
    }
    let mut err = CompileError::new(
        "bynk.resolve.unknown_name",
        id.span,
        format!("unknown name `{}`", id.name),
    )
    .with_note(crate::resolver::unknown_name_note(&id.name));
    // #4996: an agent's `key` is no bare name in its handlers; it is read as `self.<key>`.
    if let Some(agent) = ctx
        .store_names
        .as_ref()
        .and_then(|n| ctx.input.agents.get(&n.agent))
        && agent.key_name.name == id.name
    {
        err = err.with_note(format!(
            "`{0}` is this agent's `key`: read it as `self.{0}`",
            id.name
        ));
    }
    // #4306: a capability is called from a body that is given it. A pure position (a
    // transition, a `migrate` step, an invariant, a contract) has none in scope, whether the
    // capability is declared here or consumed from another unit.
    if ctx
        .input
        .commons
        .items
        .iter()
        .any(|i| matches!(i, CommonsItem::Capability(c) if c.name.name == id.name))
        || ctx
            .input
            .cross_context
            .flattened_caps
            .contains_key(&id.name)
    {
        err = err.with_note(format!(
            "`{}` is a capability: only a handler or function body that is `given` it can call it, and this position is pure",
            id.name
        ));
    }
    // #3959: a commons function's capability parameter is never a value either.
    if ctx.input.is_commons
        && ctx.caps.capabilities.contains_key(&id.name)
        && !ctx
            .input
            .cross_context
            .flattened_caps
            .contains_key(&id.name)
    {
        err = err.with_note(format!(
            "`{0}` is a capability parameter of this function: it names a capability, never a value; call its operations (`{0}.get(…)`), or bind a callee's parameter to it (`given Store = {0}`)",
            id.name
        ));
    }
    ctx.errors.push(err);
    None
}

/// v0.9.4 Part B (slice 1): `Val[T]` / `Val[T](literal)` for refined types,
/// valid only in test bodies. Sum/record/opaque types are not yet supported.
pub(crate) fn check_val(
    type_ref: &TypeRef,
    args: &[Expr],
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    if !ctx.in_test_body && !ctx.test_values {
        ctx.errors.push(
            CompileError::new(
                "bynk.val.outside_test",
                span,
                "`Val[T]` is only valid inside a test case body",
            )
            .with_note(
                "fabricated values are test-time construction; use them only inside `case \"...\" { ... }` blocks",
            ),
        );
    }
    let ty = match resolve_type_ref(type_ref, &ctx.input.types, tys) {
        Some(t) => {
            // v0.25: `Val[T]` names the type.
            record_type_refs(type_ref, &ctx.input.types, &HashSet::new(), ctx.refs);
            t
        }
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.val.unknown_type",
                span,
                "`Val[T]` refers to a type that does not resolve",
            ));
            return None;
        }
    };
    // v0.157 (ADR 0183): fabricating a value of a generic type would need
    // per-instantiation field generation, which this increment does not wire.
    // Keyed off the *declaration* (not the resolved `args`), so a bare
    // `Val[Wrapper]` on a generic type is caught as well as `Val[Wrapper[T]]`
    // — the resolver does not walk a `Val` type ref, so it never fires its own
    // arity check for the bare form.
    if let Ty::Named { name, .. } = &*tys.get(ty)
        && let Some(decl) = ctx.input.types.get(name)
        && !decl.type_params.is_empty()
    {
        // #3379: only a record or a sum may be generic, and each is built its
        // own way, so the note names the one that applies.
        let note = if matches!(decl.body, TypeBody::Sum(_)) {
            "construct the value explicitly with one of its variants instead"
        } else {
            "construct the value explicitly with a record literal instead"
        };
        ctx.errors.push(
            CompileError::new(
                "bynk.val.generic_type",
                span,
                format!("`Val[{name}[…]]` cannot fabricate a value of a generic type"),
            )
            .with_note(note),
        );
        return None;
    }
    match &*tys.get(ty) {
        // Refined and opaque-refined types (#5223): bare (generate a default, honouring the
        // refinement and its `@example`) or a single literal pin checked against the refinement.
        Ty::Named {
            name,
            kind: NamedKind::Refined(base) | NamedKind::Opaque(base),
            ..
        } => {
            let name = name.clone();
            let base = *base;
            // Unreachable `None`: the type already resolved above.
            let decl = ctx.input.types.get(&name)?.clone();
            let refinement = type_decl_refinement(&decl);
            match args {
                [] => {
                    if refinement.is_some_and(refinement_needs_pin_without_example) {
                        ctx.errors.push(
                            CompileError::new(
                                "bynk.val.needs_pin",
                                span,
                                format!(
                                    "bare `Val[{name}]` cannot generate a value for a `Matches` refinement"
                                ),
                            )
                            .with_note("provide an explicit value, e.g. `Val[T](\"...\")`"),
                        );
                    }
                }
                [arg] => {
                    type_of(arg, Some(tys.intern(Ty::Base(base))), ctx);
                    match const_literal(arg) {
                        Some(lit) if literal_matches_base(&lit, base) => {
                            if let Some(r) = refinement
                                && let Some(failed) = first_failed_predicate(r, &lit)
                            {
                                ctx.errors.push(CompileError::new(
                                    "bynk.val.literal_violates",
                                    arg.span,
                                    format!(
                                        "literal {} does not satisfy `{}` required by type `{}`",
                                        lit.display(),
                                        failed.name(),
                                        name
                                    ),
                                ));
                            }
                        }
                        _ => {
                            ctx.errors.push(CompileError::new(
                                "bynk.val.pin_not_literal",
                                arg.span,
                                format!(
                                    "`Val[{name}](...)` requires a literal `{}` value",
                                    base.name()
                                ),
                            ));
                        }
                    }
                }
                _ => {
                    ctx.errors.push(CompileError::new(
                        "bynk.val.arity",
                        span,
                        format!(
                            "`Val[{name}]` takes at most one pin argument, but {} given",
                            crate::arity_text::count_given(args.len())
                        ),
                    ));
                }
            }
        }
        // v0.9.4 slice 2: sum / record — bare generation only. Pins for
        // these kinds (variant pins, record overrides) are a later increment.
        Ty::Named {
            name,
            kind: NamedKind::Sum | NamedKind::Record,
            ..
        } => {
            let name = name.clone();
            if !args.is_empty() {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.val.pin_unsupported",
                        span,
                        format!(
                            "pinned `Val[{name}](...)` is not yet supported for this kind of type — use bare `Val[{name}]`"
                        ),
                    )
                    .with_note("literal pins are currently supported for refined and opaque types only"),
                );
            } else if !can_mock_bare(ty, &ctx.input.types, MOCK_DEPTH, tys) {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.val.needs_pin",
                        span,
                        match mock_pin_reason(ty, &ctx.input.types, MOCK_DEPTH, tys) {
                            Some(why) => format!("bare `Val[{name}]` cannot generate a value: {why}"),
                            None => format!(
                                "bare `Val[{name}]` cannot generate a value: it is recursively unbounded"
                            ),
                        },
                    )
                    .with_note("provide an explicit value in the test instead"),
                );
            }
        }
        // #4120: bare `Val` of a collection or an option is the empty one.
        Ty::List(_) | Ty::Set(_) | Ty::Map(..) | Ty::Option(_) => {
            if !is_value_type(ty, tys) {
                ctx.errors.push(CompileError::new(
                    "bynk.val.unsupported_kind",
                    span,
                    format!("`Val` is not a value type: `{}`", ty.display(tys)),
                ));
            } else if !args.is_empty() {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.val.pin_unsupported",
                        span,
                        format!(
                            "pinned `Val[{}](...)` is not supported for a collection or an option — use bare `Val`",
                            ty.display(tys)
                        ),
                    )
                    .with_note("a bare `Val` of one is the empty collection, or `None`"),
                );
            }
        }
        _ => {
            ctx.errors.push(CompileError::new(
                "bynk.val.unsupported_kind",
                span,
                format!("`Val` is not a value type: `{}`", ty.display(tys)),
            ));
        }
    }
    Some(ty)
}

/// v0.9.4 slice 2 recursion depth cap for bare `Val` generation — guards
/// against recursively-unbounded types (a sum whose first variant re-enters the
/// type). Beyond it, bare generation is refused.
const MOCK_DEPTH: u32 = 12;

/// Whether a bare `Val[T]` can generate a value for `ty`: refined types must
/// not carry a `Matches` predicate (no default), and sums/records must have
/// every (first-variant / field) component recursively mockable within the
/// depth cap.
fn can_mock_bare(
    ty: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    depth: u32,
    tys: &Types,
) -> bool {
    if depth == 0 {
        return false;
    }
    match &*tys.get(ty) {
        Ty::Base(_) => true,
        Ty::Named { name, .. } => {
            let Some(decl) = types.get(name.as_str()) else {
                return false;
            };
            match &decl.body {
                TypeBody::Refined { refinement, .. } => !refinement
                    .as_ref()
                    .is_some_and(refinement_needs_pin_without_example),
                // #3806: a refined collection has no bare value yet (slice 2 gives it one).
                TypeBody::RefinedCollection { .. } => false,
                // #5223: an opaque type's refinement is its own, so it needs a pin exactly as a
                // refined type's does.
                TypeBody::Opaque { refinement, .. } => !refinement
                    .as_ref()
                    .is_some_and(refinement_needs_pin_without_example),
                TypeBody::Sum(s) => s.variants.first().is_some_and(|v| {
                    v.payload.iter().all(|f| {
                        resolve_type_ref(&f.type_ref, types, tys)
                            .is_some_and(|t| can_mock_bare(t, types, depth - 1, tys))
                    })
                }),
                // #2658: an inline `where` on a field needs a pin exactly as
                // a declared refined type's does.
                TypeBody::Record(r) => r.fields.iter().all(|f| {
                    // #2686: a named type's example is checked against its own
                    // predicates only, so one reached through a field with
                    // extra inline predicates may violate them: pin instead.
                    let named_example_narrowed = f.refinement.is_some()
                        && match &f.type_ref {
                            TypeRef::Named(id) => types
                                .get(&id.name)
                                .and_then(|d| type_decl_refinement(d))
                                .is_some_and(refinement_needs_pin),
                            _ => false,
                        };
                    !named_example_narrowed
                        && !f
                            .refinement
                            .as_ref()
                            .is_some_and(refinement_needs_pin_without_example)
                        && resolve_type_ref(&f.type_ref, types, tys)
                            .is_some_and(|t| can_mock_bare(t, types, depth - 1, tys))
                }),
            }
        }
        // #4120: `Val`'s fixed choice for a collection or an option is the empty one (`[]`, an empty
        // set or map, `None`), which needs nothing of the elements.
        Ty::List(_) | Ty::Set(_) | Ty::Map(..) | Ty::Option(_) => true,
        _ => false,
    }
}

/// #4120: why a bare `Val` cannot be built for `ty`, as the path to the part that cannot
/// (`Order.code: Code: needs a pin`), or `None` when the cause is recursion or unknown.
fn mock_pin_reason(
    ty: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    depth: u32,
    tys: &Types,
) -> Option<String> {
    if depth == 0 {
        return None;
    }
    let component = |t: &TypeRef| {
        resolve_type_ref(t, types, tys).and_then(|t| mock_pin_reason(t, types, depth - 1, tys))
    };
    let Ty::Named { name, .. } = &*tys.get(ty) else {
        // A base type and a collection or option always have a value; anything else has none.
        return match &*tys.get(ty) {
            Ty::Base(_) | Ty::List(_) | Ty::Set(_) | Ty::Map(..) | Ty::Option(_) => None,
            _ => Some(format!("`{}` cannot be fabricated", ty.display(tys))),
        };
    };
    match &types.get(name.as_str())?.body {
        TypeBody::Refined { refinement, .. } => refinement
            .as_ref()
            .is_some_and(refinement_needs_pin_without_example)
            .then(|| format!("`{name}` has a `Matches`, `IsoDate` or `Cron` refinement")),
        // #3806: a refined collection has no fabricated value yet (slice 2 gives it one).
        TypeBody::RefinedCollection { .. } => Some(format!("`{name}` is a refined collection")),
        TypeBody::Opaque { refinement, .. } => refinement
            .as_ref()
            .is_some_and(refinement_needs_pin_without_example)
            .then(|| format!("`{name}` has a `Matches`, `IsoDate` or `Cron` refinement")),
        TypeBody::Sum(s) => s
            .variants
            .first()
            .and_then(|v| v.payload.iter().find_map(|f| component(&f.type_ref))),
        TypeBody::Record(r) => r.fields.iter().find_map(|f| {
            if f.refinement
                .as_ref()
                .is_some_and(refinement_needs_pin_without_example)
            {
                return Some(format!(
                    "`{name}.{}` has a `Matches`, `IsoDate` or `Cron` refinement",
                    f.name.name
                ));
            }
            // #2686: a named type's `@example` is checked against that type alone, so a field that
            // narrows it with inline predicates needs a pin.
            if f.refinement.is_some()
                && let TypeRef::Named(id) = &f.type_ref
                && types
                    .get(&id.name)
                    .and_then(|d| type_decl_refinement(d))
                    .is_some_and(refinement_needs_pin)
            {
                return Some(format!(
                    "`{name}.{}` narrows `{}`, whose `@example` was checked against `{}` alone",
                    f.name.name, id.name, id.name
                ));
            }
            component(&f.type_ref).map(|why| format!("`{name}.{}`: {why}", f.name.name))
        }),
    }
}

/// #4120: whether `Val` can name `ty`: a base type, a declared type, or a collection or option
/// of one. Anything else is not a value type (`Val[Result[Int, String]]`).
fn is_value_type(ty: TyId, tys: &Types) -> bool {
    match &*tys.get(ty) {
        Ty::Base(_) | Ty::Named { .. } => true,
        Ty::List(t) | Ty::Set(t) | Ty::Option(t) => is_value_type(*t, tys),
        Ty::Map(k, v) => is_value_type(*k, tys) && is_value_type(*v, tys),
        _ => false,
    }
}

pub(crate) fn check_expect(inner: &Expr, span: Span, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    if !ctx.in_test_body {
        ctx.errors.push(
            CompileError::new(
                "bynk.expect.outside_case",
                span,
                "`expect` is only valid inside a `case` body",
            )
            .with_note(
                "expectations verify predicates at test runtime; use them only inside `case \"...\" { ... }` blocks",
            ),
        );
    }
    let typed_errors = ctx.errors.len();
    let val_ty = type_of(inner, Some(tys.intern(Ty::Base(BaseType::Bool))), ctx);
    if predicate_typed_clean(val_ty, typed_errors, ctx)
        && let Some(span) = effect_in_predicate(inner, ctx.expr_types, tys)
    {
        ctx.errors.push(expect_impure_error(span));
    }
    if let Some(actual) = val_ty
        && !compatible(actual, tys.intern(Ty::Base(BaseType::Bool)), tys)
    {
        ctx.errors.push(CompileError::new(
            "bynk.expect.not_bool",
            inner.span,
            format!(
                "`expect` predicate has type `{}`, but a `Bool` is required",
                actual.display(tys),
            ),
        ));
    }
    Some(tys.intern(Ty::Unit))
}

/// The note on `bynk.observe.not_a_seam`: #3959 (track §9), for a capability
/// parameter of a function in scope, what to observe in its place.
fn observation_note(name: &str, ctx: &Ctx) -> String {
    let bound = ctx
        .input
        .fns
        .values()
        .flat_map(|f| &f.given)
        .find(|g| g.is_parameter() && g.key() == name)
        .and_then(|g| g.bound.as_ref());
    match bound {
        Some(kind) => format!(
            "`{name}` is a capability parameter, which a case never names: observe the capability the call binds it to, an instance of `{0}` (in a commons suite, the kind's double `{0}` or a suite-local instance)",
            kind.name
        ),
        None => "observe a capability the target `consumes` / has in scope via `given`".to_string(),
    }
}

/// Resolve an observation seam `Cap.op` (v0.117) against the capabilities the
/// unit under test consumes. Returns the operation's signature on success; on
/// failure it pushes `bynk.observe.not_a_seam` / `bynk.observe.unknown_op` and
/// returns `None`.
fn resolve_observation_seam(cap: &Ident, op: &Ident, ctx: &mut Ctx) -> Option<CapabilityOpInfo> {
    let Some(cap_info) = ctx.caps.capabilities.get(&cap.name).cloned() else {
        ctx.errors.push(
            CompileError::new(
                "bynk.observe.not_a_seam",
                cap.span,
                format!(
                    "`{}` is not a capability the unit under test consumes; only a consumed \
                     capability's calls can be observed",
                    cap.name
                ),
            )
            .with_note(observation_note(&cap.name, ctx)),
        );
        return None;
    };
    let Some(op_info) = cap_info.ops.iter().find(|o| o.name == op.name).cloned() else {
        ctx.errors.push(CompileError::new(
            "bynk.observe.unknown_op",
            op.span,
            format!(
                "capability `{}` has no operation named `{}`",
                cap.name, op.name
            ),
        ));
        return None;
    };
    ctx.refs.record(
        op.span,
        SymbolKind::CapabilityOp,
        &format!("{}.{}", cap.name, op.name),
    );
    Some(op_info)
}

/// #5364: an `unknown_name` inside an observation predicate that is close to one of the observed
/// operation's parameters (`ttlSeconds` for `ttl`) names it as a did-you-mean.
fn suggest_observation_param(err: CompileError, params: &[String]) -> CompileError {
    if err.category != "bynk.resolve.unknown_name" {
        return err;
    }
    // The message is the one `bynk.resolve.unknown_name` is built with in `check_ident` (this file);
    // the integration tests in `observe_param_hint.rs` fail if its wording drifts from this.
    let Some(name) = err
        .message
        .strip_prefix("unknown name `")
        .and_then(|m| m.strip_suffix('`'))
    else {
        return err;
    };
    let lower = name.to_ascii_lowercase();
    let near = params
        .iter()
        .filter(|p| {
            let q = p.to_ascii_lowercase();
            // A short parameter name is close to every short word, so the edit distance scales.
            crate::exports::strsim(&lower, &q) <= if q.len() < 4 { 1 } else { 2 }
                || (q.len() >= 3 && lower.starts_with(&q))
                || (lower.len() >= 3 && q.starts_with(&lower))
        })
        .min_by_key(|p| crate::exports::strsim(&lower, &p.to_ascii_lowercase()));
    let Some(near) = near else {
        return err;
    };
    let span = err.span;
    let near = near.clone();
    err.with_note(format!(
        "did you mean `{near}`? the predicate sees the operation's parameters by their names"
    ))
    .with_suggestion(
        format!("use `{near}`"),
        vec![(span, near)],
        Applicability::MaybeIncorrect,
    )
}

/// Type-check an observation (v0.117, testing track slice 5). The subject
/// `Cap.op` must be a consumed capability operation; `with <pred>` is the pure
/// invariant predicate over the operation's parameters (in scope by name); a
/// count must be a non-negative literal; `before Cap.op` resolves a second seam.
/// The observation itself is a `Bool` claim about the recorded trace.
pub(crate) fn check_observation(o: &ObservationExpr, _span: Span, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    // An observation parses only as the subject of an `expect`, and an
    // `expect` outside a test body has already been reported
    // (`bynk.expect.outside_case`) — but the walk continues into the subject,
    // so stop here rather than resolve a recording seam that only a test body
    // has (#1662 review).
    if !ctx.in_test_body {
        return None;
    }
    let op_info = resolve_observation_seam(&o.cap, &o.op, ctx);
    let op_info = op_info.map(|info| observation_type_args(info, o, ctx));
    match &o.matcher {
        ObservationMatcher::Called { count, with_pred } => {
            // The parser accepts only `once` or a bare integer-literal token as a
            // count, and a literal token is never negative.
            debug_assert!(
                count.as_ref().is_none_or(
                    |c| matches!(&c.kind, ExprKind::IntLit { value: n, .. } if *n >= 0)
                ),
                "an observation count is always a non-negative literal"
            );
            if let Some(p) = with_pred {
                let syntactic = predicate_impure_construct(p);
                if let Some(impure) = syntactic {
                    ctx.errors.push(impure_with_error(impure));
                }
                // Scope the predicate over the operation's parameters by name: the ones the call
                // record holds. A `Secret` or an `Authorization` is not recorded (#4111), so it is in
                // no scope, and a predicate that names one is refused (#5297).
                let mut scope: HashMap<String, TyId> = HashMap::new();
                let mut unrecorded: Vec<(String, String)> = Vec::new();
                if let Some(info) = &op_info {
                    for (name, ty) in info.param_names.iter().zip(info.params.iter()) {
                        // Every parameter is bound, so it shadows an outer name; the ones the record
                        // leaves out are refused where they are read.
                        scope.insert(name.clone(), *ty);
                        if call_record_omits_ty(*ty, ctx) {
                            unrecorded.push((name.clone(), ty.display(tys)));
                        }
                    }
                }
                ctx.push_scope_with(scope);
                let frame = ctx.scopes.len() - 1;
                let outer_unrecorded = std::mem::replace(
                    &mut ctx.unrecorded_args,
                    (!unrecorded.is_empty()).then_some(UnrecordedArgs {
                        frame,
                        args: unrecorded,
                    }),
                );
                let typed_errors = ctx.errors.len();
                let pred_ty = type_of(p, Some(tys.intern(Ty::Base(BaseType::Bool))), ctx);
                ctx.unrecorded_args = outer_unrecorded;
                ctx.pop_scope();
                // #5364: an unknown name in the predicate that is close to a parameter of the
                // observed operation is likely that parameter under its old or a longer name.
                if let Some(info) = &op_info {
                    let fresh: Vec<_> = ctx.errors.drain(typed_errors..).collect();
                    ctx.errors.extend(
                        fresh
                            .into_iter()
                            .map(|e| suggest_observation_param(e, &info.param_names)),
                    );
                }
                // #5060: a generic operation observed with no type argument keeps its type
                // parameters rigid, so a predicate that compares one with a concrete value is a
                // type mismatch; say how to instantiate it.
                if let Some(info) = &op_info
                    && o.type_args.is_empty()
                    && !info.type_params.is_empty()
                {
                    let note = format!(
                        "`{cap}.{op}` is generic over `{params}`: name the type argument to observe a payload, as `{cap}.{op}[…] called with …`",
                        cap = o.cap.name,
                        op = o.op.name,
                        params = info.type_params.join("`, `"),
                    );
                    let fresh: Vec<_> = ctx.errors.drain(typed_errors..).collect();
                    ctx.errors.extend(fresh.into_iter().map(|e| {
                        // Only a mismatch that names one of the rigid type parameters: another
                        // one is not fixed by naming the type argument.
                        if e.category == "bynk.types.type_mismatch"
                            && info
                                .type_params
                                .iter()
                                .any(|tp| e.message.contains(&format!("`{tp}`")))
                        {
                            e.with_note(note.clone())
                        } else {
                            e
                        }
                    }));
                }
                // #3774: an `Effect`-typed sub-expression (a capability or service
                // call held in a pure expression) would run once per recorded
                // call. Reported once: the syntactic gate above, or a typing error, wins.
                if syntactic.is_none()
                    && predicate_typed_clean(pred_ty, typed_errors, ctx)
                    && let Some(span) = effect_in_predicate(p, ctx.expr_types, tys)
                {
                    ctx.errors.push(impure_with_error(span));
                }
                if let Some(t) = pred_ty
                    && !compatible(t, tys.intern(Ty::Base(BaseType::Bool)), tys)
                {
                    ctx.errors.push(CompileError::new(
                        "bynk.observe.with_not_bool",
                        p.span,
                        format!(
                            "a `with` predicate has type `{}`, but a `Bool` is required",
                            t.display(tys)
                        ),
                    ));
                }
            }
        }
        ObservationMatcher::NeverCalled => {}
        ObservationMatcher::Before { cap, op } => {
            let _ = resolve_observation_seam(cap, op, ctx);
        }
    }
    Some(tys.intern(Ty::Base(BaseType::Bool)))
}

/// #5297: whether a capability operation's parameter of this type is left out of its call record: a
/// `Secret` or an `Authorization` (`bynk_check::test_suites::call_record_omits_param`, which decides it
/// from the parameter's written type; this decides it from the resolved one, by the same two rules).
fn call_record_omits_ty(ty: TyId, ctx: &Ctx) -> bool {
    let Ty::Named { name, .. } = &*ty.get(ctx.tys) else {
        return false;
    };
    match ctx.input.types.get(name) {
        Some(decl) => crate::context_checks::is_secret_carrier(decl),
        None => matches!(name.as_str(), "Secret" | "Authorization"),
    }
}

/// #3945: the operation an observation reads, with the observation's explicit type arguments
/// substituted for its type parameters (`Idempotency.dedup[Outcome]`), so a `with` predicate
/// types its parameters at `Outcome`. A generic operation observed without any keeps its
/// parameter types as declared, and counts every call. The wrong number of them, or any on an
/// operation that is not generic, is `bynk.generics.type_arg_mismatch`.
fn observation_type_args(
    mut info: CapabilityOpInfo,
    o: &ObservationExpr,
    ctx: &mut Ctx,
) -> CapabilityOpInfo {
    let tys = ctx.tys;
    // #4116: the key a first-party `Idempotency` provider receives is the call site's encoded
    // `String`, so `with key == "…"` reads it as one whatever `K` the call has.
    if super::calls::local_first_party(&o.cap.name, ctx)
        == Some(crate::firstparty::FirstPartyCap::Idempotency)
        && let Some(first) = info.params.first().copied()
        && let Ty::Var(name) = &*first.get(tys)
    {
        let text = HashMap::from([(name.clone(), tys.intern(Ty::Base(BaseType::String)))]);
        info.params = info
            .params
            .iter()
            .map(|p| crate::checker::substitute(*p, &text, tys))
            .collect();
    }
    if o.type_args.is_empty() {
        return info;
    }
    if o.type_args.len() > info.type_params.len() {
        ctx.errors.push(CompileError::new(
            "bynk.generics.type_arg_mismatch",
            o.op.span,
            format!(
                "`{}.{}` takes {} type argument(s), but the observation gives {}",
                o.cap.name,
                o.op.name,
                info.type_params.len(),
                o.type_args.len()
            ),
        ));
        return info;
    }
    let mut subst: HashMap<String, TyId> = HashMap::new();
    for (name, t) in info.type_params.iter().zip(&o.type_args) {
        match resolve_type_ref(t, &ctx.input.types, tys) {
            Some(ty) => {
                subst.insert(name.clone(), ty);
            }
            None => {
                ctx.errors.push(CompileError::new(
                    "bynk.resolve.unknown_type",
                    t.span(),
                    format!(
                        "unknown type `{}` in the type arguments of an observation",
                        crate::context_checks::ts_type_ref_display(t)
                    ),
                ));
                return info;
            }
        }
    }
    let mut out = info;
    out.params = out
        .params
        .iter()
        .map(|p| crate::checker::substitute(*p, &subst, tys))
        .collect();
    out
}

/// `bynk.observe.impure_with` at `span`.
fn impure_with_error(span: Span) -> CompileError {
    CompileError::new(
        "bynk.observe.impure_with",
        span,
        "a `with` predicate uses an effectful or test-only construct; it must be pure",
    )
    .with_note(
        "a `with` predicate may read the operation's arguments and call pure value methods only",
    )
}

/// Type-check a fault claim, `expect <call> faults` (#1706). The subject must
/// be an `Effect[_]` — the call the claim awaits — and the claim itself is a
/// `Bool`: whether awaiting it threw. Like the observation surface it parses
/// only as an `expect`'s subject, so outside a test body
/// `bynk.expect.outside_case` has already been reported and the subject is not
/// re-diagnosed here.
///
/// Awaiting is an effect, so the claim needs an effectful body, as `<-` does
/// (`bynk.effect.bind_in_pure_context`). The claim's call-site principal
/// (#1812, `expect <call> by User("bob") faults`) is validated against the
/// addressed handler exactly as an effect-let's is
/// (`check_effect_let_principal`) — an absent `by` on an identity-carrying
/// handler included, rather than silently driven with no identity.
///
/// `by Nobody` is the exception: it drives the `system`-tier auth seam, where
/// a fault claim cannot hold, so the tier pass reports it as
/// `bynk.test.faults_needs_in_process` and it is not validated here — the
/// route-shape diagnostics would only bury that one.
pub(crate) fn check_faults(faults: &FaultsExpr, span: Span, ctx: &mut Ctx) -> Option<TyId> {
    let FaultsExpr {
        call,
        principal,
        violates,
    } = faults;
    let tys = ctx.tys;
    let bool_ty = tys.intern(Ty::Base(BaseType::Bool));
    if !ctx.in_test_body {
        return Some(bool_ty);
    }
    if !ctx.effectful {
        ctx.errors.push(
            CompileError::new(
                "bynk.effect.bind_in_pure_context",
                span,
                "`faults` awaits its call, so it can only be used inside an effectful body",
            )
            .with_note("a fault claim belongs in a `case` body, not inside a pure lambda"),
        );
    }
    let call_ty = type_of(call, None, ctx);
    match principal {
        Some(p) if calls::record_principal(p, ctx) == CallSitePrincipal::Nobody => {
            if let Some(identity) = &p.identity {
                let _ = type_of(identity, None, ctx);
                // #1878 review: the route-shape checks are skipped (the tier
                // error is the one that matters), but `Nobody` taking no
                // identity is said now, not after the rewrite the tier error
                // suggests.
                ctx.errors.push(CompileError::new(
                    "bynk.test.actor_no_identity",
                    p.span,
                    "actor `Nobody` has no identity, so write `by Nobody` with no argument",
                ));
            }
        }
        _ => super::calls::check_effect_let_principal(call, principal.as_ref(), ctx),
    }
    let note = "only an effectful call can fault; give `faults` the call itself (`expect svc.call(x) faults`), not a value already bound from it";
    // The subject must be a call *syntactically* as well as an `Effect` by
    // type: a case-body binding from an address call is deliberately untyped
    // (`let r <- svc.call()`), so the type test alone would let
    // `expect r faults` through to await a settled value that never throws.
    if !matches!(
        call.kind,
        ExprKind::Call { .. } | ExprKind::MethodCall { .. }
    ) {
        ctx.errors.push(
            CompileError::new(
                "bynk.expect.faults_not_effect",
                call.span,
                "`faults` claims that an effectful call throws, but this is not a call",
            )
            .with_note(note),
        );
        return Some(bool_ty);
    }
    match call_ty.map(|t| tys.get(t)).as_deref() {
        Some(Ty::Effect(_)) | None => {}
        // #5274: `violates` may name a function's `requires`, which a pure call raises: the
        // name check (`violates.rs`) refuses a name only an effectful call could mean.
        Some(_) if violates.is_some() && matches!(call.kind, ExprKind::Call { .. }) => {}
        Some(other) => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.expect.faults_not_effect",
                    call.span,
                    format!(
                        "`faults` claims that an effectful call throws, but this call has type `{}`, not `Effect[_]`",
                        other.display(tys)
                    ),
                )
                .with_note(note),
            );
        }
    }
    Some(bool_ty)
}

/// Type-check `trace(Cap.op)` (v0.117). Resolves the seam and yields
/// `List[<CallRecord>]`, where `<CallRecord>` is the synthetic per-operation
/// record (registered in the test-body type table) whose fields are the
/// operation's parameters.
pub(crate) fn check_trace(cap: &Ident, op: &Ident, span: Span, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    if !ctx.in_test_body {
        ctx.errors.push(
            CompileError::new(
                "bynk.observe.trace_outside_test",
                span,
                "`trace` is only valid inside a `case` body",
            )
            .with_note("`trace(Cap.op)` reads the calls recorded during a `case`"),
        );
    }
    resolve_observation_seam(cap, op, ctx)?;
    Some(tys.intern(Ty::List(tys.intern(Ty::Named {
        name: call_record_type_name(&cap.name, &op.name),
        kind: NamedKind::Record,
        args: Vec::new(),
    }))))
}

pub(crate) fn check_unary(op: UnaryOp, inner: &Expr, op_span: Span, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    let t = type_of(inner, None, ctx)?;
    match op {
        UnaryOp::Neg => {
            if t.base(tys) == Some(BaseType::Int) {
                Some(tys.intern(Ty::Base(BaseType::Int)))
            } else if t.base(tys) == Some(BaseType::Decimal) {
                // #2622: negation is exact. A folded `-<literal>` is a value
                // too, so it obeys the 1000-character limit with its sign.
                if let ExprKind::DecimalLit { coef, scale, .. } = &inner.kind
                    && bynk_syntax::decimal::render(coef, *scale).len() + 1 > 1000
                {
                    ctx.errors.push(
                        CompileError::new(
                            "bynk.types.decimal_negation_too_large",
                            inner.span,
                            "decimal literal is too large once negated",
                        )
                        .with_note("a `Decimal` has at most 100 fraction digits and 1000 characters, sign included"),
                    );
                    return None;
                }
                Some(tys.intern(Ty::Base(BaseType::Decimal)))
            } else {
                ctx.errors.push(CompileError::new(
                    "bynk.types.type_mismatch",
                    op_span,
                    format!(
                        "unary `-` requires `Int` or `Decimal`, but the operand has type `{}`",
                        t.display(tys)
                    ),
                ));
                None
            }
        }
        UnaryOp::Not => {
            if t.base(tys) == Some(BaseType::Bool) {
                Some(tys.intern(Ty::Base(BaseType::Bool)))
            } else {
                ctx.errors.push(CompileError::new(
                    "bynk.types.type_mismatch",
                    op_span,
                    format!(
                        "unary `!` requires `Bool`, but the operand has type `{}`",
                        t.display(tys)
                    ),
                ));
                None
            }
        }
    }
}

/// v0.21: whether one operand is `Int` and the other `Float` — the mix the
/// no-coercion rule (ADR 0041) rejects with its own diagnostic.
pub(crate) fn numeric_mix(a: Option<BaseType>, b: Option<BaseType>) -> bool {
    use BaseType::{Decimal, Float, Int};
    matches!(
        (a, b),
        (Some(Int), Some(Float))
            | (Some(Float), Some(Int))
            | (Some(Int | Float), Some(Decimal))
            | (Some(Decimal), Some(Int | Float))
    )
}

/// v0.86 (ADR 0112): a `Duration` operand misused. Shares the
/// `no_numeric_coercion` code (D4) but with a `Duration`-specific message,
/// since the `.toFloat()` advice is wrong here.
fn push_duration_op_error(op: BinOp, span: Span, lt: TyId, rt: TyId, ctx: &mut Ctx) {
    let tys = ctx.tys;
    ctx.errors.push(
        CompileError::new(
            "bynk.types.no_numeric_coercion",
            span,
            format!(
                "operator `{}` is not defined for operands `{}` and `{}`",
                op.name(),
                lt.display(tys),
                rt.display(tys)
            ),
        )
        .with_note(
            "`Duration` supports `+`/`-` with another `Duration`, `*` by an `Int`, \
             comparison, and instant math with an `Instant` (`now + 5.minutes`); use \
             `.toMillis()` to compute in raw milliseconds",
        ),
    );
}

/// v0.90 (ADR 0114): an `Instant` operand misused. Shares the
/// `no_numeric_coercion` code with an `Instant`-specific message.
fn push_instant_op_error(op: BinOp, span: Span, lt: TyId, rt: TyId, ctx: &mut Ctx) {
    let tys = ctx.tys;
    ctx.errors.push(
        CompileError::new(
            "bynk.types.no_numeric_coercion",
            span,
            format!(
                "operator `{}` is not defined for operands `{}` and `{}`",
                op.name(),
                lt.display(tys),
                rt.display(tys)
            ),
        )
        .with_note(
            "`Instant` supports `+`/`-` with a `Duration` (yielding an `Instant`), \
             `Instant - Instant` (yielding a `Duration`), and comparison; it has no \
             arithmetic with `Int` — use `.toEpochMillis()` for a raw millis count",
        ),
    );
}

fn push_no_numeric_coercion(op: BinOp, span: Span, lt: TyId, rt: TyId, ctx: &mut Ctx) {
    let tys = ctx.tys;
    // #2622: a `Decimal` never mixes with `Int` or `Float` implicitly.
    if lt.base(tys) == Some(BaseType::Decimal) || rt.base(tys) == Some(BaseType::Decimal) {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.no_numeric_coercion",
                span,
                format!(
                    "operator `{}` is not defined for operands `{}` and `{}`",
                    op.name(),
                    lt.display(tys),
                    rt.display(tys)
                ),
            )
            .with_note(
                "`Decimal` arithmetic and comparison need two `Decimal` operands; there is no \
                 implicit coercion — convert an `Int` with `Decimal.fromInt(n)`, or write a \
                 decimal literal (`2d`, `1.20d`)",
            ),
        );
        return;
    }
    ctx.errors.push(
        CompileError::new(
            "bynk.types.no_numeric_coercion",
            span,
            format!(
                "operator `{}` cannot mix `Int` and `Float` operands; got `{}` and `{}`",
                op.name(),
                lt.display(tys),
                rt.display(tys)
            ),
        )
        .with_note(
            "there is no implicit numeric coercion — convert explicitly with \
             `.toFloat()` on the `Int`, or `.round()`/`.floor()`/`.ceil()`/`.truncate()` \
             on the `Float`",
        ),
    );
}

/// The operand types of a binary operator (#1659, #3987): for a comparison, the
/// operand that cannot type itself is checked against the other's type.
fn type_binop_operands(
    op: BinOp,
    lhs: &Expr,
    rhs: &Expr,
    ctx: &mut Ctx,
) -> (Option<TyId>, Option<TyId>) {
    let eq = matches!(
        op,
        BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq
    );
    // #3987: a bare variant name several sums share also takes the other
    // operand's type (`e == Failed("down")`, `o == Some(Failed("x"))`,
    // `p > Medium`); two such operands decide nothing and stay ambiguous.
    let (lhs_needs, rhs_needs) = if eq {
        (
            needs_expected_type_in(lhs, ctx),
            needs_expected_type_in(rhs, ctx),
        )
    } else {
        (false, false)
    };
    if lhs_needs && !rhs_needs {
        let rt = type_of(rhs, None, ctx);
        let lt = type_of(lhs, rt, ctx);
        (lt, rt)
    } else if rhs_needs {
        let lt = type_of(lhs, None, ctx);
        let rt = type_of(rhs, lt, ctx);
        (lt, rt)
    } else {
        (type_of(lhs, None, ctx), type_of(rhs, None, ctx))
    }
}

pub(crate) fn check_binop(op: BinOp, lhs: &Expr, rhs: &Expr, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    // For `&&` (and v0.80 `implies`), if the lhs is or contains an `is` test,
    // propagate the bindings into the rhs scope (so `r is Ok(n) && n > 0`, and
    // `r is Ok(n) implies n > 0`, both work). `implies` is `!P || Q`, so the rhs
    // is only reached when the lhs holds — the same binding scope as `&&`.
    if matches!(op, BinOp::And | BinOp::Implies) {
        let lt = type_of(lhs, Some(tys.intern(Ty::Base(BaseType::Bool))), ctx);
        // Must run *after* `type_of(lhs)`: `collect_is_bindings` reads (and
        // memoises by span) the lhs's `expr_types`, so type-checking has to
        // have populated them first — collecting earlier would cache empties.
        let bindings = collect_is_bindings(lhs, ctx);
        record_is_locals(lhs, true, rhs.span, ctx);
        ctx.push_scope();
        for (name, ty) in bindings {
            ctx.bind(name, ty);
        }
        let rt = type_of(rhs, Some(tys.intern(Ty::Base(BaseType::Bool))), ctx);
        ctx.pop_scope();
        let (lt, rt) = (lt?, rt?);
        if lt.base(tys) != Some(BaseType::Bool) {
            ctx.errors.push(CompileError::new(
                "bynk.types.type_mismatch",
                lhs.span,
                format!(
                    "operator `{}` requires `Bool` operands; left operand has type `{}`",
                    op.name(),
                    lt.display(tys)
                ),
            ));
            return None;
        }
        if rt.base(tys) != Some(BaseType::Bool) {
            ctx.errors.push(CompileError::new(
                "bynk.types.type_mismatch",
                rhs.span,
                format!(
                    "operator `{}` requires `Bool` operands; right operand has type `{}`",
                    op.name(),
                    rt.display(tys)
                ),
            ));
            return None;
        }
        return Some(tys.intern(Ty::Base(BaseType::Bool)));
    }

    // #1659 (Decision A): `==`/`!=` operands are same-typed (§5.2), so one
    // side's type is the expected type for the other. That lets a bare
    // `None`/`Ok(…)`/`Err(…)`/`[]` take its type from the other operand
    // (`o == None`, `None == o`, `r == Ok(7)`) instead of failing to infer, or
    // reading an unrelated surrounding type. Type the determined side first.
    //
    // Only an operand that cannot type itself is given the other's type. A
    // self-typing operand is typed on its own, as before: passing a literal
    // the other side's refined type would run refinement admission on it
    // (`q == 0` against `Int where Positive` would become a
    // `literal_violates` error), a new rejection this does not intend (review
    // of #1696).
    let (lt, rt) = type_binop_operands(op, lhs, rhs, ctx);
    let (lt, rt) = (lt?, rt?);
    let span = lhs.span.merge(rhs.span);
    let lt_base = lt.base(tys);
    let rt_base = rt.base(tys);
    match op {
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
            // v0.90 (ADR 0114): `Instant` arithmetic. Handled first so an
            // `Instant ± Duration` (either order) routes here, not to the
            // `Duration` block. D3: advance/retreat an instant by a span; the
            // span between two instants.
            use BaseType::{Duration, Instant, Int};
            if lt_base == Some(Instant) || rt_base == Some(Instant) {
                return match (op, lt_base, rt_base) {
                    (BinOp::Add, Some(Instant), Some(Duration))
                    | (BinOp::Add, Some(Duration), Some(Instant))
                    | (BinOp::Sub, Some(Instant), Some(Duration)) => {
                        Some(tys.intern(Ty::Base(Instant)))
                    }
                    (BinOp::Sub, Some(Instant), Some(Instant)) => {
                        Some(tys.intern(Ty::Base(Duration)))
                    }
                    // Every other `Instant` combination is rejected (e.g.
                    // `Instant + Instant`, `Instant * Int`, `Instant ± Int`).
                    _ => {
                        push_instant_op_error(op, span, lt, rt, ctx);
                        None
                    }
                };
            }
            // v0.86 (ADR 0112): `Duration` arithmetic. Handled before the
            // Int/Float rules so the `Duration`-closed ops (D3) are explicit;
            // anything else involving a `Duration` is a coercion error. The
            // former `Int ± Duration` clock-math mix (0112 D4) is **withdrawn**
            // (ADR 0114 D5): timestamp math now goes through `Instant`.
            if lt_base == Some(Duration) || rt_base == Some(Duration) {
                return match (op, lt_base, rt_base) {
                    // D3: span ± span; span scaled by an integer scalar.
                    (BinOp::Add | BinOp::Sub, Some(Duration), Some(Duration)) => {
                        Some(tys.intern(Ty::Base(Duration)))
                    }
                    (BinOp::Mul, Some(Duration), Some(Int))
                    | (BinOp::Mul, Some(Int), Some(Duration)) => {
                        Some(tys.intern(Ty::Base(Duration)))
                    }
                    // Every other `Duration` combination is rejected (e.g.
                    // `Duration + Int`, `Int + Duration`, `Duration * Duration`).
                    _ => {
                        push_duration_op_error(op, span, lt, rt, ctx);
                        None
                    }
                };
            }
            // #2622: `Decimal` arithmetic. `+`, `-` and `*` are exact; `/` has
            // no exact answer, so it is rejected in favour of `div`, which
            // states the scale and the rounding mode. Any mix with `Int` or
            // `Float` is a coercion error.
            if lt_base == Some(BaseType::Decimal) || rt_base == Some(BaseType::Decimal) {
                return match (op, lt_base, rt_base) {
                    (
                        BinOp::Add | BinOp::Sub | BinOp::Mul,
                        Some(BaseType::Decimal),
                        Some(BaseType::Decimal),
                    ) => Some(tys.intern(Ty::Base(BaseType::Decimal))),
                    (BinOp::Div, Some(BaseType::Decimal), Some(BaseType::Decimal)) => {
                        ctx.errors.push(
                            CompileError::new(
                                "bynk.types.decimal_division_unscaled",
                                span,
                                "`/` is not defined on `Decimal` — a quotient has no exact decimal answer",
                            )
                            .with_note(
                                "state the scale and the rounding mode: \
                                 `a.div(b, 2, RoundingMode.HalfEven)`",
                            ),
                        );
                        None
                    }
                    _ => {
                        push_no_numeric_coercion(op, span, lt, rt, ctx);
                        None
                    }
                };
            }
            // v0.21: arithmetic is defined on `Int` and `Float`, never mixed
            // — there is no implicit numeric coercion (ADR 0041).
            match (lt_base, rt_base) {
                (Some(BaseType::Int), Some(BaseType::Int)) => {
                    Some(tys.intern(Ty::Base(BaseType::Int)))
                }
                (Some(BaseType::Float), Some(BaseType::Float)) => {
                    Some(tys.intern(Ty::Base(BaseType::Float)))
                }
                (Some(BaseType::Int), Some(BaseType::Float))
                | (Some(BaseType::Float), Some(BaseType::Int)) => {
                    push_no_numeric_coercion(op, span, lt, rt, ctx);
                    None
                }
                _ => {
                    let (side, side_span, ty) =
                        if !matches!(lt_base, Some(BaseType::Int) | Some(BaseType::Float)) {
                            ("left", lhs.span, &lt)
                        } else {
                            ("right", rhs.span, &rt)
                        };
                    let mut err = CompileError::new(
                        "bynk.types.type_mismatch",
                        side_span,
                        format!(
                            "operator `{}` requires `Int` or `Float` operands; {side} operand has type `{}`",
                            op.name(),
                            ty.display(tys)
                        ),
                    );
                    if op == BinOp::Add
                        && (lt_base == Some(BaseType::String) || rt_base == Some(BaseType::String))
                    {
                        err = with_interpolation_hint(err, span, (lhs, lt), (rhs, rt), tys);
                    }
                    ctx.errors.push(err);
                    None
                }
            }
        }
        BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
            // Constrained generics slice 1: the operators order any `Ord` type
            // (both operands the same). A base-typed pair keeps the original
            // rule and its diagnostics; `Bytes`, `Bool` and every non-base
            // operand take the `Ord` path below.
            let plain_pair = lt_base.is_some()
                && lt_base == rt_base
                && lt_base != Some(BaseType::Bytes)
                && lt_base != Some(BaseType::Bool);
            if !plain_pair {
                if numeric_mix(lt_base, rt_base) {
                    push_no_numeric_coercion(op, span, lt, rt, ctx);
                    return None;
                }
                if lt_base == Some(BaseType::Bool) && rt_base == Some(BaseType::Bool) {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.type_mismatch",
                        span,
                        format!(
                            "operator `{}` is only defined on `Ord` types, not `{}`",
                            op.name(),
                            lt.display(tys)
                        ),
                    ));
                    return None;
                }
                if !compatible(lt, rt, tys) && !compatible(rt, lt, tys) {
                    let same = if lt_base.is_some() && rt_base.is_some() {
                        "base type"
                    } else {
                        "type"
                    };
                    ctx.errors.push(CompileError::new(
                        "bynk.types.type_mismatch",
                        span,
                        format!(
                            "operator `{}` requires both operands to have the same {same}; got `{}` and `{}`",
                            op.name(),
                            lt.display(tys),
                            rt.display(tys)
                        ),
                    ));
                    return None;
                }
                if !super::ordering::check_ord(
                    ctx,
                    lt,
                    span,
                    &super::ordering::OrdSite::Operator(op.name()),
                ) {
                    return None;
                }
            }
            Some(tys.intern(Ty::Base(BaseType::Bool)))
        }
        BinOp::Eq | BinOp::NotEq => {
            // #1652 (runtime-semantics track §3.1): `==` is structural, so it is
            // only defined on equality-supporting types, recursively
            // (type-system §2.3.5). A `Stream` (v0.100), a held `Connection`
            // (v0.102, §2.9.3), or a function/`Effect`/`Query` anywhere inside
            // the operand's type makes it non-comparable. Before #1652 only the
            // top-level type was checked, so `Option[Connection[F]]` and
            // `List[(Int) -> Int]` slipped through to a reference `===`.
            // Constrained generics slice 0: inside a generic body a type
            // parameter is comparable only when declared `Eq`. The type
            // variables compared are also noted, for the scan that computes
            // the bound a fix declares (ADR 0430's inference, kept for that).
            super::equality::record_compared(lt, tys);
            super::equality::record_compared(rt, tys);
            for operand in [lt, rt] {
                if !super::equality::require_eq(
                    ctx,
                    operand,
                    span,
                    "`==` compares values of this type",
                ) {
                    return None;
                }
            }
            for operand in [lt, rt] {
                let Some(blocker) = super::equality::not_comparable(operand, ctx) else {
                    continue;
                };
                let shown = tys.display(operand);
                // The operand may itself be the offending part (`s == s` on a
                // `Stream`), not merely contain it.
                let top = matches!(
                    &*tys.get(operand),
                    Ty::Stream(_)
                        | Ty::TestConnection(_)
                        | Ty::Connection(_)
                        | Ty::Fn { .. }
                        | Ty::Effect(_)
                        | Ty::Query(_)
                );
                let it = if top { "it is" } else { "it contains" };
                let (code, message) = match blocker {
                    super::equality::NotComparable::Stream => (
                        "bynk.types.stream_not_comparable",
                        format!(
                            "operator `{}` cannot compare `{shown}` — {it} a `Stream`, a live value-over-time source, not a comparable value",
                            op.name()
                        ),
                    ),
                    super::equality::NotComparable::Held(held) => (
                        "bynk.types.held_not_comparable",
                        format!(
                            "operator `{}` cannot compare `{shown}` — {it} a held `{held}`, which has identity, not value-equality",
                            op.name()
                        ),
                    ),
                    super::equality::NotComparable::Secret => (
                        "bynk.types.secret_not_comparable",
                        format!(
                            "operator `{}` cannot compare `{shown}` — a `Secret` is compared with `matches`, never `{}`, and an `Authorization` is not compared at all: comparing text is variable-time",
                            op.name(),
                            op.name()
                        ),
                    ),
                    super::equality::NotComparable::Computation(part) => (
                        "bynk.types.not_comparable",
                        if top {
                            format!(
                                "operator `{}` cannot compare `{shown}` — a function, `Effect` or `Query` is a computation, which has no value equality",
                                op.name()
                            )
                        } else {
                            format!(
                                "operator `{}` cannot compare `{shown}` — it contains `{part}`, which has no value equality",
                                op.name()
                            )
                        },
                    ),
                };
                ctx.errors.push(CompileError::new(code, span, message));
                return None;
            }
            if lt_base.is_some() && rt_base.is_some() {
                if lt_base != rt_base {
                    if numeric_mix(lt_base, rt_base) {
                        push_no_numeric_coercion(op, span, lt, rt, ctx);
                        return None;
                    }
                    ctx.errors.push(CompileError::new(
                        "bynk.types.type_mismatch",
                        span,
                        format!(
                            "operator `{}` requires both operands to have the same base type; got `{}` and `{}`",
                            op.name(),
                            lt.display(tys),
                            rt.display(tys)
                        ),
                    ));
                    return None;
                }
            } else if !compatible(lt, rt, tys) && !compatible(rt, lt, tys) {
                let err = CompileError::new(
                    "bynk.types.type_mismatch",
                    span,
                    format!(
                        "operator `{}` requires both operands to have the same type; got `{}` and `{}`",
                        op.name(),
                        lt.display(tys),
                        rt.display(tys)
                    ),
                );
                let err =
                    super::decode_kind::migrate_string_comparison(err, (lhs, lt), (rhs, rt), ctx);
                ctx.errors.push(err);
                return None;
            }
            Some(tys.intern(Ty::Base(BaseType::Bool)))
        }
        // `And` and `Implies` are handled in the early-return block above (for
        // is-binding propagation); listed here only for match exhaustiveness.
        BinOp::And | BinOp::Or | BinOp::Implies => {
            if lt.base(tys) != Some(BaseType::Bool) {
                ctx.errors.push(CompileError::new(
                    "bynk.types.type_mismatch",
                    lhs.span,
                    format!(
                        "operator `{}` requires `Bool` operands; left operand has type `{}`",
                        op.name(),
                        lt.display(tys)
                    ),
                ));
                return None;
            }
            if rt.base(tys) != Some(BaseType::Bool) {
                ctx.errors.push(CompileError::new(
                    "bynk.types.type_mismatch",
                    rhs.span,
                    format!(
                        "operator `{}` requires `Bool` operands; right operand has type `{}`",
                        op.name(),
                        rt.display(tys)
                    ),
                ));
                return None;
            }
            Some(tys.intern(Ty::Base(BaseType::Bool)))
        }
    }
}

/// v0.20a: type-check the application of a function-typed value (`f(x)`
/// where `f` is a param or local of type `A -> B`). Reuses the ordinary
/// argument rules; an effectful result (`ret` is `Effect[_]`) is an effect
/// operation, legal only in an effectful context — the same confinement a
/// capability call obeys.
/// v0.20a: type-check a lambda (`(params) => body`). Two paths:
///
/// - **Expected function type** (ground — guaranteed by the generic
///   instantiation order): params type contextually (an annotation must be
///   compatible with the expected param), the body checks against the
///   expected return with `effectful` derived from it, and the result is the
///   expected type (checking-mode bidirectionality).
/// - **Unconstrained**: every param must be annotated
///   (`bynk.lambda.unannotated_param`); effectfulness is decided by a
///   syntactic pre-scan of the body (`<-`, capability calls, effectful named
///   or value calls), and the result type wraps in `Effect` when it fired.
///
/// The enclosing handler's capability map and `given` tracking stay shared —
/// a lambda may close over and call a `given` capability (ADR 0033). The
/// frame swap forbids `commit` inside a lambda (`agent_state_ty = None` →
/// the existing `bynk.commit.outside_agent`).
/// #2712: whether a record-pattern lambda parameter names a generic type, so its
/// parameter type cannot come from the name alone.
fn pattern_param_is_generic(type_name: &Ident, ctx: &Ctx) -> bool {
    ctx.input
        .types
        .get(&type_name.name)
        .is_some_and(|d| !d.type_params.is_empty())
}

/// #2712: whether a lambda parameter's type is stated in the source — an
/// annotation, or a record pattern naming a non-generic type. Such a lambda
/// grounds a generic call's type variables itself.
pub(crate) fn lambda_param_is_typed(p: &LambdaParam, ctx: &Ctx) -> bool {
    match p.pattern.as_ref().map(Pattern::peel_as) {
        Some(Pattern::Record { type_name, .. }) => !pattern_param_is_generic(type_name, ctx),
        _ => p.type_ref.is_some(),
    }
}

pub(crate) fn check_lambda(
    lambda: &LambdaExpr,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let expected_fn = match expected.map(|e| tys.get(e)).as_deref() {
        Some(Ty::Fn { params, ret }) => Some((params.clone(), *ret)),
        _ => None,
    };

    // Establish param types.
    let mut param_tys: Vec<TyId> = Vec::new();
    let mut scope: HashMap<String, TyId> = HashMap::new();
    if let Some((eps, _)) = &expected_fn {
        if eps.len() != lambda.params.len() {
            ctx.errors.push(CompileError::new(
                "bynk.types.lambda_mismatch",
                lambda.span,
                format!(
                    "this lambda takes {} parameter(s), but a function of {} parameter(s) is expected",
                    lambda.params.len(),
                    eps.len()
                ),
            ));
            return None;
        }
        for (p, ep) in lambda.params.iter().zip(eps) {
            let ty = match &p.type_ref {
                Some(tr) => {
                    // #712: report an unknown annotation type instead of the
                    // bare `?` silently dropping the lambda in a handler body.
                    let annotated = resolve_expr_type_ref(tr, ctx)?;
                    if !compatible(*ep, annotated, tys) {
                        ctx.errors.push(CompileError::new(
                            "bynk.types.lambda_mismatch",
                            p.span,
                            format!(
                                "lambda parameter `{}` is annotated `{}`, but `{}` is expected here",
                                if p.is_wildcard() { "_" } else { &p.name.name },
                                annotated.display(tys),
                                ep.display(tys)
                            ),
                        ));
                    }
                    annotated
                }
                None => {
                    // v0.27 (ADR 0056): a param typed from the expected fn
                    // type gets an inferred-type inlay hint at its name.
                    if !p.is_wildcard() && p.pattern.is_none() {
                        ctx.hints
                            .record(p.name.span, format!(": {}", ep.display(tys)));
                    }
                    *ep
                }
            };
            scope.insert(p.name.name.clone(), ty);
            param_tys.push(ty);
        }
    } else {
        let mut missing = false;
        for p in &lambda.params {
            match &p.type_ref {
                Some(tr) => {
                    // #712: report an unknown annotation type instead of the
                    // bare `?` silently dropping the lambda in a handler body.
                    let ty = resolve_expr_type_ref(tr, ctx)?;
                    scope.insert(p.name.name.clone(), ty);
                    param_tys.push(ty);
                }
                // #2712: a record-pattern parameter takes its type from the
                // record it names — as if annotated — unless the record is
                // generic, whose type arguments only an expected function type
                // can supply (a pattern never writes them).
                None if p.pattern.is_some() => {
                    let Some(Pattern::Record { type_name, .. }) =
                        p.pattern.as_ref().map(Pattern::peel_as)
                    else {
                        unreachable!("a pattern parameter is a record pattern");
                    };
                    if pattern_param_is_generic(type_name, ctx) {
                        ctx.errors.push(
                            CompileError::new(
                                "bynk.lambda.unannotated_param",
                                p.span,
                                format!(
                                    "lambda parameter pattern `{} {{ .. }}` needs its type arguments — no function type is expected here to infer them from",
                                    type_name.name
                                ),
                            )
                            .with_note(format!("`{}` is generic; pass the lambda where a function type is expected, or take an annotated name and destructure it with `let` in the body", type_name.name)),
                        );
                        missing = true;
                        continue;
                    }
                    let ty = resolve_expr_type_ref(&TypeRef::Named(type_name.clone()), ctx)?;
                    scope.insert(p.name.name.clone(), ty);
                    param_tys.push(ty);
                }
                None => {
                    ctx.errors.push(
                        CompileError::new(
                            "bynk.lambda.unannotated_param",
                            p.span,
                            format!(
                                "lambda parameter `{}` needs a type annotation — no function type is expected here to infer it from",
                                if p.is_wildcard() { "_" } else { &p.name.name }
                            ),
                        )
                        .with_note("annotate the parameter (e.g. `(x: Int) => …`), or pass the lambda where a function type is expected"),
                    );
                    missing = true;
                }
            }
        }
        if missing {
            return None;
        }
    }

    // v0.31: lambda parameters are in scope over the lambda body.
    for (p, ty) in lambda.params.iter().zip(&param_tys) {
        // #2712: a pattern parameter's hidden binder is not the author's name;
        // the names its pattern binds are recorded by the desugared `let`.
        if !p.is_wildcard() && p.pattern.is_none() {
            ctx.locals.record(
                p.name.name.clone(),
                p.name.span,
                crate::locals::LocalKind::Param,
                ty.display(tys),
                lambda.body.span,
            );
        }
    }

    ctx.push_scope_with(scope);

    // v0.20a generics: an expected return that still carries a *flexible*
    // type variable (pass 2 of inference — the lambda's result is what binds
    // it) is treated as unconstrained: the body types bottom-up and the
    // caller's unify captures the variable. v0.20b: the enclosing generic
    // fn's own type parameters are *rigid* — an expected return of
    // `Option[A]` inside `find[A]`'s body is fully constrained, and the
    // body's `None`/`[]`/`Map.empty()` may infer from it.
    let ret_constrained = expected_fn
        .as_ref()
        .is_some_and(|(_, er)| !contains_flexible_var(*er, &ctx.type_vars, tys));

    // Decide the body's effectfulness BEFORE typing it: the effect gates
    // (`bind_in_pure_context`, `capability_in_pure_context`, the fn-value
    // gate) fire during typing off `ctx.effectful`.
    let body_effectful = match &expected_fn {
        Some((_, er)) if ret_constrained => er.is_effect(tys),
        _ => body_performs_effects(&lambda.body, ctx),
    };

    // Frame swap (save/restore — the capability map and given-tracking stay
    // shared so closures over capabilities work and count as uses).
    let saved_effectful = ctx.effectful;
    let saved_return_ty = ctx.return_ty;
    let saved_return_ty_span = ctx.return_ty_span;
    let saved_agent_state_ty = ctx.agent_state_ty.take();
    let saved_commit_seen = ctx.commit_seen;
    ctx.lambda_depth += 1;
    ctx.effectful = body_effectful;
    ctx.return_ty = match &expected_fn {
        Some((_, er)) if ret_constrained => *er,
        // Placeholder: no diagnostic path can consult it — the pre-scan sets
        // `effectful` whenever a `<-` exists, so `bind_in_pure_context`'s
        // return-type label is unreachable here.
        _ => tys.intern(Ty::Unit),
    };
    ctx.return_ty_span = lambda.span;
    ctx.commit_seen = false;

    let body_expected = match &expected_fn {
        Some((_, er)) if ret_constrained => Some(*er),
        _ => None,
    };
    let body_ty = type_of(&lambda.body, body_expected, ctx);

    ctx.effectful = saved_effectful;
    ctx.return_ty = saved_return_ty;
    ctx.return_ty_span = saved_return_ty_span;
    ctx.agent_state_ty = saved_agent_state_ty;
    ctx.commit_seen = saved_commit_seen;
    ctx.lambda_depth -= 1;
    ctx.pop_scope();

    match expected_fn {
        // Var-bearing expected return: report the actual function type and
        // let the caller's unify bind the variable.
        Some((eps, _)) if !ret_constrained => {
            let bt = body_ty?;
            let ret = if body_effectful && !bt.is_effect(tys) {
                tys.intern(Ty::Effect(bt))
            } else {
                bt
            };
            Some(tys.intern(Ty::Fn { params: eps, ret }))
        }
        Some((eps, er)) => {
            if let Some(bt) = body_ty.as_ref() {
                // A pure body against an effectful expected return auto-lifts
                // (the emitter's async arrow realises the lifted Promise).
                let lifted = maybe_auto_lift(Some(*bt), Some(er), tys).unwrap_or(*bt);
                if !compatible(lifted, er, tys) {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.lambda_mismatch",
                        lambda.body.span,
                        format!(
                            "lambda body has type `{}`, but `{}` is expected",
                            bt.display(tys),
                            er.display(tys)
                        ),
                    ));
                    return None;
                }
            }
            Some(tys.intern(Ty::Fn {
                params: eps,
                ret: er,
            }))
        }
        None => {
            let bt = body_ty?;
            let ret = if body_effectful && !bt.is_effect(tys) {
                tys.intern(Ty::Effect(bt))
            } else {
                bt
            };
            Some(tys.intern(Ty::Fn {
                params: param_tys,
                ret,
            }))
        }
    }
}

/// v0.20a: the syntactic pre-scan deciding a lambda's effectfulness in an
/// unconstrained position, run after the lambda's params are in scope and
/// before typing. True on: an `<-` bind; a capability static-call; a cross-context service call
/// (#5061); a call on a scope binding or named function whose type/signature returns `Effect`;
/// `Effect.pure`; the effect terminals (`forEach`, `traverse` and the rest of the family). Does **not** descend into nested lambdas — an inner
/// lambda's effects are its own.
fn body_performs_effects(e: &Expr, ctx: &Ctx) -> bool {
    fn block_performs(b: &Block, ctx: &Ctx) -> bool {
        for s in &b.statements {
            match s {
                Statement::EffectLet(_) => return true,
                Statement::Let(l) => {
                    if body_performs_effects(&l.value, ctx) {
                        return true;
                    }
                }
                Statement::Expect(a) => {
                    if body_performs_effects(&a.value, ctx) {
                        return true;
                    }
                }
                Statement::Do(_) => return true,
                Statement::Assign(a) => {
                    if body_performs_effects(&a.value, ctx) {
                        return true;
                    }
                }
                // #2137: moving the harness clock is an effect on the case.
                Statement::Advance(_) => return true,
                // #5157: writing a record into an instance's storage is an effect on the case.
                Statement::Seed(_) => return true,
                // #5733: so is running a timer.
                Statement::Fire(_) => return true,
                Statement::Par(_) => return true,
            }
        }
        body_performs_effects(&b.tail, ctx)
    }
    match &e.kind {
        ExprKind::Lambda(_) => false,
        // Slice C: `Wire(<String>)` wraps a pure string literal — never effectful.
        ExprKind::Wire(inner) => body_performs_effects(inner, ctx),
        // v0.43: an interpolated string is effectful iff one of its holes is.
        ExprKind::InterpStr(parts) | ExprKind::HtmlLit(parts) | ExprKind::SqlLit(parts) => parts
            .iter()
            .any(|part| matches!(part, InterpPart::Hole(hole) if body_performs_effects(hole, ctx))),
        ExprKind::Block(b) => block_performs(b, ctx),
        ExprKind::EffectPure(_) => true,
        // A capability operation call (`Cap.op(…)`) or `Effect.pure` shape.
        ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            if let ExprKind::Ident(id) = &receiver.kind
                && ctx.caps.capabilities.contains_key(&id.name)
            {
                return true;
            }
            // #5061: a cross-context service call (`polls.cast(…)`) yields an `Effect`, like a
            // capability call (spec §5.5 treats the two alike).
            if super::calls::cross_context_prefix(receiver, ctx).is_some() {
                return true;
            }
            // v0.20b: the effectful kernel fold returns `Effect[Acc]`.
            // Detected by name (the pre-scan is syntactic); a false positive
            // only *permits* effect syntax — a pure body still types pure.
            // v0.146 (ADR 0170): `forEach` (List/Query) is likewise an effect
            // terminal returning `Effect[()]`; v0.147 (ADR 0171): so is the
            // parallel `parTraverse`; v0.148 (ADR 0172): so are the collect-all
            // `traverseAll`/`parTraverseAll`; #5061: so is the plain sequential `traverse`, which
            // a lambda body can be (`xs.traverse((i) => ys.traverse(…))`).
            if matches!(
                method.name.as_str(),
                FOLD_EFF
                    | FOR_EACH
                    | PAR_FOR_EACH
                    | TRAVERSE
                    | PAR_TRAVERSE
                    | TRAVERSE_ALL
                    | PAR_TRAVERSE_ALL
                    | TRAVERSE_TRY
                    | PAR_TRAVERSE_TRY
                    | "parForEachWith"
                    | "parTraverseWith"
                    | "parTraverseAllWith"
                    | "parTraverseTryWith"
            ) {
                return true;
            }
            body_performs_effects(receiver, ctx)
                || args.iter().any(|a| body_performs_effects(a, ctx))
        }
        ExprKind::Call { name, args, .. } => {
            if let Some(f) = ctx.lookup(&name.name)
                && let Ty::Fn { ret, .. } = &*ctx.tys.get(f)
                && ret.is_effect(ctx.tys)
            {
                return true;
            }
            if let Some(f) = ctx.input.fns.get(&name.name)
                && matches!(f.return_type, TypeRef::Effect(..))
            {
                return true;
            }
            args.iter().any(|a| body_performs_effects(a, ctx))
        }
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            body_performs_effects(cond, ctx)
                || block_performs(then_block, ctx)
                || block_performs(else_block, ctx)
        }
        // #1800: a guard runs like any arm body, so an effect in one (`if x > 0
        // { let t <- Clock.now(); true } …`) makes the lambda effectful too.
        ExprKind::Match { discriminant, arms } => {
            body_performs_effects(discriminant, ctx)
                || arms.iter().any(|a| {
                    a.guard
                        .as_ref()
                        .is_some_and(|g| body_performs_effects(g, ctx))
                        || match &a.body {
                            MatchBody::Expr(e) => body_performs_effects(e, ctx),
                            MatchBody::Block(b) => block_performs(b, ctx),
                        }
                })
        }
        ExprKind::BinOp(_, l, r) => body_performs_effects(l, ctx) || body_performs_effects(r, ctx),
        ExprKind::UnaryOp(_, i)
        | ExprKind::Paren(i)
        | ExprKind::Ok(i)
        | ExprKind::Err(i)
        | ExprKind::Some(i)
        | ExprKind::Question(i)
        | ExprKind::Expect(i) => body_performs_effects(i, ctx),
        // #1706: a fault claim awaits its call — always an effect.
        ExprKind::Faults(_) => true,
        ExprKind::RecordConstruction { fields, .. } => fields.iter().any(|f| {
            f.value
                .as_ref()
                .is_some_and(|v| body_performs_effects(v, ctx))
        }),
        ExprKind::AnonRecord { fields, .. } => fields.iter().any(|f| {
            f.value
                .as_ref()
                .is_some_and(|v| body_performs_effects(v, ctx))
        }),
        ExprKind::RecordSpread {
            base, overrides, ..
        } => {
            body_performs_effects(base, ctx)
                || overrides.iter().any(|f| {
                    f.value
                        .as_ref()
                        .is_some_and(|v| body_performs_effects(v, ctx))
                })
        }
        ExprKind::FieldAccess { receiver, .. } => body_performs_effects(receiver, ctx),
        ExprKind::Is { value, .. } => body_performs_effects(value, ctx),
        ExprKind::Val { args, .. } => args.iter().any(|a| body_performs_effects(a, ctx)),
        ExprKind::ListLit(elems, ..) => elems.iter().any(|e| body_performs_effects(e, ctx)),
        // v0.117: observations and `trace` read the recorded call log — the
        // recording rides the *real* capability calls elsewhere in the body; the
        // observation expression itself performs no effect.
        ExprKind::Observation(_) | ExprKind::Trace { .. } => false,
        ExprKind::Ident(_)
        | ExprKind::IntLit { .. }
        | ExprKind::FloatLit { .. }
        | ExprKind::DecimalLit { .. }
        | ExprKind::DurationLit { .. }
        | ExprKind::StrLit(..)
        | ExprKind::BoolLit(_)
        | ExprKind::None
        | ExprKind::UnitLit => false,
    }
}

/// #3344: the sum a bare variant name builds. One sum in scope declaring the
/// name is it; when several do (two enums of one consumed unit sharing
/// `Failed`, say), the expected type picks the one it names, so
/// `let e: MailError = Failed("x")`, `Err(Failed("x"))` in a body returning
/// `Result[_, MailError]`, and a `stub`'s value for an operation returning
/// one all build `MailError.Failed`. With no deciding expected type there is
/// no owner, and the caller reports [`ambiguous_variant_error`]: a shared
/// name is never resolved by picking one of its owners.
pub(crate) fn variant_owner<'a, D: AsRef<TypeDecl>>(
    owners: &[&'a D],
    expected: Option<TyId>,
    tys: &Types,
) -> Option<&'a D> {
    if let [only] = owners {
        return Some(only);
    }
    let mut exp = expected?;
    // #3752 (§12): a body returning `Effect[T]` is checked against it, and a
    // variant is never itself an `Effect`, so the sum it names is `T`'s. Without
    // this, `bynk`'s `PassThrough.Forward` would make an email handler's bare
    // `Forward` ambiguous beside `EmailVerdict.Forward`.
    if let Ty::Effect(inner) = &*tys.get(exp) {
        exp = *inner;
    }
    let Ty::Named { name, .. } = &*tys.get(exp) else {
        return None;
    };
    owners
        .iter()
        .copied()
        .find(|o| (*o).as_ref().name.name == *name)
}

/// #3536: the sum an expected type names, when it is one a braced `consumes`
/// leaves out (`unselected`) and it declares the bare variant `name`. The
/// expected type settles it as it settles #3344's shared names, so a name that
/// resolves, to be reported as `bynk.consumes.type_not_selected` (with its fix),
/// builds the sum the position asks for, even when a sum in scope shares the variant.
pub(crate) fn left_out_variant_owner<'a>(
    name: &str,
    types: &'a std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
    unselected: &std::collections::HashSet<String>,
    expected: Option<TyId>,
    tys: &Types,
) -> Option<&'a std::sync::Arc<TypeDecl>> {
    let Ty::Named { name: want, .. } = &*tys.get(expected?) else {
        return None;
    };
    types.get(want).filter(|t| {
        (unselected.contains(want) || crate::resolver::is_prelude_type(t))
            && matches!(&t.body, TypeBody::Sum(s) if s.variants.iter().any(|v| v.name.name == name))
    })
}

/// `bynk.resolve.ambiguous_variant`: a bare variant name several sums in scope
/// declare, with no expected type to pick one (#1662, #3344). Names every
/// owner, sorted, so the suggested qualification can be copied.
pub(crate) fn ambiguous_variant_error<D: AsRef<TypeDecl>>(
    variant: &str,
    span: Span,
    owners: &[&D],
    called: bool,
) -> CompileError {
    let mut names: Vec<&str> = owners
        .iter()
        .map(|o| (*o).as_ref().name.name.as_str())
        .collect();
    names.sort_unstable();
    let args = if called { "(...)" } else { "" };
    let forms = names
        .iter()
        .map(|n| format!("`{n}.{variant}{args}`"))
        .collect::<Vec<_>>()
        .join(" or ");
    CompileError::new(
        "bynk.resolve.ambiguous_variant",
        span,
        format!(
            "the variant name `{variant}` is declared on multiple sum types ({}) — qualify it as {forms}",
            names
                .iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )
    .with_note(
        "the expected type here names none of these sums; an annotated `let`, a \
         parameter, a return type or a `stub`'s operation naming one would pick it",
    )
}

/// #593: the type of a payload-less variant (`Nil`, or `Opt.Nil`). For a
/// non-generic sum this is just the named type. For a generic sum the variant
/// carries no arguments to infer from, so the binding's expected type is the
/// only ground — `let o: Opt[Int] = Nil`. With no such expectation the type
/// arguments are uninferable.
pub(crate) fn nullary_variant_ty(
    owner: &TypeDecl,
    variant_name: &str,
    span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    if reject_rebrand_construction(&owner.name.name, span, ctx)
        || super::call_outcome::reject_outcome_construction(&owner.name.name, span, ctx)
    {
        return None;
    }
    if owner.type_params.is_empty() {
        return Some(named_ty(owner, tys));
    }
    if let Some(exp) = expected
        && let Ty::Named { name, args, .. } = &*tys.get(exp)
        && *name == owner.name.name
        && args.len() == owner.type_params.len()
        && !args.iter().any(|a| contains_var(*a, tys))
    {
        return Some(named_ty_with_args(owner, args.clone(), tys));
    }
    ctx.errors.push(
        CompileError::new(
            "bynk.generics.uninferable_type_arg",
            span,
            format!(
                "cannot infer the type argument(s) of generic type `{}` from payload-less variant `{}`",
                owner.name.name, variant_name
            ),
        )
        .with_note("annotate the binding so the type argument is known — `let x: Name[T] = …`"),
    );
    None
}

pub(crate) fn check_variant_construction(
    owner: &TypeDecl,
    variant_name: &str,
    args: &[Expr],
    span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let TypeBody::Sum(s) = &owner.body else {
        return None;
    };
    if reject_rebrand_construction(&owner.name.name, span, ctx)
        || super::call_outcome::reject_outcome_construction(&owner.name.name, span, ctx)
    {
        return None;
    }
    let variant = s.variants.iter().find(|v| v.name.name == variant_name)?;
    if variant.payload.len() != args.len() {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.variant_arity",
                span,
                format!(
                    "variant `{}` of `{}` expects {} argument(s), but {} given",
                    variant_name,
                    owner.name.name,
                    variant.payload.len(),
                    crate::arity_text::count_given(args.len())
                ),
            )
            .with_label(variant.span, "variant declared here"),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return None;
    }

    // #3519: an `Edit`'s attribute names are literals, and the unsafe ones are refused.
    super::rewriter::check_edit_variant(owner, variant_name, args, ctx);

    // #593: a generic sum infers its type arguments from the variant's payload
    // arguments, argument-directed exactly as a generic record infers from its
    // field values (`check_record_construction`). A payload-less or otherwise
    // under-determined variant leans on the binding's expected type — the same
    // pressure valve records use. Non-generic sums take the simple path below.
    if !owner.type_params.is_empty() {
        let vars: HashSet<String> = owner
            .type_params
            .iter()
            .map(|p| p.name.name.clone())
            .collect();
        let mut subst: HashMap<String, TyId> = HashMap::new();
        // Seed from an expected `Name[…]` of this same sum, so `let o: Opt[Int]
        // = Nil` (or an under-determined variant) grounds the arguments.
        if let Some(exp) = expected
            && let Ty::Named {
                name, args: eargs, ..
            } = &*tys.get(exp)
            && *name == owner.name.name
            && eargs.len() == owner.type_params.len()
        {
            subst = type_param_subst(owner, eargs);
        }
        // Pass 1: type each argument once, binding parameters only from fully
        // ground actuals (a `None`/empty list adopting `Var(T)` from the
        // expected type carries no information — mirrors the record rule).
        let mut typed: Vec<(&VariantField, Option<TyId>, Option<TyId>, Span)> = Vec::new();
        for (field, arg) in variant.payload.iter().zip(args.iter()) {
            let pattern = resolve_type_ref_in(&field.type_ref, &ctx.input.types, &vars, tys);
            let expected_now = pattern.map(|p| substitute(p, &subst, tys));
            let actual = type_of(arg, expected_now, ctx);
            if let (Some(pat), Some(act)) = (pattern, actual)
                && !contains_var(act, tys)
            {
                unify(pat, act, &mut subst, tys);
            }
            typed.push((field, pattern, actual, arg.span));
        }
        // Ground the type arguments; an unbound (or still-var-bearing) parameter
        // is uninferable — the binding's type is the pressure valve.
        let mut inferred = Vec::new();
        let mut uninferable = Vec::new();
        for p in &owner.type_params {
            match subst.get(&p.name.name) {
                Some(t) if !contains_var(*t, tys) => inferred.push(*t),
                _ => uninferable.push(p.name.name.clone()),
            }
        }
        if !uninferable.is_empty() {
            ctx.errors.push(
                CompileError::new(
                    "bynk.generics.uninferable_type_arg",
                    span,
                    format!(
                        "cannot infer type parameter{} {} of generic type `{}` from variant `{}`",
                        if uninferable.len() == 1 { "" } else { "s" },
                        uninferable
                            .iter()
                            .map(|n| format!("`{n}`"))
                            .collect::<Vec<_>>()
                            .join(", "),
                        owner.name.name,
                        variant_name,
                    ),
                )
                .with_note(
                    "annotate the binding so the type argument is known — `let x: Name[T] = …`",
                ),
            );
            return None;
        }
        // Pass 2: compatibility per payload field against the substituted type.
        let mut ok = true;
        for (i, (field, pattern, actual, aspan)) in typed.into_iter().enumerate() {
            if let (Some(pat), Some(act)) = (pattern, actual) {
                let expected_ty = substitute(pat, &subst, tys);
                let actual_ty = substitute(act, &subst, tys);
                if !contains_var(expected_ty, tys)
                    && !contains_var(actual_ty, tys)
                    && !compatible(actual_ty, expected_ty, tys)
                {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.variant_payload_mismatch",
                        aspan,
                        format!(
                            "argument {} to variant `{}` has type `{}`, but field `{}` expects `{}`",
                            i + 1,
                            variant_name,
                            actual_ty.display(tys),
                            field.name.name,
                            expected_ty.display(tys)
                        ),
                    ));
                    ok = false;
                }
            } else {
                ok = false;
            }
        }
        if !ok {
            return None;
        }
        // #3958: an inferred instantiation holds the type's declared bounds.
        if !super::applied_bounds::check_applied_ty_bounds(owner, &inferred, span, ctx) {
            return None;
        }
        return Some(named_ty_with_args(owner, inferred, tys));
    }

    let mut ok = true;
    for (i, (field, arg)) in variant.payload.iter().zip(args.iter()).enumerate() {
        let expected = resolve_type_ref(&field.type_ref, &ctx.input.types, tys);
        let actual = type_of(arg, expected, ctx);
        let (Some(actual), Some(expected)) = (actual, expected) else {
            ok = false;
            continue;
        };
        if !compatible(actual, expected, tys) {
            super::sql_decimal_param::push_payload_mismatch(
                ctx.errors,
                (arg, i, variant_name, &field.name.name),
                (actual, expected),
                tys,
            );
            ok = false;
        }
    }
    if !ok {
        return None;
    }
    Some(named_ty(owner, tys))
}

pub(crate) fn check_if(
    cond: &Expr,
    then_block: &Block,
    else_block: &Block,
    if_span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let cond_ty = type_of(cond, Some(tys.intern(Ty::Base(BaseType::Bool))), ctx);
    if let Some(c) = &cond_ty
        && c.base(tys) != Some(BaseType::Bool)
    {
        ctx.errors.push(CompileError::new(
            "bynk.types.if_non_bool_cond",
            cond.span,
            format!(
                "`if` condition must have type `Bool`, but has type `{}`",
                c.display(tys)
            ),
        ));
    }
    super::option_discard::lint_if(cond, then_block, else_block, ctx);
    // `is` bindings in the condition flow into the then-branch. This runs
    // after `type_of(cond)` above so the memoised collector sees populated
    // `expr_types`; collecting before type-checking would cache empties.
    let bindings = collect_is_bindings(cond, ctx);
    record_is_locals(cond, true, then_block.span, ctx);
    ctx.push_scope();
    for (name, ty) in bindings {
        ctx.bind(name, ty);
    }
    let then_ty = type_of_block(then_block, expected, ctx);
    ctx.pop_scope();
    // v0.146 (ADR 0170): an `if` with no `else` carries a synthesised `{ () }`
    // else-branch. It is legal only when the then-branch is unit (`()` or
    // `Effect[()]`) — the missing else defaults to `()`, so a valued branch
    // would have no matching value. The synthesised block is typed against the
    // then-branch's type so its `()` lifts to `Effect[()]` when needed.
    if else_block.is_synth_unit() {
        // #2620: a guard that only faults (`if n < 0 { unreachable("…") }`) has
        // the bottom type; the `if` is `()` on the path where it is not taken.
        if let Some(t) = then_ty
            && matches!(&*tys.get(t), Ty::Never)
        {
            let unit = tys.intern(Ty::Unit);
            let _ = type_of_block(else_block, Some(unit), ctx);
            return Some(unit);
        }
        if let Some(t) = then_ty {
            let is_unit = matches!(&*tys.get(t), Ty::Unit)
                || matches!(&*tys.get(t), Ty::Effect(inner) if matches!(&*tys.get(*inner), Ty::Unit));
            if !is_unit {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.if_without_else_requires_unit",
                        if_span,
                        format!(
                            "an `if` with no `else` must produce `()` or `Effect[()]`, but its branch has type `{}`",
                            t.display(tys)
                        ),
                    )
                    .with_label(
                        then_block.tail.span,
                        format!("this branch has type `{}`", t.display(tys)),
                    )
                    .with_note(
                        "add an `else` branch to produce a value, or make the branch a unit effect",
                    ),
                );
                return None;
            }
        }
        let else_ty = type_of_block(else_block, then_ty, ctx);
        return match (then_ty, else_ty) {
            (Some(t), Some(_)) => Some(t),
            _ => None,
        };
    }
    // #1654: the bindings the condition's *falsity* proves are in scope in the
    // else-branch (`if !(o is Some(v)) { 0 } else { v }`, type-system §2.3.6).
    let else_bindings = collect_is_bindings_when(cond, false, ctx);
    record_is_locals(cond, false, else_block.span, ctx);
    ctx.push_scope();
    for (name, ty) in else_bindings {
        ctx.bind(name, ty);
    }
    let else_ty = type_of_block(else_block, expected, ctx);
    ctx.pop_scope();
    match (then_ty, else_ty) {
        (Some(t), Some(e)) => match join_ty(t, e, tys) {
            Some(joined) => Some(joined),
            None => {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.if_branch_mismatch",
                        if_span,
                        format!(
                            "`if` branches produce different types: `{}` and `{}`",
                            t.display(tys),
                            e.display(tys)
                        ),
                    )
                    .with_label(
                        then_block.tail.span,
                        format!("then-branch has type `{}`", t.display(tys)),
                    )
                    .with_label(
                        else_block.tail.span,
                        format!("else-branch has type `{}`", e.display(tys)),
                    )
                    .with_note(
                        "both branches of an `if` must join to a common type — a refined type and its base agree at the base",
                    ),
                );
                None
            }
        },
        _ => None,
    }
}

/// Whether a `Some`/`Ok`/`Err` payload is still handed an expected type that
/// mentions a flexible variable: one that can only be typed from context, or a
/// lambda, whose parameters read their types off the expected `Fn` type
/// (`Some(x => x + 1)` against `Option[(Int) -> T]`).
fn keeps_flexible_context(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Lambda { .. } => true,
        ExprKind::Paren(inner) => keeps_flexible_context(inner),
        _ => needs_expected_type(e),
    }
}

/// #3987: [`needs_expected_type`], also true for a bare variant name that
/// several sums in scope declare (`Failed`, `Failed("down")`), alone or inside
/// a `Some(…)`, a parenthesis or the first element of a list literal: only the
/// other operand's type can pick its owner.
fn needs_expected_type_in(e: &Expr, ctx: &Ctx) -> bool {
    let shared = |name: &str| {
        let owners = crate::resolver::bare_variant_owners(
            name,
            &ctx.input.types,
            &ctx.input.unselected_types,
        );
        // #3955, #4231: a prelude sum shares its variants' names with a sum of the
        // author's own, and only the context says which is meant.
        let beside_prelude = ctx.input.types.values().any(|o| {
            crate::resolver::is_prelude_type(o)
                && matches!(&o.body, TypeBody::Sum(s) if s.variants.iter().any(|v| v.name.name == name))
                && owners.iter().any(|t| !crate::resolver::is_prelude_type(t))
        });
        owners.len() > 1 || beside_prelude
    };
    match &e.kind {
        ExprKind::Ident(id) => shared(&id.name) || needs_expected_type(e),
        ExprKind::Call { name, .. } => shared(&name.name) || needs_expected_type(e),
        ExprKind::Some(inner) | ExprKind::Paren(inner) => needs_expected_type_in(inner, ctx),
        ExprKind::ListLit(items, ..) => items
            .first()
            .is_none_or(|first| needs_expected_type_in(first, ctx)),
        _ => needs_expected_type(e),
    }
}

/// #1659: an expression whose type comes only from its context: a bare
/// `None`, an `Ok(…)`/`Err(…)` (the other type parameter is unknown), an
/// empty list literal, or a `Some(…)`/list whose payload/first element is one
/// of these. `Some(1)` and `[1]` type themselves (review of #1696), so
/// `None == Some(1)` and `[] == [1]` take their type from that side.
pub(crate) fn needs_expected_type(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::None | ExprKind::Ok(_) | ExprKind::Err(_) => true,
        ExprKind::Some(inner) => needs_expected_type(inner),
        ExprKind::ListLit(items, ..) => items.first().is_none_or(needs_expected_type),
        ExprKind::Paren(inner) => needs_expected_type(inner),
        // #2839 (Decision C): a bare `HttpResult`/`QueueResult` variant
        // (`NotFound`, `BadRequest("…")`, `HttpResult.NotFound`, `Ack`) types
        // itself only from its surroundings — the payload falls back to `()`
        // and a bare `Ack` needs a queue context — so `r == BadRequest("x")`
        // takes `r`'s type. The `()` fallback stays when nothing is inferable.
        ExprKind::Ident(id) => {
            http_variant(&id.name).is_some() || queue_variant(&id.name).is_some()
        }
        ExprKind::Call { name, .. } => {
            http_variant(&name.name).is_some() || queue_variant(&name.name).is_some()
        }
        ExprKind::FieldAccess { receiver, field } => {
            matches!(&receiver.kind, ExprKind::Ident(r) if r.name == HTTP_RESULT && http_variant(&field.name).is_some())
        }
        ExprKind::MethodCall {
            receiver, method, ..
        } => {
            matches!(&receiver.kind, ExprKind::Ident(r) if r.name == HTTP_RESULT && http_variant(&method.name).is_some())
        }
        _ => false,
    }
}

/// What a bare `Ok(...)` needs when its context says nothing about the error type.
const OK_NEEDS_CONTEXT: &str = "`Ok(...)` fixes only the success type, so the error type has to come from context: \
     annotate the binding (`let r: Result[T, E] = Ok(...)`) or declare the \
     enclosing function's return type as `Result[T, E]` or `HttpResult[T]`. \
     When the `Ok` is one branch of a `match` or `if`, annotate the `let` that \
     binds the whole expression (`let r: Result[T, E] = match ... { ... }`): \
     another branch's `Err(...)` does not supply the missing half";

/// The note for an `Ok(...)` around the very value its context expects: an agent's handler that
/// returns `Effect[Summary]` and ends in `Ok(Summary { … })`. Annotating a `Result` would only
/// move the mistake, so it says to drop the `Ok`.
fn plain_value_expected(inner: Option<TyId>, expected: Option<TyId>, ctx: &Ctx) -> Option<String> {
    let tys = ctx.tys;
    let inner = inner?;
    let mut wanted = expected?;
    while let Ty::Effect(t) = &*tys.get(wanted) {
        wanted = *t;
    }
    let known = !contains_flexible_var(wanted, &ctx.type_vars, tys);
    (known && compatible(inner, wanted, tys)).then(|| {
        format!(
            "the type expected here is `{}`, not a `Result`, so leave out the `Ok` and write the value on its own",
            wanted.display(tys)
        )
    })
}

pub(crate) fn check_ok(
    inner: &Expr,
    span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // v0.9: `Ok` is now overloaded between `Result.Ok` and `HttpResult.Ok`.
    // First consult the expected type (propagated from let-annotations, match
    // arms, and the enclosing return type via tail-position auto-lift).
    // #1659: an expected type that settles the question wins outright. A
    // `let r: Result[Int, String] = Ok(1)` in a handler returning
    // `HttpResult[_]` read both the annotation (`Result`) and the return type
    // (`HttpResult`) and reported `ambiguous_constructor`; the enclosing return
    // type is only the fallback when the expected type says neither.
    //
    // One type decides, so `Ok` is never ambiguous: a `Result` builds
    // `Result.Ok`, an `HttpResult` builds `HttpResult.Ok`. The former
    // `bynk.types.ambiguous_constructor` (annotation `Result`, return type
    // `HttpResult`) is withdrawn with it (review of #1696).
    let settles =
        |t: TyId| peel_to_result(t, tys).is_some() || peel_to_http_result(t, tys).is_some();
    let context = expected.filter(|&t| settles(t)).unwrap_or(ctx.return_ty);
    let in_result = peel_to_result(context, tys);
    let in_http = peel_to_http_result(context, tys);
    match (in_result, in_http) {
        (None, Some(t_ty)) => {
            let flexible = contains_flexible_var(t_ty, &ctx.type_vars, tys);
            let given = (!flexible || keeps_flexible_context(inner)).then_some(t_ty);
            let inner_ty = type_of(inner, given, ctx)?;
            if flexible {
                return Some(tys.intern(Ty::HttpResult(inner_ty, None)));
            }
            if !compatible(inner_ty, t_ty, tys) {
                ctx.errors.push(CompileError::new(
                    "bynk.types.ok_value_mismatch",
                    inner.span,
                    format!(
                        "`Ok(...)` value has type `{}`, but the surrounding context expects `HttpResult[{}]`",
                        inner_ty.display(tys),
                        t_ty.display(tys),
                    ),
                ));
                return None;
            }
            Some(tys.intern(Ty::HttpResult(t_ty, None)))
        }
        (Some((t_ty, e_ty)), _) => {
            // As in `check_some`: a flexible expected value type is left for
            // the enclosing call to unify.
            let flexible = contains_flexible_var(t_ty, &ctx.type_vars, tys);
            let given = (!flexible || keeps_flexible_context(inner)).then_some(t_ty);
            let inner_ty = type_of(inner, given, ctx)?;
            if flexible {
                return Some(tys.intern(Ty::Result(inner_ty, e_ty)));
            }
            if !compatible(inner_ty, t_ty, tys) {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.ok_value_mismatch",
                        inner.span,
                        format!(
                            "`Ok(...)` value has type `{}`, but the surrounding context expects `Result[{}, {}]`",
                            inner_ty.display(tys),
                            t_ty.display(tys),
                            e_ty.display(tys)
                        ),
                    )
                    .with_label(ctx.return_ty_span, "context's expected `Result` type"),
                );
                return None;
            }
            Some(tys.intern(Ty::Result(t_ty, e_ty)))
        }
        (None, None) => {
            let inner_ty = type_of(inner, None, ctx);
            let err = CompileError::new(
                "bynk.types.cannot_infer_result_type_params",
                span,
                "cannot infer the type parameter of `Ok(...)`",
            );
            let note = plain_value_expected(inner_ty, expected, ctx)
                .unwrap_or_else(|| OK_NEEDS_CONTEXT.to_string());
            ctx.errors.push(err.with_note(note));
            None
        }
    }
}

/// v0.44: type-check a `QueueResult` variant reference or construction. `Ack`
/// is nullary; `Retry` carries one `String` reason. Non-generic.
pub(crate) fn check_queue_variant(
    span: Span,
    variant: QueueVariant,
    args: &[Expr],
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    match variant.payload {
        QueueVariantPayload::None => {
            if !args.is_empty() {
                ctx.errors.push(CompileError::new(
                    "bynk.types.variant_arity",
                    span,
                    format!(
                        "`QueueResult.{}` takes no arguments, but {} given",
                        variant.name,
                        crate::arity_text::count_given(args.len()),
                    ),
                ));
                return None;
            }
            Some(tys.intern(Ty::QueueResult))
        }
        QueueVariantPayload::Message => {
            if args.len() != 1 {
                ctx.errors.push(CompileError::new(
                    "bynk.types.variant_arity",
                    span,
                    format!(
                        "`QueueResult.{}` expects 1 `String` argument, but {} given",
                        variant.name,
                        crate::arity_text::count_given(args.len()),
                    ),
                ));
                return None;
            }
            let arg_ty = type_of(&args[0], Some(tys.intern(Ty::Base(BaseType::String))), ctx)?;
            if !compatible(arg_ty, tys.intern(Ty::Base(BaseType::String)), tys) {
                ctx.errors.push(CompileError::new(
                    "bynk.types.argument_mismatch",
                    args[0].span,
                    format!(
                        "`QueueResult.{}` expects a `String` reason, but got `{}`",
                        variant.name,
                        arg_ty.display(tys),
                    ),
                ));
                return None;
            }
            Some(tys.intern(Ty::QueueResult))
        }
        QueueVariantPayload::MessageDelay => check_retry_after(span, variant, args, ctx),
    }
}

/// #3881: `RetryAfter(reason, delay)`: a `String` reason and a `Duration` delay. A
/// delay written as a literal must be within Cloudflare's 1 second to 24 hours
/// (`bynk.queue.retry_delay_out_of_range`); a computed delay is rounded up and
/// clamped when the entry settles the message.
fn check_retry_after(
    span: Span,
    variant: QueueVariant,
    args: &[Expr],
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    if args.len() != 2 {
        ctx.errors.push(CompileError::new(
            "bynk.types.variant_arity",
            span,
            format!(
                "`QueueResult.{}` expects a `String` reason and a `Duration` delay, but {} given",
                variant.name,
                crate::arity_text::count_given(args.len()),
            ),
        ));
        return None;
    }
    let want = [
        (tys.intern(Ty::Base(BaseType::String)), "`String` reason"),
        (tys.intern(Ty::Base(BaseType::Duration)), "`Duration` delay"),
    ];
    for (arg, (ty, what)) in args.iter().zip(want) {
        let arg_ty = type_of(arg, Some(ty), ctx)?;
        if !compatible(arg_ty, ty, tys) {
            ctx.errors.push(CompileError::new(
                "bynk.types.argument_mismatch",
                arg.span,
                format!(
                    "`QueueResult.{}` expects a {what}, but got `{}`",
                    variant.name,
                    arg_ty.display(tys),
                ),
            ));
            return None;
        }
    }
    if let ExprKind::DurationLit { millis, .. } = &args[1].kind
        && !(MIN_RETRY_DELAY_MS..=MAX_RETRY_DELAY_MS).contains(millis)
    {
        ctx.errors.push(
            CompileError::new(
                "bynk.queue.retry_delay_out_of_range",
                args[1].span,
                if *millis < MIN_RETRY_DELAY_MS {
                    "this retry delay is under 1 second; write a delay from 1 second to 24 hours"
                } else {
                    "this retry delay is over 24 hours; write a delay from 1 second to 24 hours"
                },
            )
            .with_note(
                "Cloudflare retries a message after a whole number of seconds, at most 24 hours; a delay computed at run time is rounded up and clamped to that range, but a literal outside it is a mistake",
            ),
        );
        return None;
    }
    Some(tys.intern(Ty::QueueResult))
}

/// Cloudflare's range for `msg.retry({ delaySeconds })`: 1 second to 24 hours.
const MIN_RETRY_DELAY_MS: i64 = 1_000;
const MAX_RETRY_DELAY_MS: i64 = 86_400_000;

/// `Streaming(s)` (#4394): the stream body of an `HttpResult`. A route that names the element it streams,
/// `HttpResult[T, E]`, has a body that is exactly a `Stream[E]`; one that names none accepts a
/// `Stream[String]` or a `Stream[SseEvent]`, as it always did. `(expected_t, expected_e)` are the
/// surrounding context's `T` and `E`.
fn check_streaming_variant(
    span: Span,
    variant: HttpVariant,
    args: &[Expr],
    (expected_t, expected_e): (Option<TyId>, Option<TyId>),
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;

    let stream_str = Ty::Stream(tys.intern(Ty::Base(BaseType::String)));
    if args.len() != 1 {
        ctx.errors.push(CompileError::new(
                "bynk.types.variant_arity",
                span,
                format!(
                    "`HttpResult.{}` expects 1 `Stream[String]` or `Stream[SseEvent]` argument, but {} given",
                    variant.name,
                    crate::arity_text::count_given(args.len()),
                ),
            ));
        return None;
    }
    if let Some(element) = expected_e {
        // #4394: the route declares what it streams, `HttpResult[T, E]`: the body is exactly
        // a `Stream[E]`, and a mismatch is a type error.
        let want = tys.intern(Ty::Stream(element));
        let arg_ty = type_of(&args[0], Some(want), ctx)?;
        if !compatible(arg_ty, want, tys) {
            ctx.errors.push(CompileError::new(
                    "bynk.types.argument_mismatch",
                    args[0].span,
                    format!(
                        "`HttpResult.{}` expects a `{}` body, because the route declares `HttpResult[_, {}]`, but got `{}`",
                        variant.name,
                        want.display(tys),
                        element.display(tys),
                        arg_ty.display(tys),
                    ),
                ));
            return None;
        }
    } else {
        let arg_ty = type_of(&args[0], Some(tys.intern(stream_str.clone())), ctx)?;
        if !is_streaming_body(arg_ty, tys.intern(stream_str), tys, ctx) {
            ctx.errors.push(CompileError::new(
                    "bynk.types.argument_mismatch",
                    args[0].span,
                    format!(
                        "`HttpResult.{}` expects a `Stream[String]` or `Stream[SseEvent]` body, but got `{}`",
                        variant.name,
                        arg_ty.display(tys),
                    ),
                ));
            return None;
        }
    }
    let t_ty = expected_t.unwrap_or(tys.intern(Ty::Unit));
    Some(tys.intern(Ty::HttpResult(t_ty, expected_e)))
}

/// #4389: `check_http_variant`, with the two variants that answer a range or conditional read
/// handled first: both are refused off a `GET` route, and `PartialContent` has its own shape.
pub(crate) fn check_http_variant(
    span: Span,
    variant: HttpVariant,
    args: &[Expr],
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    super::partial_content::refuse_off_get(span, variant, ctx);
    if variant.payload == HttpVariantPayload::Partial {
        let expected_t = expected
            .and_then(|t| peel_to_http_result(t, ctx.tys))
            .or_else(|| peel_to_http_result(ctx.return_ty, ctx.tys));
        return super::partial_content::check_partial_content(span, variant, args, expected_t, ctx);
    }
    check_http_variant_inner(span, variant, args, expected, ctx)
}

/// Type-check construction of an `HttpResult[T]` variant (v0.9 §4.3).
///
/// Variants come in six payload shapes:
/// - `Value` (`Ok`, `Created`, `Accepted`) — argument's type is `T`. `T` is
///   taken from the expected type if available; otherwise reported as ambiguous.
/// - `Message` (`BadRequest`, `Conflict`, `TooManyRequests`, `ServerError`, …)
///   — argument must be `String`.
/// - `Location` (`Found`, `SeeOther`, `PermanentRedirect`, …) — argument must
///   be `String`: the redirect target URL, emitted as a `Location` header.
/// - `Streamed` (`Streaming`) — argument must be `Stream[String]` or (#3918)
///   `Stream[SseEvent]`, SSE-framed.
/// - `Raw` (`Raw`) — two arguments, a `Bytes` body then a `String` content-type;
///   the only two-argument shape.
/// - `None` (`NoContent`, `NotFound`, `MethodNotAllowed`, …) — no argument
///   permitted; `T` is taken from the expected type or left inferred.
/// - `RawError` (`RawError`) — three arguments: an `ErrorStatus` name
///   (`Forbidden`, or `ErrorStatus.Forbidden`), a `Bytes` body and a `String`
///   content-type (#2341, L4).
fn check_http_variant_inner(
    span: Span,
    variant: HttpVariant,
    args: &[Expr],
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let expected_t = expected
        .and_then(|t| peel_to_http_result(t, tys))
        .or_else(|| peel_to_http_result(ctx.return_ty, tys));
    // #4394: the streaming element the surrounding `HttpResult[T, E]` declares, from the same context
    // as `T`: the expected type when it is an `HttpResult`, the enclosing return type otherwise.
    let expected_e = peel_to_http_result_element(
        expected
            .filter(|&t| peel_to_http_result(t, tys).is_some())
            .unwrap_or(ctx.return_ty),
        tys,
    );
    match variant.payload {
        HttpVariantPayload::Value => {
            if args.len() != 1 {
                ctx.errors.push(CompileError::new(
                    "bynk.types.variant_arity",
                    span,
                    format!(
                        "`HttpResult.{}` expects 1 argument, but {} given",
                        variant.name,
                        crate::arity_text::count_given(args.len()),
                    ),
                ));
                return None;
            }
            let arg_ty = type_of(&args[0], expected_t, ctx)?;
            let t_ty = match (expected_t, arg_ty) {
                (Some(t), _) => {
                    if !compatible(arg_ty, t, tys) {
                        ctx.errors.push(CompileError::new(
                            "bynk.types.ok_value_mismatch",
                            args[0].span,
                            format!(
                                "`HttpResult.{}` value has type `{}`, but the surrounding context expects `HttpResult[{}]`",
                                variant.name,
                                arg_ty.display(tys),
                                t.display(tys),
                            ),
                        ));
                        return None;
                    }
                    t
                }
                (None, t) => t,
            };
            Some(tys.intern(Ty::HttpResult(t_ty, None)))
        }
        HttpVariantPayload::Message => {
            if args.len() != 1 {
                ctx.errors.push(CompileError::new(
                    "bynk.types.variant_arity",
                    span,
                    format!(
                        "`HttpResult.{}` expects 1 `String` argument, but {} given",
                        variant.name,
                        crate::arity_text::count_given(args.len()),
                    ),
                ));
                return None;
            }
            let arg_ty = type_of(&args[0], Some(tys.intern(Ty::Base(BaseType::String))), ctx)?;
            if !compatible(arg_ty, tys.intern(Ty::Base(BaseType::String)), tys) {
                ctx.errors.push(CompileError::new(
                    "bynk.types.argument_mismatch",
                    args[0].span,
                    format!(
                        "`HttpResult.{}` expects a `String` message, but got `{}`",
                        variant.name,
                        arg_ty.display(tys),
                    ),
                ));
                return None;
            }
            // Inner T is irrelevant for message variants but the type needs
            // a concrete payload. Pick `()` when nothing is known; otherwise
            // use the propagated expected type.
            let t_ty = expected_t.unwrap_or(tys.intern(Ty::Unit));
            Some(tys.intern(Ty::HttpResult(t_ty, None)))
        }
        HttpVariantPayload::Location => {
            if args.len() != 1 {
                ctx.errors.push(CompileError::new(
                    "bynk.types.variant_arity",
                    span,
                    format!(
                        "`HttpResult.{}` expects 1 `String` location argument, but {} given",
                        variant.name,
                        crate::arity_text::count_given(args.len()),
                    ),
                ));
                return None;
            }
            let arg_ty = type_of(&args[0], Some(tys.intern(Ty::Base(BaseType::String))), ctx)?;
            if !compatible(arg_ty, tys.intern(Ty::Base(BaseType::String)), tys) {
                ctx.errors.push(CompileError::new(
                    "bynk.types.argument_mismatch",
                    args[0].span,
                    format!(
                        "`HttpResult.{}` expects a `String` location URL, but got `{}`",
                        variant.name,
                        arg_ty.display(tys),
                    ),
                ));
                return None;
            }
            // A redirect carries no body; inner T is irrelevant, so fall back
            // to the propagated expected type or `()`.
            let t_ty = expected_t.unwrap_or(tys.intern(Ty::Unit));
            Some(tys.intern(Ty::HttpResult(t_ty, None)))
        }
        // v0.101 (real-time track slice 1): `Streaming(s)` carries a stream body, SSE-framed at the
        // boundary (#4394: exactly a `Stream[E]` when the route names `E`). Like the redirect and
        // message shapes, the JSON body parameter `T` is irrelevant.
        HttpVariantPayload::Streamed => {
            check_streaming_variant(span, variant, args, (expected_t, expected_e), ctx)
        }
        // v0.111: `Raw(body, contentType)` — the first two-argument shape. The
        // body is a `Bytes` written straight into the response; the content-type
        // is any `String`, unvalidated (opaque, ADR 0143 D3). The JSON body
        // parameter `T` is irrelevant, as for the redirect/message/stream shapes.
        // `RawCreated(body, contentType)` (#2403, L6) shares the shape at 201.
        // `RawTagged(body, contentType, etag)` (caching raw responses) adds the
        // handler's entity tag, a `String` validated at run time, not here: it is
        // usually built from a value (a hash, an object's `etag`).
        HttpVariantPayload::Raw | HttpVariantPayload::RawTagged => {
            let tagged = variant.payload == HttpVariantPayload::RawTagged;
            let (arity, shape) = if tagged {
                (
                    3,
                    "3 arguments (a `Bytes` body, a `String` content-type and a `String` entity tag)",
                )
            } else {
                (
                    2,
                    "2 arguments (a `Bytes` body and a `String` content-type)",
                )
            };
            if args.len() != arity {
                ctx.errors.push(CompileError::new(
                    "bynk.types.variant_arity",
                    span,
                    format!(
                        "`HttpResult.{}` expects {shape}, but {} given",
                        variant.name,
                        crate::arity_text::count_given(args.len()),
                    ),
                ));
                return None;
            }
            let bytes = tys.intern(Ty::Base(BaseType::Bytes));
            let string = tys.intern(Ty::Base(BaseType::String));
            let expected = [
                (bytes, "a `Bytes` body"),
                (string, "a `String` content-type"),
                (string, "a `String` entity tag"),
            ];
            for (arg, (want, what)) in args.iter().zip(expected) {
                let got = type_of(arg, Some(want), ctx)?;
                if !compatible(got, want, tys) {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.argument_mismatch",
                        arg.span,
                        format!(
                            "`HttpResult.{}` expects {what}, but got `{}`",
                            variant.name,
                            got.display(tys),
                        ),
                    ));
                    return None;
                }
            }
            let t_ty = expected_t.unwrap_or(tys.intern(Ty::Unit));
            Some(tys.intern(Ty::HttpResult(t_ty, None)))
        }
        // K-streams (#2623): `RawStreamed(body, contentType)` — `Raw`'s shape
        // with a `Stream[Bytes]` body, streamed into the response.
        HttpVariantPayload::RawStreamed => {
            if args.len() != 2 {
                ctx.errors.push(CompileError::new(
                    "bynk.types.variant_arity",
                    span,
                    format!(
                        "`HttpResult.{}` expects 2 arguments (a `Stream[Bytes]` body and a `String` content-type), but {} given",
                        variant.name,
                        crate::arity_text::count_given(args.len()),
                    ),
                ));
                return None;
            }
            let bytes = tys.intern(Ty::Base(BaseType::Bytes));
            let stream = tys.intern(Ty::Stream(bytes));
            let string = tys.intern(Ty::Base(BaseType::String));
            for (arg, (want, what)) in args.iter().zip([
                (stream, "a `Stream[Bytes]` body"),
                (string, "a `String` content-type"),
            ]) {
                let got = type_of(arg, Some(want), ctx)?;
                if !compatible(got, want, tys) {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.argument_mismatch",
                        arg.span,
                        format!(
                            "`HttpResult.{}` expects {what}, but got `{}`",
                            variant.name,
                            got.display(tys),
                        ),
                    ));
                    return None;
                }
            }
            let t_ty = expected_t.unwrap_or(tys.intern(Ty::Unit));
            Some(tys.intern(Ty::HttpResult(t_ty, None)))
        }
        // #2341 (L4): `RawError(status, body, contentType)`. The status is an
        // `ErrorStatus` name — one of the vocabulary's own 4xx/5xx variant
        // names, bare or qualified — resolved here to its number, so it is read
        // syntactically and never typed as an expression (a bare `Forbidden`
        // would otherwise be the `HttpResult` value).
        HttpVariantPayload::RawError => {
            if args.len() != 3 {
                ctx.errors.push(CompileError::new(
                    "bynk.types.variant_arity",
                    span,
                    format!(
                        "`HttpResult.{}` expects 3 arguments (an `ErrorStatus`, a `Bytes` body and a `String` content-type), but {} given",
                        variant.name,
                        crate::arity_text::count_given(args.len()),
                    ),
                ));
                // A status name in first place is read, not typed: typing it
                // would add a misleading `error_status_position`.
                for (i, a) in args.iter().enumerate() {
                    if i == 0 && bynk_syntax::ast::raw_error_status(a).is_some() {
                        continue;
                    }
                    let _ = type_of(a, None, ctx);
                }
                return None;
            }
            if bynk_syntax::ast::raw_error_status(&args[0]).is_none() {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.http.raw_error_status",
                        args[0].span,
                        "`RawError`'s status must be an `ErrorStatus` name, such as `Forbidden` or `ErrorStatus.Conflict`".to_string(),
                    )
                    .with_note(format!(
                        "the error statuses are the 4xx and 5xx `HttpResult` variants: {}",
                        HTTP_VARIANTS
                            .iter()
                            .filter(|v| bynk_syntax::ast::error_status(v.name).is_some())
                            .map(|v| format!("`{}` ({})", v.name, v.status))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                );
            }
            let mut ok = true;
            for (a, want, what) in [
                (&args[1], Ty::Base(BaseType::Bytes), "a `Bytes` body"),
                (
                    &args[2],
                    Ty::Base(BaseType::String),
                    "a `String` content-type",
                ),
            ] {
                let want = tys.intern(want);
                let Some(got) = type_of(a, Some(want), ctx) else {
                    ok = false;
                    continue;
                };
                if !compatible(got, want, tys) {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.argument_mismatch",
                        a.span,
                        format!(
                            "`HttpResult.{}` expects {what}, but got `{}`",
                            variant.name,
                            got.display(tys),
                        ),
                    ));
                    ok = false;
                }
            }
            if !ok {
                return None;
            }
            let t_ty = expected_t.unwrap_or(tys.intern(Ty::Unit));
            Some(tys.intern(Ty::HttpResult(t_ty, None)))
        }
        // #3927 (typed HTML, slice 4): `Page(html)` and `PageError(status, html)`. The body is
        // an `Html` and nothing else: no text, no bytes, no content type to choose, so a page is
        // never unescaped markup and never another type's answer.
        HttpVariantPayload::Page | HttpVariantPayload::PageError => {
            super::page::check_page_variant(span, variant, args, expected_t, ctx)
        }
        HttpVariantPayload::None | HttpVariantPayload::Partial => {
            if !args.is_empty() {
                ctx.errors.push(CompileError::new(
                    "bynk.types.variant_arity",
                    span,
                    format!(
                        "`HttpResult.{}` takes no arguments, but {} given",
                        variant.name,
                        crate::arity_text::count_given(args.len()),
                    ),
                ));
                return None;
            }
            let t_ty = expected_t.unwrap_or(tys.intern(Ty::Unit));
            Some(tys.intern(Ty::HttpResult(t_ty, None)))
        }
    }
}

pub(crate) fn check_err(
    inner: &Expr,
    span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // Unlike `Ok`, `Err` has no `HttpResult` overload, so it only asks for a
    // surrounding `Result`: the expected type's if it is one, else the return
    // type's (`surrounding_result`). The same preference as `check_ok`'s, without
    // the `HttpResult` arm.
    let surrounding = surrounding_result(expected, ctx.return_ty, tys);
    let expected_e = surrounding.as_ref().map(|(_, e)| *e);
    let flexible_e = expected_e.is_some_and(|e| contains_flexible_var(e, &ctx.type_vars, tys));
    let given = expected_e.filter(|_| !flexible_e || keeps_flexible_context(inner));
    let inner_ty = type_of(inner, given, ctx)?;
    match surrounding {
        Some((t_ty, _)) if flexible_e => Some(tys.intern(Ty::Result(t_ty, inner_ty))),
        Some((t_ty, e_ty)) => {
            if !compatible(inner_ty, e_ty, tys) {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.err_value_mismatch",
                        inner.span,
                        format!(
                            "`Err(...)` value has type `{}`, but the surrounding context expects `Result[{}, {}]`",
                            inner_ty.display(tys),
                            t_ty.display(tys),
                            e_ty.display(tys)
                        ),
                    )
                    .with_label(ctx.return_ty_span, "context's expected `Result` type"),
                );
                return None;
            }
            Some(tys.intern(Ty::Result(t_ty, e_ty)))
        }
        None => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.cannot_infer_result_type_params",
                    span,
                    "cannot infer the value type parameter of `Err(...)`",
                )
                .with_note(
                    "`Err(...)` fixes only the error type, so the success type has to come from context: \
                     annotate the binding (`let r: Result[T, E] = Err(...)`) or declare the \
                     enclosing function's return type as `Result[T, E]`. \
                     When the `Err` is one branch of a `match` or `if`, annotate the `let` that \
                     binds the whole expression (`let r: Result[T, E] = match ... { ... }`): \
                     another branch's `Ok(...)` does not supply the missing half"
                ),
            );
            None
        }
    }
}

pub(crate) fn check_some(
    inner: &Expr,
    _span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let expected_inner = expected
        .and_then(|t| peel_to_option(t, tys))
        .or_else(|| peel_to_option(ctx.return_ty, tys));
    // An expected inner type still mentioning a flexible variable of an
    // enclosing generic call (`size([None, Some(1)])` against
    // `List[Option[T]]`) carries nothing yet: type the value bottom-up and let
    // the call unify `T` from the result.
    // A payload that only takes its type from context (`Some(None)`) still
    // gets the flexible expected type; it is just not compared afterwards.
    let flexible = expected_inner.is_some_and(|t| contains_flexible_var(t, &ctx.type_vars, tys));
    let given = expected_inner.filter(|_| !flexible || keeps_flexible_context(inner));
    let inner_ty = type_of(inner, given, ctx)?;
    if let Some(exp) = &expected_inner
        && !flexible
        && !compatible(inner_ty, *exp, tys)
    {
        ctx.errors.push(CompileError::new(
            "bynk.types.some_value_mismatch",
            inner.span,
            format!(
                "`Some(...)` value has type `{}`, but the surrounding context expects `Option[{}]`",
                inner_ty.display(tys),
                exp.display(tys)
            ),
        ));
        return None;
    }
    Some(tys.intern(Ty::Option(inner_ty)))
}

pub(crate) fn check_none(span: Span, expected: Option<TyId>, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    if let Some(t) = expected.and_then(|t| peel_to_option(t, tys)) {
        return Some(tys.intern(Ty::Option(t)));
    }
    if let Some(t) = peel_to_option(ctx.return_ty, tys) {
        return Some(tys.intern(Ty::Option(t)));
    }
    let mut err =
        CompileError::new(
            "bynk.types.cannot_infer_option_type_param",
            span,
            "cannot infer the value type of `None`",
        )
        .with_note(
            "add an annotation (`let x: Option[T] = None`) or use `None` where the context expects an `Option`",
        );
    // #4996: a lambda's expression body has no place for the annotation, so the `let` goes on its
    // own line in a block body.
    if ctx.lambda_depth > 0 {
        err = err.with_note(
            "inside a lambda, make the body a block and put `let none: Option[T] = None` on its \
             own line, then use `none` where the `None` was: \
             `xs.map((x) => { let none: Option[T] = None … })`. There is no inline form yet",
        );
    }
    ctx.errors.push(err);
    None
}

/// The request-input reads whose `?` in an `HttpResult` handler lifts a missing value to `404`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InputQuestion {
    /// `headers.get("X")?` (#2839, Decision B).
    Header,
    /// `query.get("k")?` (#5179).
    Query,
    /// `cookies.get("c")?` (#5179).
    Cookie,
    /// `result.ok()?` (#5179): an error answered as `404`.
    ResultOk,
}

impl InputQuestion {
    fn code(self) -> &'static str {
        match self {
            InputQuestion::Header => "bynk.http.header_question_not_found",
            InputQuestion::Query => "bynk.http.query_question_not_found",
            InputQuestion::Cookie => "bynk.http.cookie_question_not_found",
            InputQuestion::ResultOk => "bynk.http.result_ok_question_not_found",
        }
    }

    /// What is missing, as the message and the `BadRequest` text name it.
    fn noun(self) -> &'static str {
        match self {
            InputQuestion::Header => "header",
            InputQuestion::Query => "query parameter",
            InputQuestion::Cookie => "cookie",
            InputQuestion::ResultOk => "value",
        }
    }
}

/// Which request-input read `inner` (the operand of a `?`) is, if any: a `get` of a
/// `RequestHeaders`, `RequestQuery` or `RequestCookies` value, or an `ok()` of a `Result`.
fn input_question(inner: &Expr, ctx: &Ctx) -> Option<InputQuestion> {
    let ExprKind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = &inner.kind
    else {
        return None;
    };
    if method.name == "ok" && args.is_empty() {
        // The receiver is any expression the check already typed.
        return ctx
            .expr_types
            .get(&receiver.id)
            .is_some_and(|t| matches!(&*ctx.tys.get(t.ty), Ty::Result(..)))
            .then_some(InputQuestion::ResultOk);
    }
    if method.name != "get" {
        return None;
    }
    let ExprKind::Ident(r) = &receiver.kind else {
        return None;
    };
    match &*ctx.tys.get(ctx.lookup(&r.name)?) {
        Ty::RequestHeaders => Some(InputQuestion::Header),
        Ty::RequestQuery => Some(InputQuestion::Query),
        Ty::RequestCookies => Some(InputQuestion::Cookie),
        _ => None,
    }
}

/// #2839 (Decision B), #5179: `headers.get("X")?` (or `query.get("k")?`, `cookies.get("c")?`) in
/// an `HttpResult` handler lifts a missing input to `404 NotFound` (ADR 0177) where `400` is
/// almost always meant; and `result.ok()?` lifts an error to the same `404`. A warning, with a
/// machine-applicable `let … else` rewrite for the three `get`s when the `?` is the whole value
/// of an unannotated `let name = …`. No other `Option` is flagged: `?` on any other keeps its
/// documented `404`, and `bearer()` and `clientIp()` are not a client's input to answer `400`.
fn lint_input_question(inner: &Expr, span: Span, ctx: &mut Ctx) {
    let Some(kind) = input_question(inner, ctx) else {
        return;
    };
    let ExprKind::MethodCall { receiver, args, .. } = &inner.kind else {
        return;
    };
    let receiver_name = match &receiver.kind {
        ExprKind::Ident(r) => r.name.clone(),
        _ => String::new(),
    };
    let mut err = if kind == InputQuestion::ResultOk {
        CompileError::new(
            kind.code(),
            span,
            "`result.ok()?` turns an `Err` into `404 NotFound`, which says the URL does not exist",
        )
        .with_label(span, "`None` here becomes `NotFound`, dropping the error")
        .with_note(
            "an error is not \"not found\": match on the `Result` and answer the status the \
             error deserves (`match r { Ok(x) => …, Err(e) => BadRequest(…) }`, or `500` for a \
             fault); a bare `.ok()` that discards the error on purpose is not flagged",
        )
    } else {
        let noun = kind.noun();
        CompileError::new(
            kind.code(),
            span,
            format!(
                "`?` on a missing {noun} answers `404 NotFound`, which says the URL does not exist"
            ),
        )
        .with_label(span, "`None` here becomes `NotFound`")
        .with_note(format!(
            "a missing or malformed request {noun} is a `400`: write \
             `let Some(x) = {receiver_name}.get(\"X\") else {{ BadRequest(\"missing X\") }}`; \
             keep `?` for \"the thing you asked for is not there\""
        ))
    };
    if kind != InputQuestion::ResultOk
        && let Some((binder_span, name)) = ctx.question_let_binders.get(&span).cloned()
        && let [arg] = args.as_slice()
        && let ExprKind::StrLit(input, ..) = &arg.kind
        && !input.contains(['"', '\\'])
        && !input.chars().any(char::is_control)
    {
        err = err.with_suggestion(
            format!(
                "answer `400 BadRequest` when the {} is missing",
                kind.noun()
            ),
            vec![
                (binder_span, format!("Some({name})")),
                (
                    Span::new_in(span.file, inner.span.end, span.end),
                    format!(" else {{ BadRequest(\"missing {input}\") }}"),
                ),
            ],
            Applicability::MachineApplicable,
        );
    }
    ctx.errors.push(err);
}

/// #3946: `T.of(x)?` where `T` is a named type with no predicate. `.of` cannot
/// fail there, so it returns `T` and the `?` is the error; say why and offer to
/// drop it.
fn with_total_of_fix(err: CompileError, inner: &Expr, question: Span, ctx: &Ctx) -> CompileError {
    let Some(Callee::Refine(decl)) = ctx.callees.get(&inner.id) else {
        return err;
    };
    let Some(base) = type_decl_base(decl) else {
        return err;
    };
    if !crate::context_checks::is_secret_decl(decl)
        && !bynk_syntax::ast::of_is_total(
            base,
            type_decl_refinement(decl),
            matches!(decl.body, TypeBody::Opaque { .. }),
        )
    {
        return err;
    }
    err.with_note(format!(
        "`{0}` has no predicate, so `{0}.of` cannot fail and returns `{0}` directly",
        decl.name.name
    ))
    .with_suggestion(
        "drop the `?`",
        vec![(
            Span::new_in(question.file, inner.span.end, question.end),
            String::new(),
        )],
        Applicability::MachineApplicable,
    )
}

pub(crate) fn check_question(inner: &Expr, span: Span, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    let inner_ty = type_of(inner, None, ctx)?;
    // #3982: in a test case or property body, outside any lambda, `?` fails the case (or the
    // property for that input) on any `Err` and on `None`, so any `Result` or `Option` is
    // accepted: a case returns no type an author sees for the error to convert to.
    if ctx.in_test_body
        && ctx.lambda_depth == 0
        && let Ty::Option(t) | Ty::Result(t, _) = &*tys.get(inner_ty)
    {
        return Some(*t);
    }
    // v0.153 (ADR 0177): `Option[T]?` lifts into an HttpResult-returning
    // handler — `Some(v)` yields `v`, `None` early-returns `NotFound` (404).
    // Allowed where the enclosing return peels to `HttpResult[_]` (a bare
    // `HttpResult[T]` handler or `Effect[HttpResult[T]]`), or (#3966) to `Option[_]`;
    // anywhere else an `Option` has nowhere to propagate to.
    if let Ty::Option(t) = &*tys.get(inner_ty) {
        if peel_to_http_result(ctx.return_ty, tys).is_some() {
            lint_input_question(inner, span, ctx);
            return Some(*t);
        }
        // #3966: in a body returning `Option[_]` (or `Effect[Option[_]]`) `None` returns
        // early as `None`. `Option` and `Result` never convert, so a `Result` body keeps the
        // refusal, with a fix that makes the `Option` a `Result`.
        if peel_to_option(ctx.return_ty, tys).is_some() {
            return Some(*t);
        }
        let mut err = CompileError::new(
            "bynk.types.question_option_outside_http",
            span,
            "the `?` operator on an `Option` needs a function returning `Option` (where `None` returns early) or `HttpResult` (where `None` becomes `NotFound`)",
        )
        .with_label(
            ctx.return_ty_span,
            format!("function returns `{}`", ctx.return_ty.display(tys)),
        )
        .with_note("to turn an `Option` into a `Result` elsewhere, use `.okOr(err)`");
        if peel_to_result(ctx.return_ty, tys).is_some() {
            err = err.with_suggestion(
                "make the `Option` a `Result`, naming the error for `None`",
                // `todo` has every type, so the placeholder checks, and it warns
                // (`bynk.fault.todo`) until the author names the error.
                vec![(
                    Span::new_in(span.file, inner.span.end, inner.span.end),
                    ".okOr(todo(\"the error for None\"))".to_string(),
                )],
                Applicability::MaybeIncorrect,
            );
        }
        ctx.errors.push(err);
        return None;
    }
    let Ty::Result(t, e) = &*tys.get(inner_ty) else {
        let err = CompileError::new(
            "bynk.types.question_on_non_result",
            inner.span,
            format!(
                "the `?` operator requires a `Result[T, E]` value (or an `Option[T]` in an HttpResult handler), but got `{}`",
                inner_ty.display(tys)
            ),
        )
        .with_label(span, "this `?` requires a Result");
        ctx.errors.push(with_total_of_fix(err, inner, span, ctx));
        return None;
    };
    // v0.5: `?` is also valid inside `Effect[Result[T, E]]` — the `Err` is
    // propagated as `Effect.pure(Err(e))`.
    let effect_result = if let Ty::Effect(inner_eff) = &*tys.get(ctx.return_ty)
        && let Ty::Result(_, eff_e) = &*tys.get(*inner_eff)
    {
        Some(*eff_e)
    } else {
        None
    };
    let Ty::Result(_ret_t, ret_e) = &*tys.get(ctx.return_ty) else {
        if let Some(eff_e) = effect_result {
            // v0.154 (ADR 0178): the error propagates as-is when compatible, or
            // via a declared embedding (`eff_e embeds e as V`) that `?` auto-wraps.
            if !compatible(*e, eff_e, tys) {
                match embedding_for(eff_e, *e, &ctx.input.types, tys) {
                    Some((sum_name, _)) => {
                        // #907: the emitter lowers this auto-wrap to a real
                        // runtime `SumType.Variant(...)` reference (`embed_conversion`
                        // in `bynk-emit/src/emitter/lower.rs`) — the same rebrand
                        // hazard as an explicit variant construction, just with no
                        // source-level construction site for the checks above to
                        // catch. Gate it here too.
                        if reject_rebrand_construction(&sum_name, span, ctx) {
                            return None;
                        }
                    }
                    None => {
                        ctx.errors.push(CompileError::new(
                            "bynk.types.question_error_mismatch",
                            span,
                            format!(
                                "the `?` operator propagates an error of type `{}`, but the enclosing function returns `Effect[Result[_, {}]]` (and no `embeds` clause converts it)",
                                e.display(tys),
                                eff_e.display(tys)
                            ),
                        ));
                        return None;
                    }
                }
            }
            return Some(*t);
        }
        ctx.errors.push(
            CompileError::new(
                "bynk.types.question_outside_result",
                span,
                "the `?` operator can only be used inside a function returning `Result`",
            )
            .with_label(
                ctx.return_ty_span,
                format!("function returns `{}`", ctx.return_ty.display(tys)),
            ),
        );
        return None;
    };
    if !compatible(*e, *ret_e, tys) {
        match embedding_for(*ret_e, *e, &ctx.input.types, tys) {
            Some((sum_name, _)) => {
                if reject_rebrand_construction(&sum_name, span, ctx) {
                    return None;
                }
            }
            None => {
                ctx.errors.push(CompileError::new(
                    "bynk.types.question_error_mismatch",
                    span,
                    format!(
                        "the `?` operator propagates an error of type `{}`, but the enclosing function returns `Result[_, {}]` (and no `embeds` clause converts it)",
                        e.display(tys),
                        ret_e.display(tys)
                    ),
                ));
                return None;
            }
        }
    }
    Some(*t)
}

pub(crate) fn check_record_spread(
    type_name: Option<&Ident>,
    base: &Expr,
    overrides: &[FieldInit],
    span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // 1) Determine the record type.
    let base_ty = type_of(base, expected, ctx)?;
    let (record_name, base_args) = match &*tys.get(base_ty) {
        Ty::Named {
            name,
            kind: NamedKind::Record,
            args,
        } => (name.clone(), args.clone()),
        _ => {
            ctx.errors.push(CompileError::new(
                "bynk.record_spread.non_record_base",
                base.span,
                format!(
                    "record spread requires a record-typed base, but got `{}`",
                    base_ty.display(tys)
                ),
            ));
            return None;
        }
    };
    if let Some(tn) = type_name
        && tn.name != record_name
    {
        ctx.errors.push(CompileError::new(
            "bynk.record_spread.type_mismatch",
            tn.span,
            format!(
                "spread type prefix `{}` does not match the base's type `{}`",
                tn.name, record_name
            ),
        ));
    }
    // #1948: the base may be a consumed context's type the caller does not
    // name, whose fields the projection declares.
    let decl = lookup_type_decl(&record_name, ctx)?;
    let TypeBody::Record(r) = &decl.body else {
        return None;
    };
    let declared: HashMap<&str, &RecordField> =
        r.fields.iter().map(|f| (f.name.name.as_str(), f)).collect();
    let _ = span;
    for f in overrides {
        let Some(declared_field) = declared.get(f.name.name.as_str()) else {
            ctx.errors.push(CompileError::new(
                "bynk.record_spread.unknown_field",
                f.name.span,
                format!(
                    "record type `{}` has no field `{}`",
                    record_name, f.name.name
                ),
            ));
            continue;
        };
        // v0.36 (ADR 0069, slice 2): a spread override label references the field.
        ctx.refs.record(
            f.name.span,
            SymbolKind::Field,
            &format!("{}.{}", record_name, f.name.name),
        );
        // v0.157 (ADR 0183): substitute the base's applied type arguments into
        // the declared field type, so an override on a generic record
        // (`{ ...p, items: [...] }` where `p: Paginated[String]`) is checked
        // against `List[String]`, not a `None`-resolving type variable.
        let expected_ty = instantiate_field_ty(
            &decl,
            &base_args,
            &declared_field.type_ref,
            &ctx.input.types,
            tys,
        );
        let value_ty = match &f.value {
            Some(v) => type_of(v, expected_ty, ctx),
            None => ctx.shorthand_ty(&f.name),
        };
        // #4921: an overriding literal is checked against the field's inline refinement.
        if let Some(v) = &f.value {
            check_field_literal(
                &record_name,
                declared_field,
                v,
                &ctx.input.types,
                ctx.errors,
            );
        }
        if let (Some(actual), Some(expected_ty)) = (value_ty, expected_ty)
            && !compatible(actual, expected_ty, tys)
        {
            ctx.errors.push(CompileError::new(
                "bynk.record_spread.field_type_mismatch",
                f.value.as_ref().map(|v| v.span).unwrap_or(f.name.span),
                format!(
                    "spread override of field `{}` has type `{}`, but the declared type is `{}`",
                    f.name.name,
                    actual.display(tys),
                    expected_ty.display(tys)
                ),
            ));
        }
    }
    Some(base_ty)
}

/// #907: a context that `uses` a commons sum type only ever sees that type
/// rebranded on emission (`emit_context_redeclarations` in `bynk-emit`) — the
/// rebrand re-exports the public name as a *type* alias, never a value, so
/// the type's own variant constructors are not in scope there. Checking this
/// in `bynk-check` catches what would otherwise be a clean `bynk check`
/// followed by a `tsc` failure (TS2693) on the emitted output. Called from
/// every site that resolves to a runtime `SumType.Variant(...)` reference in
/// the emitted output: explicit construction (a bare `Text(...)` or
/// qualified `MessageArg.Text(...)`) *and* a `?`-operator declared-embedding
/// auto-wrap (ADR 0178's `embeds E as V`, lowered by `embed_conversion` in
/// `bynk-emit/src/emitter/lower.rs`) — the latter has no source-level
/// construction expression at all, so it needs its own call site rather than
/// falling out of `check_variant_construction`/`nullary_variant_ty`.
///
/// Record-literal construction of a `uses`-sourced commons record type is
/// *not* gated here: `lower_record_construction`
/// (`bynk-emit/src/emitter/lower.rs`) never emits the type name at all — a
/// record literal lowers to a plain structural `{ field: value, ... }`
/// object, and since #1704 the rebrand's brand is optional, so that
/// unbranded object fits the context's branded type.
/// Refined/opaque types are likewise unaffected by the sum-specific gate
/// below — the emitter re-exports a real value (`.of`/`.unsafe`) for those.
fn reject_rebrand_construction(type_name: &str, span: Span, ctx: &mut Ctx) -> bool {
    if !ctx.input.is_context || !ctx.input.uses_commons_type_names.contains(type_name) {
        return false;
    }
    ctx.errors.push(
        CompileError::new(
            "bynk.context.rebrand_construction",
            span,
            format!(
                "cannot construct `{type_name}` here — its constructors are not in scope in this context"
            ),
        )
        .with_note(
            "this type is `uses`-sourced from a commons and is rebranded per-context on \
             emission; construct it through that commons's own builder function(s) instead",
        ),
    );
    true
}

pub(crate) fn check_record_construction(
    type_name: &Ident,
    fields: &[FieldInit],
    expected: Option<TyId>,
    span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    super::tcp_calls::allow_construction(type_name, fields, span, ctx)?;
    let tys = ctx.tys;
    // The resolver reports an unknown type, an opaque type and a type that is not a record for
    // an `fn` or method body and the check only runs once it passed, so those cases reach here
    // only from a body the resolver does not walk (a service, agent or actor handler). There the
    // checker reports them itself, with the resolver's own codes (#4719): they used to be
    // dropped silently, so `Nope { a: 1 }` compiled and emitted TypeScript that failed `tsc`.
    // A suite's view is closed over what it consumes, and a prelude record it consumes
    // (`CloseInfo`) is not always in the checker's table there, so a test body keeps the quiet
    // `None` and reports nothing here.
    let report = !(ctx.in_test_body || ctx.test_values);
    let Some(decl) = crate::prelude_record::lookup(&type_name.name, &ctx.input.types) else {
        if report {
            ctx.errors
                .push(crate::resolver::unknown_type_error(type_name));
        }
        return None;
    };
    // #4192: the prelude record's spans are offsets into its own source, so no
    // label may point at them from the user's file.
    let prelude = !ctx.input.types.contains_key(&type_name.name);
    ctx.refs
        .record(type_name.span, SymbolKind::Type, &type_name.name);
    if matches!(decl.body, TypeBody::Opaque { .. }) {
        if report {
            ctx.errors
                .push(crate::resolver::opaque_record_construction_error(type_name));
        }
        return None;
    }
    let TypeBody::Record(r) = &decl.body else {
        if report {
            ctx.errors
                .push(crate::resolver::not_a_record_type_error(type_name));
        }
        return None;
    };
    // Collect declared fields.
    let declared: HashMap<&str, &RecordField> =
        r.fields.iter().map(|f| (f.name.name.as_str(), f)).collect();

    // Field-set validation — missing required, unknown extra, duplicate init,
    // and shorthand-in-scope. Shared verbatim with the resolver's reference
    // walk (#711): the resolver runs it for `fn`/method bodies but skips
    // `service`/`agent`/`actor` items, and `check` only runs once `resolve`
    // passed clean, so for `fn`/method bodies this is a no-op (already gated,
    // no double-report) and for handler bodies the checker is the only
    // backstop. A single implementation keeps a service handler and an `fn`
    // rejecting the identical literal identically. The shorthand predicate is
    // the checker's lexical scope (mirrors the resolver's `name_in_scope`).
    let scopes = &ctx.scopes;
    crate::resolver::check_record_field_set(
        type_name,
        fields,
        r,
        span,
        |n| scopes.iter().rev().any(|s| s.contains_key(n)),
        ctx.errors,
    );

    // Non-generic records are the common case: resolve each field type directly
    // and compare — no type variables, no substitution churn (ADR 0183 #10).
    if decl.type_params.is_empty() {
        for f in fields {
            if let Some(declared_field) = declared.get(f.name.name.as_str()) {
                ctx.refs.record(
                    f.name.span,
                    SymbolKind::Field,
                    &format!("{}.{}", type_name.name, f.name.name),
                );
                let expected = resolve_type_ref(&declared_field.type_ref, &ctx.input.types, tys);
                let value_ty = match &f.value {
                    Some(v) => type_of(v, expected, ctx),
                    None => ctx.shorthand_ty(&f.name),
                };
                // #4921: a literal in a field with an inline refinement is checked here.
                if let Some(v) = &f.value {
                    check_field_literal(
                        &type_name.name,
                        declared_field,
                        v,
                        &ctx.input.types,
                        ctx.errors,
                    );
                }
                if let (Some(actual), Some(expected)) = (value_ty, expected)
                    && !compatible(actual, expected, tys)
                {
                    ctx.errors.push(
                        CompileError::new(
                            "bynk.types.field_value_mismatch",
                            f.value.as_ref().map(|v| v.span).unwrap_or(f.name.span),
                            format!(
                                "field `{}` expects `{}`, but the value has type `{}`",
                                f.name.name,
                                expected.display(tys),
                                actual.display(tys)
                            ),
                        )
                        .with_label(declared_field.name.span, "field declared here"),
                    );
                }
            }
        }
        return Some(named_ty(&decl, tys));
    }

    // v0.157 (ADR 0183): a generic record infers its type arguments from the
    // field values (argument-directed, like a generic call — records have no
    // function-typed fields, so there is no lambda-ordering subtlety). The
    // declared type parameters are the flexible vars; unification binds them.
    let vars: HashSet<String> = decl
        .type_params
        .iter()
        .map(|p| p.name.name.clone())
        .collect();
    let mut subst: HashMap<String, TyId> = HashMap::new();
    // Seed the substitution from an expected `Name[…]` of this same type — this
    // lets `let p: Paginated[String] = Paginated { … }` ground the arguments
    // even when a field (e.g. an empty list) cannot determine them.
    if let Some(exp) = expected
        && let Ty::Named { name, args, .. } = &*tys.get(exp)
        && *name == decl.name.name
        && args.len() == decl.type_params.len()
    {
        subst = type_param_subst(&decl, args);
    }

    // Pass 1: type each provided field value once, binding type parameters only
    // from **fully ground** actuals. A field whose value type still carries a
    // var — an empty list adopts `List[Var(T)]` from the expected type, a `None`
    // adopts `Option[Var(T)]` — carries no information about `T` and must not
    // bind it (that made inference order-dependent — ADR 0183 #5).
    let mut typed: Vec<(&RecordField, Option<TyId>, Option<TyId>, Span)> = Vec::new();
    for f in fields {
        if let Some(declared_field) = declared.get(f.name.name.as_str()) {
            // v0.36 (ADR 0069, slice 2): a construction field label is a
            // reference to the record field.
            ctx.refs.record(
                f.name.span,
                SymbolKind::Field,
                &format!("{}.{}", type_name.name, f.name.name),
            );
            let pattern =
                resolve_type_ref_in(&declared_field.type_ref, &ctx.input.types, &vars, tys);
            let expected_now = pattern.map(|p| substitute(p, &subst, tys));
            let value_ty = match &f.value {
                Some(v) => type_of(v, expected_now, ctx),
                None => ctx.shorthand_ty(&f.name),
            };
            // #4921: a literal in a field with an inline refinement, as for a non-generic record.
            if let Some(v) = &f.value {
                check_field_literal(
                    &type_name.name,
                    declared_field,
                    v,
                    &ctx.input.types,
                    ctx.errors,
                );
            }
            // #594: bind type parameters from an actual that is ground *up to the
            // enclosing generic method's rigid vars* — inside `fn Box.map[U](self,
            // …) -> Box[U]`, constructing `Box { value: <U> }` legitimately infers
            // `Box[U]`. A still-*flexible* var (an empty list adopting `List[Var(T)]`
            // from the expected type, ADR 0183 #5) carries no information and is
            // still skipped. Outside a generic body `ctx.type_vars` is empty, so this
            // is exactly `!contains_var(actual, tys)`.
            if let (Some(pat), Some(actual)) = (pattern, value_ty)
                && !contains_flexible_var(actual, &ctx.type_vars, tys)
            {
                unify(pat, actual, &mut subst, tys);
            }
            let fspan = f.value.as_ref().map(|v| v.span).unwrap_or(f.name.span);
            typed.push((declared_field, pattern, value_ty, fspan));
        }
    }

    // Ground the type arguments; an unbound (or still-var-bearing) parameter is
    // uninferable — the surrounding binding's type is the pressure valve.
    let mut args = Vec::new();
    let mut uninferable = Vec::new();
    for p in &decl.type_params {
        match subst.get(&p.name.name) {
            // #594: a rigid var (the enclosing method's own parameter) is a fully
            // determined argument here — `Box[U]` is ground inside `Box.map[U]`.
            Some(t) if !contains_flexible_var(*t, &ctx.type_vars, tys) => args.push(*t),
            _ => uninferable.push(p.name.name.clone()),
        }
    }
    if !uninferable.is_empty() {
        ctx.errors.push(
            CompileError::new(
                "bynk.generics.uninferable_type_arg",
                type_name.span,
                format!(
                    "cannot infer type parameter{} {} of generic type `{}` from the given fields",
                    if uninferable.len() == 1 { "" } else { "s" },
                    uninferable
                        .iter()
                        .map(|n| format!("`{n}`"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    decl.name.name
                ),
            )
            .with_note("annotate the binding so the element type is known — `let x: Name[T] = …`"),
        );
        return None;
    }

    // Pass 2: compatibility per field against the substituted field type. Both
    // sides are grounded through `subst` — a field that adopted `Var(T)` from
    // the expected type (an empty list) resolves to the inferred argument on
    // both sides, so it neither errors nor is skipped spuriously.
    for (declared_field, pattern, value_ty, fspan) in typed {
        if let (Some(pat), Some(actual)) = (pattern, value_ty) {
            let expected_ty = substitute(pat, &subst, tys);
            let actual_ty = substitute(actual, &subst, tys);
            if !contains_var(expected_ty, tys)
                && !contains_var(actual_ty, tys)
                && !compatible(actual_ty, expected_ty, tys)
            {
                let mismatch = CompileError::new(
                    "bynk.types.field_value_mismatch",
                    fspan,
                    format!(
                        "field `{}` expects `{}`, but the value has type `{}`",
                        declared_field.name.name,
                        expected_ty.display(tys),
                        actual_ty.display(tys)
                    ),
                );
                ctx.errors.push(if prelude {
                    mismatch
                } else {
                    mismatch.with_label(declared_field.name.span, "field declared here")
                });
            }
        }
    }

    // #3958: an inferred instantiation holds the type's declared bounds.
    if !prelude
        && !decl.type_params.is_empty()
        && !super::applied_bounds::check_applied_ty_bounds(&decl, &args, span, ctx)
    {
        return None;
    }
    Some(named_ty_with_args(&decl, args, tys))
}

/// #5364: `COUNT.seconds` on an `Int` that is no literal reads as a field access, but a `Duration`
/// unit is the scale of a count: say so, and offer the scaling.
fn int_duration_unit_hint(err: CompileError, receiver: &Expr, field: &Ident) -> CompileError {
    let Some((unit, _)) = bynk_syntax::ast::DurationUnit::from_name(&field.name) else {
        return err;
    };
    let one = format!("1.{}", unit.singular_name());
    let (shown, applicability) = match &receiver.kind {
        ExprKind::Ident(id) => (id.name.clone(), Applicability::MachineApplicable),
        _ => ("<count>".to_string(), Applicability::MaybeIncorrect),
    };
    err.with_note(format!(
        "only an integer literal followed by a unit is a `Duration` (`5.{0}`); an `Int` count becomes one by scaling a unit: write `({shown} * {one})`",
        unit.name_for(5)
    ))
    .with_suggestion(
        format!("scale a unit by the count: `({shown} * {one})`"),
        // Parenthesised, so a further postfix (`n.seconds.toMinutes()`) still applies to the whole
        // `Duration`.
        vec![
            (
                bynk_syntax::span::Span::new(receiver.span.start, receiver.span.start),
                "(".to_string(),
            ),
            (
                bynk_syntax::span::Span::new(receiver.span.end, field.span.end),
                format!(" * {one})"),
            ),
        ],
        applicability,
    )
}

pub(crate) fn check_field_access(
    receiver: &Expr,
    field: &Ident,
    // #593: grounds a qualified payload-less generic variant (`Opt.Nil`).
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    // #1925: `thing.url` where a local function `thing` hides a `uses`-imported
    // asset — a field read means the asset, which is out of scope. Only as a
    // receiver: a bare `thing` elsewhere is the local function, and its own
    // rule (`fn_without_call`) gives the useful advice.
    if let ExprKind::Ident(id) = &receiver.kind
        && ctx.lookup(id.name.as_str()).is_none()
        && ctx.input.fns.contains_key(&id.name)
        && let Some(err) = ctx.input.shadowed_import_error(&id.name, id.span)
    {
        ctx.errors.push(err);
        return None;
    }
    // v0.158 (ADR 0184): `<map>.entries` / `.keys` / `.values` on a `store
    // Map[K, V]` field — the key-exposing lazy queries. Dispatched by receiver
    // provenance (a bare ident naming a store map, not shadowed by a local),
    // mirroring the query-op method dispatch. `.entries` lifts the map into a
    // `Query[MapEntry[K, V]]` (each entry a nominal `{ key, value }` record);
    // `.keys`/`.values` into `Query[K]`/`Query[V]`.
    if let ExprKind::Ident(id) = &receiver.kind
        && ctx.lookup(id.name.as_str()).is_none()
        && let Some(StoreField::Map(k, v)) = ctx.store_field_use(id)
    {
        // The key-aware accessors are not offered on a held `Map[K, Connection]`
        // (v0.158, ADR 0184): a held resource has its own single-owner discipline
        // (§2.9) and a dedicated broadcast surface (`forEach`/`parTraverse`/…),
        // so the connections are iterated there, never lifted into a key query or
        // a `MapEntry` record.
        if v.is_held(tys)
            && matches!(
                field.name.as_str(),
                map_query::ENTRIES | map_query::KEYS | map_query::VALUES
            )
        {
            ctx.errors.push(CompileError::new(
                "bynk.held.query_accessor_on_held_map",
                field.span,
                format!(
                    "`.{}` is not available on a held `Map[K, {}]` — a held resource is iterated with the broadcast ops (`forEach`/`parForEach`/`traverseAll`), not a key query",
                    field.name,
                    v.display(tys)
                ),
            ));
            return None;
        }
        let elem = match field.name.as_str() {
            map_query::ENTRIES => map_entry_ty(k, v, tys),
            map_query::KEYS => k,
            map_query::VALUES => v,
            other => {
                ctx.errors.push(CompileError::new(
                    "bynk.store.unknown_map_accessor",
                    field.span,
                    format!(
                        "a `store Map` exposes `.entries`, `.keys`, and `.values` as lazy \
                         queries, not `.{other}` — its effectful entry ops \
                         (`put`/`get`/`update`/`upsert`/`remove`/`contains`/`size`) are method calls",
                    ),
                ));
                return None;
            }
        };
        let q = Ty::Query(elem);
        // Record the receiver's lifted query type (the dispatch keys off the
        // store field, not a typed receiver) so hover/linearity see it.
        ctx.expr_types.insert(
            receiver.id,
            TypedExpr {
                span: receiver.span,
                ty: tys.intern(q.clone()),
            },
        );
        return Some(tys.intern(q));
    }
    // Qualified nullary variant: `TypeName.Variant` where TypeName is a
    // declared sum type and Variant is one of its payload-less variants.
    if let ExprKind::Ident(id) = &receiver.kind
        && ctx.lookup(id.name.as_str()).is_none()
        && let Some(decl) = ctx.input.types.get(&id.name)
        && let TypeBody::Sum(s) = &decl.body
        && let Some(variant) = s.variants.iter().find(|v| v.name.name == field.name)
    {
        if !variant.payload.is_empty() {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.variant_missing_payload",
                    field.span,
                    format!(
                        "variant `{}.{}` has a payload — call it with arguments",
                        id.name, field.name
                    ),
                )
                .with_label(variant.span, "variant declared here"),
            );
            return None;
        }
        return nullary_variant_ty(decl, field.name.as_str(), field.span, expected, ctx);
    }
    let recv_ty = type_of(receiver, None, ctx)?;
    // v0.45: a verified actor binding exposes exactly `.identity` — the sealed,
    // boundary-minted identity value. No other member is valid.
    if let Ty::Actor(identity) = &*tys.get(recv_ty) {
        if matches!(&receiver.kind, ExprKind::Ident(id) if ctx.envelope_binder.as_deref() == Some(id.name.as_str()))
        {
            return envelope_field(*identity, field, ctx);
        }
        if field.name == "identity" {
            return Some(*identity);
        }
        // #2380 (L5), #3937: an `Oidc` or `Bearer` binder also exposes its token's verified claims.
        let has_claims = matches!(&receiver.kind, ExprKind::Ident(id) if ctx.claims_binder.as_deref() == Some(id.name.as_str()));
        if field.name == "claims" && has_claims {
            return Some(tys.intern(Ty::TokenClaims));
        }
        ctx.errors.push(
            CompileError::new(
                "bynk.types.unknown_field",
                field.span,
                format!(
                    "a verified actor exposes `.identity`{}, not `.{}`",
                    if has_claims { " and `.claims`" } else { "" },
                    field.name
                ),
            )
            .with_note(if field.name == "claims" {
                "`.claims` is on the binder of an `Oidc` or `Bearer` actor: the verified token's claims"
            } else {
                "`.identity` is the identity the actor's seam verified"
            }),
        );
        return None;
    }
    // `.raw` on an opaque value: only available within the defining commons.
    // Returns the base type. The emitter compiles this to a `value as base`
    // type assertion (see emitter::lower_expr for FieldAccess).
    if field.name == RAW
        && let Ty::Named {
            kind: NamedKind::Opaque(base),
            name,
            ..
        } = &*tys.get(recv_ty)
    {
        if !ctx.input.is_local_type(name) {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.opaque_raw_outside",
                    field.span,
                    format!(
                        "`.raw` on opaque type `{}` is only available within its defining commons",
                        name
                    ),
                )
                .with_note(
                    "the base representation of an opaque type is hidden from importers; \
                     define a method on the type or use a public accessor",
                ),
            );
            return None;
        }
        return Some(tys.intern(Ty::Base(*base)));
    }
    // #1883, slice 1a ([DECISION H]): `Asset` is compiler-known, with one
    // field, `.url` — the content-hashed URL the platform serves the file at.
    if recv_ty == tys.intern(Ty::Asset) {
        return match field.name.as_str() {
            "url" => Some(tys.intern(Ty::Base(BaseType::String))),
            other => {
                ctx.errors.push(CompileError::new(
                    "bynk.types.unknown_field",
                    field.span,
                    format!("`Asset` has no field `{other}` — its one field is `url`"),
                ));
                None
            }
        };
    }
    // v0.22b: `DecodeError` is a compiler-known record (ADR 0047) — uniform
    // `String` fields so a decode failure is inspectable in Bynk.
    if recv_ty == tys.intern(Ty::DecodeError) {
        return super::decode_kind::decode_error_field(field, ctx);
    }
    // #2866: `ValidationError` is compiler-known too — a refined type's `.of`
    // failure exposes `field` and `message`. Its runtime `value` is `unknown`
    // and stays unreachable until it has a Bynk type.
    if recv_ty == tys.intern(Ty::ValidationError) {
        return super::validation_rule::validation_error_field(field, ctx);
    }
    // v0.158 (ADR 0184): `MapEntry[K, V]` is a compiler-known generic record
    // (the element of a map's `.entries` query) with exactly `.key`/`.value` —
    // it has no user `TypeDecl`, so its fields resolve here (like `DecodeError`),
    // reading the two type arguments.
    if let Ty::Named {
        name,
        kind: NamedKind::Record,
        args,
    } = &*tys.get(recv_ty)
        && name == MAP_ENTRY
        && args.len() == 2
        && !ctx.input.types.contains_key(name.as_str())
    {
        return match field.name.as_str() {
            map_query::KEY => Some(args[0]),
            map_query::VALUE => Some(args[1]),
            other => {
                ctx.errors.push(CompileError::new(
                    "bynk.types.unknown_field",
                    field.span,
                    format!(
                        "`MapEntry` has no field `{other}` — a map entry exposes `key` and `value`"
                    ),
                ));
                None
            }
        };
    }
    let recv_node = tys.get(recv_ty);
    let Ty::Named {
        name,
        kind: NamedKind::Record,
        args,
    } = &*recv_node
    else {
        let mut err = CompileError::new(
            "bynk.types.field_access_on_non_record",
            field.span,
            format!(
                "field access requires a record type, but the receiver has type `{}`",
                recv_ty.display(tys)
            ),
        );
        // #48: a `.raw` (or any field) on a *refined* value is a common
        // mistake — refined values widen to their base type, so there's
        // nothing to unwrap. Say what's right, and offer the mechanical fix
        // (drop `.raw`) when that's what was written.
        if let Ty::Named {
            kind: NamedKind::Refined(_),
            ..
        } = &*tys.get(recv_ty)
        {
            err = err.with_note(
                "a refined value is usable wherever its base type is expected — \
                 pass it directly (`.raw` is for opaque types)",
            );
            if field.name == RAW {
                err = err.with_suggestion(
                    "remove `.raw` — a refined value is already its base type",
                    vec![(
                        bynk_syntax::span::Span::new(receiver.span.end, field.span.end),
                        String::new(),
                    )],
                    Applicability::MachineApplicable,
                );
            }
        }
        if recv_ty == tys.intern(Ty::Base(BaseType::Int)) {
            err = int_duration_unit_hint(err, receiver, field);
        }
        ctx.errors.push(err);
        return None;
    };
    // #1948: a value of a consumed context's type the caller does not name
    // (an unexported return or field type) is read through the projection,
    // so its fields are checked like any other record's. `projection` is
    // kept to resolve the field's own type, which the caller may not name
    // either.
    let mut projection = None;
    let decl = match ctx.input.types.get(name) {
        Some(decl) => decl.clone(),
        None => {
            let (table, ambiguous) = consumer_projection(ctx)?;
            let Some(decl) = table.get(name).cloned() else {
                if ambiguous.contains(name) {
                    let message = format!("cannot read field `{}` of a `{name}`", field.name);
                    ctx.errors
                        .push(ambiguous_type_error(field.span, message, name));
                }
                return None;
            };
            projection = Some((table, ambiguous));
            decl
        }
    };
    let TypeBody::Record(r) = &decl.body else {
        return None;
    };
    let Some(field_decl) = r.fields.iter().find(|f| f.name.name == field.name) else {
        ctx.errors
            .push(unknown_record_field_error(name, field, ctx));
        return None;
    };
    // v0.36 (ADR 0069, slice 2): the field is an index symbol, keyed by the
    // compound `"Type.field"` name (read access is a reference site).
    // #4980: `old.total` / `new.total` in a transition read the agent's synthetic `<Agent>State`
    // record, whose fields are the agent's `store` fields: a use of that declaration.
    let owner = match &ctx.store_names {
        Some(s) if *name == format!("{}State", s.agent) => s.agent.as_str(),
        _ => name,
    };
    ctx.refs.record(
        field.span,
        SymbolKind::Field,
        &format!("{owner}.{}", field.name),
    );
    // v0.157 (ADR 0183): resolve the field type at this instantiation —
    // substituting the record's type parameters by the receiver's `args`.
    // #1948: a field type the caller's table does not resolve may still be
    // one the projection does (a transparent export's unexported field).
    let field_ref = &field_decl.type_ref;
    if projection.is_none() {
        if let Some(ty) = instantiate_field_ty(&decl, args, field_ref, &ctx.input.types, tys) {
            return Some(ty);
        }
        projection = consumer_projection(ctx);
    }
    let (table, ambiguous) = projection.as_ref()?;
    let ty = instantiate_field_ty(&decl, args, field_ref, table, tys);
    // A field type the projection leaves ambiguous untypes the read just as
    // an ambiguous receiver does, so it is reported the same way.
    if ty.is_none() {
        let vars: HashSet<&str> = decl
            .type_params
            .iter()
            .map(|p| p.name.name.as_str())
            .collect();
        let mut names = Vec::new();
        crate::project_model::type_ref_names(field_ref, &vars, &mut names);
        if let Some(amb) = names.iter().find(|n| ambiguous.contains(*n)) {
            let message = format!(
                "cannot read field `{}` of a `{name}`: its type names `{amb}`",
                field.name
            );
            ctx.errors
                .push(ambiguous_type_error(field.span, message, amb));
        }
    }
    ty
}

/// The envelope-refinement track (S5): `h.event` on the binder of an actor that declares an
/// envelope is the field of its record, `envelope`. `h.identity` stays the `()` a `Signature`
/// actor's identity is (ADR 1205).
fn envelope_field(envelope: TyId, field: &Ident, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    if field.name == "identity" {
        return Some(tys.intern(Ty::Unit));
    }
    let Ty::Named { name, .. } = &*tys.get(envelope) else {
        // The record did not resolve, which is reported where it is declared.
        return None;
    };
    let decl = ctx.input.types.get(name)?.clone();
    let TypeBody::Record(record) = &decl.body else {
        return None;
    };
    let Some(declared) = record.fields.iter().find(|f| f.name.name == field.name) else {
        let known: Vec<String> = record
            .fields
            .iter()
            .map(|f| format!("`.{}`", f.name.name))
            .collect();
        ctx.errors.push(
            CompileError::new(
                "bynk.types.unknown_field",
                field.span,
                format!("this actor's envelope has no field `{}`", field.name),
            )
            .with_note(format!(
                "the actor declares {}; add an `envelope` clause to read another header",
                known.join(", ")
            )),
        );
        return None;
    };
    ctx.refs.record(
        field.span,
        SymbolKind::Field,
        &format!("{name}.{}", field.name),
    );
    resolve_type_ref(&declared.type_ref, &ctx.input.types, tys)
}

/// #1948: a field read untyped because a type it reaches, `name`, is declared
/// with different shapes by more than one consumed context.
fn ambiguous_type_error(span: Span, message: String, name: &str) -> CompileError {
    CompileError::new("bynk.boundary.ambiguous_type", span, message).with_note(format!(
        "more than one consumed context declares a type `{name}`, with different shapes, so \
         a value of it cannot be traced to one of them; rename one"
    ))
}

/// Most uncovered patterns one `match` reports; the rest are summarised.
const MAX_WITNESSES: usize = 8;

/// What a `match` ranges over (v0.130, DECISION D). A discriminant is either
/// variant-kind (a sum / `Result` / `Option`, carrying its variants) or
/// literal-kind (a primitive `Int`/`String`/`Bool`, or a refinement over one).
enum MatchKind {
    Variant,
    Literal(BaseType),
    /// #2641: a record scrutinee, matched by record patterns. Only taken when
    /// an arm has a record pattern; a `match` on a record with none keeps its
    /// `match_non_sum_discriminant` error. Coverage is the shared usefulness
    /// engine's, as for every other kind (#2665).
    Record,
    /// #2680: a `List` scrutinee, matched by list patterns. Only taken when an
    /// arm has a list pattern; a `match` on a list with none keeps its
    /// `match_non_sum_discriminant` error.
    List,
}

/// The literal-matchable base of a scrutinee type, if any: a bare `Int`/
/// `String`/`Bool`, or a refined type over one of those bases (which widens to
/// its base — ADR 0001 / `NamedKind::Refined`). Opaque types do *not* widen, so
/// they are not literal-matchable.
pub(super) fn literal_base_of(ty: TyId, tys: &Types) -> Option<BaseType> {
    let base = match &*tys.get(ty) {
        Ty::Base(b) => *b,
        Ty::Named {
            kind: NamedKind::Refined(b),
            ..
        } => *b,
        _ => return None,
    };
    matches!(
        base,
        BaseType::Int | BaseType::String | BaseType::Bool | BaseType::Decimal
    )
    .then_some(base)
}

/// The base type a literal pattern matches against.
fn literal_value_base(value: &LiteralValue) -> BaseType {
    match value {
        LiteralValue::Int(_) => BaseType::Int,
        LiteralValue::Str(_) => BaseType::String,
        LiteralValue::Bool(_) => BaseType::Bool,
        LiteralValue::Decimal { .. } => BaseType::Decimal,
        LiteralValue::Float(_) => BaseType::Float,
    }
}

/// A refined type widened to its base (`Email` → `String`); any other type is
/// returned unchanged. Mirrors the ADR 0001 widening used by `literal_base_of`.
fn widen_refined(t: TyId, tys: &Types) -> TyId {
    match &*tys.get(t) {
        Ty::Named {
            kind: NamedKind::Refined(base),
            ..
        } => tys.intern(Ty::Base(*base)),
        _ => t,
    }
}

/// The join (least upper bound) of two `match`-arm / `if`-branch body types,
/// along the refined→base widening and structural-covariance lattice that
/// `compatible` already encodes. `None` when the two have no common supertype.
///
/// #726: branches must *agree*, but exact `Ty` equality wrongly rejected valid
/// mixes such as a refined `Email` in one arm and its base `String` in another
/// (both usable at `String`). We pick the wider type when one branch is usable
/// where the other is expected, then fall back to widening both refined types
/// to their shared base — so the fold is independent of arm order.
fn join_ty(a: TyId, b: TyId, tys: &Types) -> Option<TyId> {
    if a == b {
        return Some(a);
    }
    // One branch is a subtype of the other → the supertype is the join.
    if compatible(a, b, tys) {
        return Some(b);
    }
    if compatible(b, a, tys) {
        return Some(a);
    }
    // Two distinct refined types over the same base (e.g. `Email` and
    // `Username`, both `String`): widen each to its base and retry.
    let (wa, wb) = (widen_refined(a, tys), widen_refined(b, tys));
    if wa != a || wb != b {
        return join_ty(wa, wb, tys);
    }
    None
}

pub(crate) fn check_match(
    discriminant: &Expr,
    arms: &[MatchArm],
    span: Span,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let disc_ty = type_of(discriminant, None, ctx)?;
    // #2010: a `match` the parser built from `let P <- e else …` scrutinises
    // its hidden binder. Its arms are the pattern's (the rest of the block)
    // and the `else`'s, so its diagnostics are worded in those terms.
    let let_else = matches!(
        &discriminant.kind,
        ExprKind::Ident(i) if i.name.starts_with(LET_ELSE_BINDER_PREFIX)
    );
    // #2654: the `else`-less `let T { .. } = e` is a one-arm `match` with no
    // `else` to word anything in terms of. Its pattern is irrefutable, so the
    // only way it can fail is a type error, which the pattern check reports.
    let plain_let = let_else && arms.len() == 1;
    let removal = match &discriminant.kind {
        ExprKind::Ident(i) => ctx.let_else_removals.get(&i.name).cloned(),
        _ => None,
    };
    let removal = removal.as_ref();
    // v0.130 (DECISION D): a match is *either* variant-kind (sum/`Result`/
    // `Option`) *or* literal-kind (a primitive `Int`/`String`/`Bool` scrutinee,
    // including a refined type over one of those bases). Anything else — a
    // record, `Float`, a function — cannot be matched.
    let kind = if variants_of(disc_ty, &ctx.input.types, tys).is_some() {
        MatchKind::Variant
    } else if let Some(base) = literal_base_of(disc_ty, tys) {
        MatchKind::Literal(base)
    } else if matches!(
        &*tys.get(disc_ty),
        Ty::Named {
            kind: NamedKind::Record,
            ..
        }
    ) && arms.iter().any(|a| {
        pattern_alternatives(&a.pattern)
            .iter()
            .any(|p| matches!(p.peel_as(), Pattern::Record { .. }))
    }) {
        MatchKind::Record
    } else if matches!(&*tys.get(disc_ty), Ty::List(_))
        && arms.iter().any(|a| {
            pattern_alternatives(&a.pattern)
                .iter()
                .any(|p| matches!(p, Pattern::List { .. }))
        })
    {
        MatchKind::List
    } else if plain_let {
        check_pattern(&arms[0].pattern, disc_ty, ctx);
        return None;
    } else if arms.iter().any(|a| {
        pattern_alternatives(&a.pattern)
            .iter()
            .any(|p| matches!(p, Pattern::List { .. } | Pattern::Range(_)) || is_float_literal(p))
    }) {
        // #2680, #2699: a list or range pattern on a value that is not a list
        // or an `Int` (a record, a `Set`, a `Float`, a function) is that
        // pattern's error, not the scrutinee's.
        for arm in arms {
            ctx.push_scope();
            check_pattern(&arm.pattern, disc_ty, ctx);
            ctx.pop_scope();
        }
        return None;
    } else {
        ctx.errors.push(CompileError::new(
            "bynk.types.match_non_sum_discriminant",
            discriminant.span,
            format!(
                "cannot match on a value of type `{}` — `match` requires a sum, `Result`, `Option`, or a primitive `Int`/`String`/`Bool`/`Decimal`",
                disc_ty.display(tys)
            ),
        ));
        return None;
    };
    super::option_discard::lint_match(discriminant, arms, span, disc_ty, let_else, ctx);
    let mut arm_types: Vec<(TyId, Span)> = Vec::new();
    let mut saw_wildcard = false;
    // Unguarded, refutable patterns already seen — structural duplicate
    // detection (ADR 0169: `Err(A)` and `Err(B)` are distinct, so a duplicate
    // keys on pattern *shape*, not the outer variant name).
    let mut seen: Vec<&Pattern> = Vec::new();
    // #1656, #2665: the earlier unguarded arms' patterns, for the usefulness
    // check. A guarded arm never covers (its guard may fail), so it is not a row.
    let mut cov = Coverage::new(disc_ty);
    for (index, arm) in arms.iter().enumerate() {
        ctx.push_scope();
        // Validate the pattern against the scrutinee and bind its names,
        // recursing through nested payload patterns (ADR 0169).
        let errors_before = ctx.errors.len();
        check_pattern(&arm.pattern, disc_ty, ctx);
        let pattern_ok = ctx.errors.len() == errors_before;
        if pattern_ok {
            super::d1::link_match_arm(discriminant, &arm.pattern, ctx);
        }
        // #2010: a `let … else` pattern's names are the author's `let`
        // bindings, in scope for the rest of the block: they get the inlay
        // hints and locals entries a `let` gets (a `match` arm's do not).
        if let_else && index == 0 && pattern_ok {
            record_let_else_bindings(arm, ctx);
        } else if pattern_ok {
            record_record_pattern_locals(arm, ctx);
        }
        let mut duplicate_reported = false;
        // Structural duplicate detection over unguarded, refutable patterns —
        // `Err(A)` and `Err(B)` are distinct, `Ok(_)` twice is a duplicate.
        // #474: an or-pattern is checked alternative-by-alternative, so
        // `1 | 2 => …` followed by a later `2 => …` is caught too.
        if arm.guard.is_none() && !arm.pattern.is_irrefutable() {
            for cand in pattern_alternatives(&arm.pattern) {
                // A list or range pattern's overlap with another is the
                // usefulness engine's to judge (`unreachable_arm`): `[x, ..]`
                // after `[_, ..]`, or `0..5` after `0..9`, is not a mere duplicate.
                if skips_duplicate_check(cand) {
                    continue;
                }
                if seen.iter().any(|p| patterns_equal(p, cand)) {
                    let (code, msg) = match cand {
                        Pattern::Literal { value, .. } => (
                            "bynk.types.duplicate_literal_arm",
                            format!("literal `{}` is matched more than once", value.describe()),
                        ),
                        _ => (
                            "bynk.types.duplicate_variant_arm",
                            format!("`{}` is matched more than once", describe_pattern(cand)),
                        ),
                    };
                    ctx.errors.push(CompileError::new(code, cand.span(), msg));
                    duplicate_reported = true;
                } else {
                    seen.push(cand);
                }
            }
        }
        // #1656 (static-semantics: arms MUST NOT be unreachable): an arm is
        // unreachable when every value its pattern matches is already matched
        // by an earlier unguarded arm. A duplicate is the simplest case and
        // already has its own report; an ill-typed pattern has one too.
        if pattern_ok && !duplicate_reported && !cov.is_useful(&arm.pattern, ctx) {
            ctx.errors.push(if let_else {
                let_else_unreachable(arms, index, disc_ty, removal, ctx)
            } else if saw_wildcard {
                CompileError::new(
                    "bynk.types.unreachable_arm",
                    arm.span,
                    "this match arm is unreachable because a wildcard arm precedes it",
                )
            } else {
                CompileError::new(
                    "bynk.types.unreachable_arm",
                    arm.span,
                    if arm.pattern.is_irrefutable() {
                        "this match arm is unreachable — the earlier arms already match every value"
                            .to_string()
                    } else {
                        format!(
                            "this match arm is unreachable — every value `{}` matches is already matched by an earlier arm",
                            describe_pattern(&arm.pattern)
                        )
                    },
                )
                .with_note("remove the arm, or move it above the arm that covers it")
            });
        }
        // An ill-typed pattern (reported above) covers nothing: a record
        // pattern that names the wrong type is irrefutable only on paper.
        if arm.guard.is_none() {
            cov.push(&arm.pattern, pattern_ok, ctx);
        }
        // Guard (ADR 0169): must be `Bool`; a guarded arm never covers.
        if let Some(guard) = &arm.guard
            && let Some(gt) = type_of(guard, Some(tys.intern(Ty::Base(BaseType::Bool))), ctx)
            && !compatible(gt, tys.intern(Ty::Base(BaseType::Bool)), tys)
        {
            ctx.errors.push(CompileError::new(
                "bynk.types.guard_not_bool",
                guard.span,
                format!(
                    "a match-arm `if` guard must be `Bool`, but this guard is `{}`",
                    gt.display(tys)
                ),
            ));
        }
        let body_ty = match &arm.body {
            MatchBody::Expr(e) => maybe_auto_lift(type_of(e, expected, ctx), expected, tys),
            MatchBody::Block(b) => type_of_block(b, expected, ctx),
        };
        ctx.pop_scope();
        if let Some(t) = body_ty {
            arm_types.push((t, arm.body.span()));
        }
        // An unguarded irrefutable pattern (`_` or a bare name) is a catch-all.
        if arm.guard.is_none() && arm.pattern.is_irrefutable() && pattern_ok {
            saw_wildcard = true;
        }
    }
    // #2100 slice 3: each missing witness carries the arm that covers it, as
    // a `HasPlaceholders` suggestion (never a one-click fix, never taken by
    // fix-all) whose body is a typed default of the arm result type. The
    // language server's fill-match-arms action collects them. No default for
    // the result type (or a `let … else match`, or a witness that isn't a
    // writable pattern) means no suggestion, and so no action.
    let fill_body = if let_else {
        None
    } else {
        fill_arm_default(expected, arm_types.first().map(|(t, _)| *t), tys)
    };
    let fill_anchor = arms.last().map(|a| a.span.end);
    let with_fill = |err: CompileError, witness: &str| -> CompileError {
        match (&fill_body, fill_anchor) {
            (Some(body), Some(at)) => err.with_suggestion(
                format!("add a match arm for `{witness}`"),
                vec![(Span::new(at, at), format!("\n{witness} => {body}"))],
                Applicability::HasPlaceholders,
            ),
            _ => err,
        }
    };
    // Exhaustiveness (#2665): the values no unguarded arm matches, each as a
    // pattern the author can paste as an arm. A guarded arm is not a row,
    // because its guard may fail at runtime.
    if !saw_wildcard && !plain_let {
        let (witnesses, too_complex) = match cov.uncovered(ctx) {
            Ok(ws) => (ws, false),
            // Sound fallback: unable to prove the match exhaustive, ask for `_`.
            Err(_) => (vec!["_".to_string()], true),
        };
        // An extensible enum's wildcard request is a different diagnostic, so
        // it is always reported and does not count against the cap.
        let (future, witnesses): (Vec<String>, Vec<String>) = witnesses
            .into_iter()
            .partition(|w| future_variant_witness(w).is_some());
        let hidden = witnesses.len().saturating_sub(MAX_WITNESSES);
        // A fill that adds only some of the arms would leave the match
        // non-exhaustive, so a capped list offers none.
        let with_fill = |err: CompileError, witness: &str| -> CompileError {
            if hidden > 0 {
                err
            } else {
                with_fill(err, witness)
            }
        };
        for (i, witness) in witnesses
            .iter()
            .take(MAX_WITNESSES)
            .chain(&future)
            .enumerate()
        {
            let more = (hidden > 0 && i + 1 == MAX_WITNESSES.min(witnesses.len())).then(|| {
                format!(
                    "and {hidden} more uncovered pattern{}; add a wildcard `_` arm to cover the rest",
                    if hidden == 1 { "" } else { "s" }
                )
            });
            let with_more = |err: CompileError| match &more {
                Some(note) => err.with_note(note.clone()),
                None => err,
            };
            if let Some((name, shown)) = future_variant_witness(witness) {
                // #2100 slice 3: the wildcard arm it asks for is fillable like
                // any other missing arm.
                ctx.errors.push(with_more(with_fill(
                    CompileError::new(
                        "bynk.types.extensible_match_needs_wildcard",
                        span,
                        format!(
                            "`{name}` may gain variants in a minor release, so this \
                             `match` must cover them — `{shown}` is not covered"
                        ),
                    )
                    .with_note(format!(
                        "add a wildcard arm for `{shown}`: listing every variant `{name}` has today is not enough"
                    )),
                    &shown,
                )));
                continue;
            }
            if too_complex {
                ctx.errors.push(with_fill(
                    CompileError::new(
                        "bynk.types.non_exhaustive_match",
                        if let_else {
                            let_else_arms_span(arms).unwrap_or(span)
                        } else {
                            span
                        },
                        format!(
                            "cannot prove this `match` on `{}` exhaustive",
                            disc_ty.display(tys)
                        ),
                    )
                    .with_note(
                        "this match is too complex to check precisely; add a wildcard `_` arm",
                    ),
                    witness,
                ));
                continue;
            }
            if let_else
                && matches!(
                    kind,
                    MatchKind::Variant | MatchKind::Record | MatchKind::List
                )
            {
                ctx.errors.push(with_more(
                    CompileError::new(
                        "bynk.types.non_exhaustive_match",
                        let_else_arms_span(arms).unwrap_or(span),
                        format!(
                            "this `else match` does not cover `{}` — the `let` pattern does not match it either",
                            witness
                        ),
                    )
                    .with_note("add an arm for it to the `else match`, or end it with a wildcard `_` arm"),
                ));
                continue;
            }
            let err = match &kind {
                MatchKind::Variant => CompileError::new(
                    "bynk.types.non_exhaustive_match",
                    span,
                    format!(
                        "non-exhaustive `match` — variant `{}` of `{}` is not covered",
                        witness,
                        disc_ty.display(tys)
                    ),
                )
                .with_note("add a match arm for this variant, or use a wildcard `_` arm"),
                MatchKind::Record => CompileError::new(
                    "bynk.types.non_exhaustive_match",
                    span,
                    format!(
                        "non-exhaustive `match` on `{}` — `{witness}` is not covered",
                        disc_ty.display(tys)
                    ),
                )
                .with_note("add a match arm for it, or use a wildcard `_` arm"),
                MatchKind::List => CompileError::new(
                    "bynk.types.non_exhaustive_match",
                    span,
                    format!(
                        "non-exhaustive `match` on `{}` — `{witness}` is not covered",
                        disc_ty.display(tys)
                    ),
                )
                .with_note("add a match arm for it, or use a wildcard `_` arm"),
                // v0.130 (DECISION B): `Bool` is exhausted by `true` + `false`.
                MatchKind::Literal(BaseType::Bool) => CompileError::new(
                    "bynk.types.non_exhaustive_match",
                    span,
                    format!("non-exhaustive `match` on `Bool` — `{witness}` is not covered"),
                )
                .with_note("add the missing arm, or use a wildcard `_` arm"),
                // #2699: an `Int` match with ranges names the interval it misses.
                MatchKind::Literal(BaseType::Int) if witness != "_" => CompileError::new(
                    "bynk.types.non_exhaustive_match",
                    span,
                    format!(
                        "non-exhaustive `match` on `{}` — `{witness}` is not covered",
                        disc_ty.display(tys)
                    ),
                )
                .with_note("add a match arm for it, or use a wildcard `_` arm"),
                // `Int`/`String` are unbounded and always need a wildcard.
                MatchKind::Literal(_) => CompileError::new(
                    "bynk.types.non_exhaustive_match",
                    span,
                    format!(
                        "non-exhaustive `match` on `{}` — a literal match over an unbounded type can never be complete",
                        disc_ty.display(tys)
                    ),
                )
                .with_note("add a wildcard `_` arm to cover the remaining values"),
            };
            ctx.errors.push(with_more(with_fill(err, witness)));
        }
    }
    // All arm bodies must agree.
    if arm_types.is_empty() {
        return None;
    }
    let mut acc = arm_types[0].0;
    for (t, span) in arm_types.iter().skip(1) {
        match join_ty(acc, *t, tys) {
            Some(joined) => acc = joined,
            None if let_else => {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.match_arm_mismatch",
                        *span,
                        format!(
                            "this `else` produces `{}`, but the rest of the block after the `let` produces `{}`",
                            t.display(tys),
                            acc.display(tys)
                        ),
                    )
                    .with_note(
                        "the `else` stands in for the rest of its block when the pattern does not match, so both must have the same type",
                    ),
                );
                return None;
            }
            None => {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.match_arm_mismatch",
                        *span,
                        format!(
                            "match-arm body has type `{}`, but earlier arms have type `{}`",
                            t.display(tys),
                            acc.display(tys)
                        ),
                    )
                    .with_note(
                    "every arm of a `match` must join to a common type — a refined type and its base agree at the base",
                ),
                );
                return None;
            }
        }
    }
    Some(acc)
}

/// #2010: the unreachable-arm report for a `match` desugared from
/// `let P <- e else …`. Arm 0 is the pattern's; a later arm is the `else`'s.
fn let_else_unreachable(
    arms: &[MatchArm],
    index: usize,
    disc_ty: TyId,
    removal: Option<&Vec<Span>>,
    ctx: &Ctx,
) -> CompileError {
    let pattern = describe_pattern(&arms[0].pattern);
    let arm = &arms[index];
    if arms.len() == 2 && matches!(arm.pattern, Pattern::Wildcard(_)) {
        let err = CompileError::new(
            "bynk.types.unreachable_arm",
            arm.span,
            format!(
                "this `else` can never run — `{pattern}` matches every `{}`",
                disc_ty.display(ctx.tys)
            ),
        );
        if matches!(arms[0].pattern.peel_as(), Pattern::Record { .. })
            && arms[0].pattern.is_irrefutable()
        {
            // #2654: an irrefutable record pattern has a `let` form with no
            // `else`, so the fix is to delete it (and any parentheses). It is
            // gated on syntactic irrefutability, not on coverage (#2665): a
            // pattern coverage proves total, such as a field typed as a
            // single-variant sum, still needs its `else` to parse.
            let edits = removal
                .cloned()
                .unwrap_or_else(|| vec![arm.span])
                .into_iter()
                .map(|span| (span, String::new()))
                .collect();
            err.with_note("a record pattern that cannot fail needs no `else`: drop it")
                .with_suggestion("remove the `else`", edits, Applicability::MachineApplicable)
        } else if matches!(arms[0].pattern.peel_as(), Pattern::Record { .. }) {
            err.with_note(
                "the fields' patterns cover every value, but a `let` drops its `else` only when each field is a name or `_`; match them with names, then drop the `else`",
            )
        } else {
            err.with_note(
                "bind the value with a plain `let` instead, or check the pattern is the one you meant",
            )
        }
    } else {
        CompileError::new(
            "bynk.types.unreachable_arm",
            arm.span,
            format!(
                "this `else match` arm is unreachable — every value `{}` matches is already matched by the `let` pattern `{pattern}` or by an earlier arm",
                describe_pattern(&arm.pattern)
            ),
        )
        .with_note("remove the arm: the `let` pattern runs the rest of the block for these values")
    }
}

/// #2010: hints and locals for the names a `let … else` pattern binds, which
/// [`check_pattern`] has just put in scope with their types.
fn record_let_else_bindings(arm: &MatchArm, ctx: &mut Ctx) {
    let tys = ctx.tys;
    for id in arm.pattern.bound_names() {
        let Some(ty) = ctx.lookup(&id.name) else {
            continue;
        };
        let shown = ty.display(tys);
        ctx.hints.record(id.span, format!(": {shown}"));
        ctx.locals.record(
            id.name.clone(),
            id.span,
            crate::locals::LocalKind::Let,
            shown,
            arm.body.span(),
        );
    }
}

/// #2641, #2680: the names a record or list pattern binds are locals of the arm
/// — hover shows their type and semantic tokens colour them as variables, as
/// for a `let`. Only names under a record or list pattern are recorded; the
/// other pattern forms' bindings are unchanged.
fn record_record_pattern_locals(arm: &MatchArm, ctx: &mut Ctx) {
    fn collect<'p>(p: &'p Pattern, under_record: bool, out: &mut Vec<&'p Ident>) {
        match p {
            Pattern::Binding(id) if under_record => out.push(id),
            // #3971: an `as` name is a local wherever it sits, so hover shows
            // its type and semantic tokens colour it as a variable.
            Pattern::As { inner, name, .. } => {
                out.push(name);
                collect(inner, under_record, out);
            }
            Pattern::Record { fields, .. } => {
                for (name, sub) in fields {
                    match sub {
                        Some(sub) => collect(sub, true, out),
                        None => out.push(name),
                    }
                }
            }
            Pattern::List { elems, rest, .. } => {
                for e in elems {
                    collect(e, true, out);
                }
                out.extend(rest.iter().filter_map(|r| r.binder.as_ref()));
            }
            Pattern::Variant { bindings, .. } => {
                for b in bindings {
                    collect(b.pattern(), under_record, out);
                }
            }
            Pattern::Or(alts, _) => {
                if let Some(first) = alts.first() {
                    collect(first, under_record, out);
                }
            }
            Pattern::Refined { inner, .. } => collect(inner, under_record, out),
            _ => {}
        }
    }
    let mut names = Vec::new();
    collect(&arm.pattern, false, &mut names);
    let tys = ctx.tys;
    for id in names {
        let Some(ty) = ctx.pattern_binding_types.get(&id.span).copied() else {
            continue;
        };
        ctx.locals.record(
            id.name.clone(),
            id.span,
            crate::locals::LocalKind::Let,
            ty.display(tys),
            arm.body.span(),
        );
    }
}

/// #2010: the span of a desugared `let … else`'s own arms (all but the
/// pattern's, which holds the rest of the block).
fn let_else_arms_span(arms: &[MatchArm]) -> Option<Span> {
    let first = arms.get(1)?;
    Some(
        arms[1..]
            .iter()
            .fold(first.span, |acc, a| acc.merge(a.span)),
    )
}

/// Validate `pat` against scrutinee type `ty`, binding names into the current
/// scope and emitting diagnostics. Recurses through nested payload patterns
/// (ADR 0169). Duplicate-arm and exhaustiveness are computed separately over
/// the whole arm set; this is per-pattern validation + binding only.
/// #1663: bind every name `pat` introduces to the error type. A pattern that
/// fails to check (wrong arity, an unknown variant or field, a non-variant
/// scrutinee) is already reported; without its bindings, each use in the arm
/// would echo as `bynk.resolve.unknown_name`. The error type is absorbing, so
/// those uses raise nothing further.
fn bind_as_error(pat: &Pattern, ctx: &mut Ctx) {
    let error = ctx.tys.intern(Ty::Error);
    for id in pat.bound_names() {
        ctx.bind(id.name.clone(), error);
    }
}

/// #4279: `Undecodable` reads a body that did not decode, which only a `system` case's queue
/// address can produce. Everywhere else a `QueueResult` pattern of it is a dead arm. A test body
/// reports it unconditionally; the suite drops it for a `system` case, where it can match.
fn warn_unreachable_undecodable(variant: &Ident, ty: TyId, ctx: &mut Ctx) {
    if variant.name != QUEUE_UNDECODABLE || !matches!(&*ctx.tys.get(ty), Ty::QueueResult) {
        return;
    }
    ctx.errors.push(
        CompileError::new(
            UNDECODABLE_UNREACHABLE,
            variant.span,
            "`Undecodable` can never match here: only a `system` case's queue address returns it",
        )
        .with_note(
            "a message fails to decode only when a real queue delivers it, so `unit` and `integration` cases and handlers never see this verdict",
        )
        .with_note("replace the arm with `_` (a `match` must still be exhaustive), or move the case to `as system` and address the queue by context path"),
    );
}

/// A whole pattern, at a `match` arm (and so `let … else`, a destructuring
/// `let` and a lambda parameter pattern): its duplicate bindings (#4550), then
/// [`check_sub_pattern`], which recurses through the pattern.
fn check_pattern(pat: &Pattern, ty: TyId, ctx: &mut Ctx) {
    report_duplicate_bindings(pat, ctx);
    check_sub_pattern(pat, ty, ctx);
}

/// #4550: a name bound twice in one pattern is `bynk.types.duplicate_pattern_binding`.
fn report_duplicate_bindings(pat: &Pattern, ctx: &mut Ctx) {
    ctx.errors
        .extend(crate::duplicate_bindings::duplicate_binding_errors(pat));
}

fn check_sub_pattern(pat: &Pattern, ty: TyId, ctx: &mut Ctx) {
    let tys = ctx.tys;
    match pat {
        Pattern::Wildcard(_) => {}
        Pattern::Binding(id) => {
            // Record the binding's resolved type at its ident span so later
            // span-keyed passes can read it. The linearity pass (v0.193) relies
            // on this to learn whether an arm binding names a held resource
            // (`Some(conn)` over `Option[Connection]`) — patterns are not
            // expressions, so `Ident` has no `ExprId` and this is deliberately
            // `pattern_binding_types`, not `expr_types` (T3.4; see the field's
            // own doc comment on `Ctx`).
            ctx.pattern_binding_types.insert(id.span, ty);
            ctx.bind(id.name.clone(), ty);
        }
        Pattern::Literal { value, span, .. } => {
            if let Some(e) = super::pattern_literals::float_literal_pattern(value, *span) {
                ctx.errors.push(e);
            } else if let Some(base) = literal_base_of(ty, tys) {
                let lit_base = literal_value_base(value);
                if lit_base != base {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.pattern_type_mismatch",
                        *span,
                        format!(
                            "literal pattern `{}` has type `{}`, but the scrutinee is `{}`",
                            value.describe(),
                            lit_base.name(),
                            ty.display(tys)
                        ),
                    ));
                }
            } else {
                ctx.errors.push(CompileError::new(
                    "bynk.types.pattern_type_mismatch",
                    *span,
                    format!(
                        "literal pattern `{}` cannot match a value of type `{}` — literal patterns match `Int`/`String`/`Bool`/`Decimal` scrutinees",
                        value.describe(),
                        ty.display(tys)
                    ),
                ));
            }
        }
        // #2699: an integer range matches an `Int` (or a refinement of one) by
        // comparison; its bounds are literals the lexer already bounded.
        Pattern::Range(r) => {
            if literal_base_of(ty, tys) != Some(BaseType::Int) {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.range_pattern_on_non_int",
                        r.span,
                        format!(
                            "range pattern `{}` cannot match a value of type `{}` — range patterns match `Int` scrutinees",
                            r.describe(),
                            ty.display(tys)
                        ),
                    )
                    .with_note(
                        "ranges over `Float` (NaN, representation) and `String` are deliberately not part of the language; \
                         compare with `<`/`>=` in a guard instead",
                    ),
                );
            } else if let Some(err) = empty_range_error(r, "this range pattern") {
                ctx.errors.push(err);
            }
        }
        // #472: `p where predicate` — check the inner pattern as usual, then
        // type the predicate against the scrutinee's literal-kind base
        // (reusing `check_refinement`, the same per-predicate
        // base-compatibility check a `type X = Base where P` declaration
        // uses). No narrowing: the refinement is a runtime guard only.
        Pattern::Refined {
            inner,
            predicate,
            span,
        } => {
            check_sub_pattern(inner, ty, ctx);
            // A refined pattern matches an `Int` or a `String`; a `Decimal` has literal patterns
            // (#3973) but no refined ones, which keep the error below as they always had.
            if let Some(base) = literal_base_of(ty, tys).filter(|b| *b != BaseType::Decimal) {
                check_refinement(base, *span, Some(predicate), ctx.errors);
                // #3972: on an `Int` a range pattern is the stronger spelling.
                if base == BaseType::Int
                    && let Some(w) =
                        super::refined_range::refined_pattern_is_range(inner, predicate, *span)
                {
                    ctx.errors.push(w);
                }
            } else {
                ctx.errors.push(CompileError::new(
                    "bynk.types.pattern_type_mismatch",
                    *span,
                    format!(
                        "a refined pattern cannot match a value of type `{}` — refined patterns match `Int`/`String` scrutinees",
                        ty.display(tys)
                    ),
                ));
            }
        }
        Pattern::Variant {
            type_name,
            variant,
            bindings,
            span: pat_span,
        } => {
            // A variant pattern is meaningful only over a variant-kind value.
            let Some(expected_variants) = variants_of(ty, &ctx.input.types, tys) else {
                ctx.errors.push(CompileError::new(
                    "bynk.types.pattern_type_mismatch",
                    *pat_span,
                    format!(
                        "variant pattern `{}` cannot match a value of type `{}`",
                        variant.name,
                        ty.display(tys)
                    ),
                ));
                bind_as_error(pat, ctx);
                return;
            };
            warn_unreachable_undecodable(variant, ty, ctx);
            // v0.25: a qualified `T.Variant` references `T`, and its qualifier
            // must match the scrutinee type's name.
            if let Some(tn) = type_name {
                if ctx.input.types.contains_key(&tn.name) {
                    ctx.refs.record(tn.span, SymbolKind::Type, &tn.name);
                }
                if let Ty::Named { name, .. } = &*tys.get(ty)
                    && tn.name != *name
                {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.pattern_type_mismatch",
                        tn.span,
                        format!(
                            "pattern qualifier `{}` does not match the discriminant type `{}`",
                            tn.name, name
                        ),
                    ));
                }
            }
            let Some(variant_info) = expected_variants.iter().find(|v| v.name == variant.name)
            else {
                let err = CompileError::new(
                    "bynk.types.unknown_variant_in_pattern",
                    *pat_span,
                    format!(
                        "type `{}` has no variant `{}`",
                        ty.display(tys),
                        variant.name
                    ),
                );
                ctx.errors
                    .push(with_http_outcome_note(err, ctx, &variant.name, ty));
                bind_as_error(pat, ctx);
                return;
            };
            // Clone the payload so the immutable borrow of `ctx.input` (via
            // `expected_variants`) is released before we recurse with `&mut ctx`.
            let mut payload: Vec<(String, TyId)> = variant_info.payload.clone();
            // #4344: a `Bearer` arm of an HTTP actor sum also carries its verified claims, bound by a
            // second binder, `User(u, c)`. The one-binder form is unchanged.
            let claims_arm = bindings.len() >= 2
                && payload.len() == 1
                && matches!(&*tys.get(ty), Ty::ActorSum(_))
                && ctx.claims_sum_arms.contains(&variant.name);
            if claims_arm {
                payload.push(("claims".to_string(), tys.intern(Ty::TokenClaims)));
            }
            if bindings.is_empty() {
                // Nullary pattern (or "don't bind the payload"): matches the tag.
                return;
            }
            if payload.is_empty() {
                let mut err = CompileError::new(
                    "bynk.types.pattern_arity",
                    *pat_span,
                    format!(
                        "variant `{}` has no payload, but the pattern binds fields",
                        variant.name
                    ),
                );
                if matches!(&*tys.get(ty), Ty::ActorSum(_)) {
                    err = err.with_note(
                        "this arm (an open or a `Signature` actor) carries no identity and no claims; write it without bindings",
                    );
                }
                ctx.errors.push(err);
                bind_as_error(pat, ctx);
                return;
            }
            let any_named = bindings
                .iter()
                .any(|b| matches!(b.kind, PatternBindingKind::Named { .. }));
            if any_named {
                for b in bindings {
                    match &b.kind {
                        PatternBindingKind::Named { field, pattern } => {
                            let Some(field_ty) = payload
                                .iter()
                                .find(|(n, _)| n == &field.name)
                                .map(|(_, t)| *t)
                            else {
                                ctx.errors.push(CompileError::new(
                                    "bynk.types.unknown_pattern_field",
                                    field.span,
                                    format!(
                                        "variant `{}` has no payload field `{}`",
                                        variant.name, field.name
                                    ),
                                ));
                                bind_as_error(pattern, ctx);
                                continue;
                            };
                            check_sub_pattern(pattern, field_ty, ctx);
                        }
                        PatternBindingKind::Positional { .. } => {
                            ctx.errors.push(CompileError::new(
                                "bynk.types.mixed_pattern_bindings",
                                b.span,
                                "pattern bindings must be all named (`field: name`) or all positional",
                            ));
                            bind_as_error(b.pattern(), ctx);
                        }
                    }
                }
            } else if bindings.len() != payload.len() {
                let mut err = CompileError::new(
                    "bynk.types.pattern_arity",
                    *pat_span,
                    format!(
                        "variant `{}` has {} payload field(s), but the pattern has {} binding(s)",
                        variant.name,
                        payload.len(),
                        bindings.len()
                    ),
                );
                // #4344: only a `Bearer` arm of an http actor sum carries claims beside its identity.
                if matches!(&*tys.get(ty), Ty::ActorSum(_)) {
                    err = err.with_note(
                        "an actor-sum arm binds its identity, `User(u)`; only a `Bearer` or `Oidc` arm of an `http` sum also binds its verified claims, `User(u, c)`",
                    );
                }
                ctx.errors.push(err);
                bind_as_error(pat, ctx);
            } else {
                for (b, (_, field_ty)) in bindings.iter().zip(payload.iter()) {
                    let field_ty = *field_ty;
                    check_sub_pattern(b.pattern(), field_ty, ctx);
                }
            }
        }
        Pattern::Record { .. } => check_record_pattern(pat, ty, ctx),
        Pattern::List { .. } => check_list_pattern(pat, ty, ctx),
        // #3971: `p as name` checks `p`, then binds `name` to the whole value
        // at this position's type.
        Pattern::As { inner, name, .. } => {
            check_sub_pattern(inner, ty, ctx);
            ctx.pattern_binding_types.insert(name.span, ty);
            ctx.bind(name.name.clone(), ty);
            ctx.errors.extend(super::pattern_as::as_on_wildcard(pat));
        }
        // #474: an or-pattern. Each alternative is checked against the same
        // `ty` in turn — this reuses every existing per-kind check above
        // (including nested payloads) and populates `ctx.expr_types`/binds
        // names exactly as a plain pattern would. Then verify the two
        // cross-alternative rules by reading back what that just wrote.
        Pattern::Or(alts, _) => {
            for alt in alts {
                check_sub_pattern(alt, ty, ctx);
            }
            check_or_pattern_bindings(alts, ctx);
        }
    }
}

/// #2641: a record pattern `T { f, g: p, .. }` against scrutinee type `ty`.
/// `T` must be a record type and the scrutinee must be that record (its type
/// arguments, if `T` is generic, come from the scrutinee — a pattern never
/// writes them); each listed field must exist, at most once. Shorthand fields
/// bind a local of the field's type; `f: p` checks `p` against it.
fn check_record_pattern(pat: &Pattern, ty: TyId, ctx: &mut Ctx) {
    let tys = ctx.tys;
    let Pattern::Record {
        type_name, fields, ..
    } = pat
    else {
        return;
    };
    let decl = ctx.input.types.get(&type_name.name).cloned();
    let Some((decl, r)) = decl.as_ref().and_then(|d| match &d.body {
        TypeBody::Record(r) => Some((d, r)),
        _ => None,
    }) else {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.record_pattern_on_non_record",
                type_name.span,
                format!(
                    "`{}` is not a record type, so it has no record pattern",
                    type_name.name
                ),
            )
            .with_note(
                "a record pattern names a record type; match a sum with its variants, and read an opaque or built-in value through its methods",
            ),
        );
        bind_as_error(pat, ctx);
        return;
    };
    ctx.refs
        .record(type_name.span, SymbolKind::Type, &type_name.name);
    let args = match &*tys.get(ty) {
        Ty::Named {
            name,
            kind: NamedKind::Record,
            args,
        } if *name == type_name.name => args.clone(),
        _ => {
            ctx.errors.push(CompileError::new(
                "bynk.types.pattern_type_mismatch",
                pat.span(),
                format!(
                    "record pattern `{} {{ .. }}` cannot match a value of type `{}`",
                    type_name.name,
                    ty.display(tys)
                ),
            ));
            bind_as_error(pat, ctx);
            return;
        }
    };
    let mut seen: Vec<&str> = Vec::new();
    for (name, sub) in fields {
        let field_ty = r
            .fields
            .iter()
            .find(|f| f.name.name == name.name)
            .map(|f| instantiate_field_ty(decl, &args, &f.type_ref, &ctx.input.types, tys));
        let Some(field_ty) = field_ty else {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.unknown_field",
                    name.span,
                    format!(
                        "record type `{}` has no field `{}`",
                        type_name.name, name.name
                    ),
                )
                .with_note("type declared here"),
            );
            if let Some(p) = sub {
                bind_as_error(p, ctx);
            } else {
                let error = tys.intern(Ty::Error);
                ctx.bind(name.name.clone(), error);
            }
            continue;
        };
        if seen.contains(&name.name.as_str()) {
            ctx.errors.push(CompileError::new(
                "bynk.types.duplicate_pattern_field",
                name.span,
                format!(
                    "field `{}` appears more than once in this record pattern",
                    name.name
                ),
            ));
        }
        seen.push(&name.name);
        ctx.refs.record(
            name.span,
            SymbolKind::Field,
            &format!("{}.{}", type_name.name, name.name),
        );
        let field_ty = field_ty.unwrap_or_else(|| tys.intern(Ty::Error));
        match sub {
            Some(p) => check_sub_pattern(p, field_ty, ctx),
            None => {
                ctx.pattern_binding_types.insert(name.span, field_ty);
                ctx.bind(name.name.clone(), field_ty);
            }
        }
    }
}

/// #2680: a list pattern `[p₁, …, pₙ]` / `[p₁, …, ..rest]` against scrutinee
/// type `ty`, which must be a `List[T]` (a record, sum, base type, `Set` or
/// `Map` is not a list). Each element is checked at `T`; `rest` binds a
/// `List[T]`, the scrutinee's own type.
fn check_list_pattern(pat: &Pattern, ty: TyId, ctx: &mut Ctx) {
    let tys = ctx.tys;
    let Pattern::List { elems, rest, .. } = pat else {
        return;
    };
    let elem_ty = match &*tys.get(ty) {
        Ty::List(elem) => *elem,
        // Already reported where the type went wrong.
        Ty::Error => {
            bind_as_error(pat, ctx);
            return;
        }
        _ => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.list_pattern_on_non_list",
                    pat.span(),
                    format!(
                        "a list pattern cannot match a value of type `{}`",
                        ty.display(tys)
                    ),
                )
                .with_note(
                    "list patterns match a `List[T]`; a `Set` or `Map` is not a list, and a record or sum is matched by its own pattern",
                ),
            );
            bind_as_error(pat, ctx);
            return;
        }
    };
    for e in elems {
        check_sub_pattern(e, elem_ty, ctx);
    }
    if let Some(binder) = rest.as_ref().and_then(|r| r.binder.as_ref()) {
        ctx.pattern_binding_types.insert(binder.span, ty);
        ctx.bind(binder.name.clone(), ty);
    }
}

/// #474 Rules 1 & 2: every alternative of an or-pattern must bind the same
/// set of names (Rule 1), and a name shared across alternatives must have the
/// exact same type, including refinement (Rule 2 — unlike `join_ty`, no
/// refined-to-base widening is allowed here; that widening is exactly what
/// Rule 2 exists to reject). Reads types back from `ctx.expr_types`, which
/// `check_pattern`'s `Binding` arm has already populated for every bound
/// identifier in each alternative.
fn check_or_pattern_bindings(alts: &[Pattern], ctx: &mut Ctx) {
    let tys = ctx.tys;
    let mut first_names: Option<Vec<String>> = None;
    let mut first_types: HashMap<String, TyId> = HashMap::new();
    for alt in alts {
        let mut names: Vec<String> = Vec::new();
        for id in alt.bound_names() {
            names.push(id.name.clone());
            let Some(bty) = ctx.pattern_binding_types.get(&id.span).cloned() else {
                continue;
            };
            match first_types.get(&id.name) {
                Some(existing) if existing != &bty => {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.or_pattern_type_mismatch",
                        id.span,
                        format!(
                            "`{}` has type `{}` in this alternative, but `{}` in an earlier alternative of the same or-pattern",
                            id.name,
                            bty.display(tys),
                            existing.display(tys)
                        ),
                    ).with_note("every alternative of an or-pattern must give a shared binding the same type, including refinement"));
                }
                Some(_) => {}
                None => {
                    first_types.insert(id.name.clone(), bty);
                }
            }
        }
        names.sort();
        names.dedup();
        match &first_names {
            None => first_names = Some(names),
            Some(fnames) if fnames != &names => {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.or_pattern_binding_mismatch",
                        alt.span(),
                        "this alternative of an or-pattern binds a different set of names than an earlier alternative",
                    )
                    .with_note("every alternative of an or-pattern must bind exactly the same set of names"),
                );
            }
            Some(_) => {}
        }
    }
}

/// The named field a binding targets (`None` for positional).
fn binding_field(b: &PatternBinding) -> Option<&str> {
    match &b.kind {
        PatternBindingKind::Named { field, .. } => Some(field.name.as_str()),
        PatternBindingKind::Positional { .. } => None,
    }
}

/// #474: the leaf patterns an or-pattern stands for, for callers that reason
/// about coverage/duplication alternative-by-alternative — an `Or` expands to
/// its alternatives (never itself containing a nested `Or`, see
/// [`Pattern::Or`]); anything else is its own single alternative.
fn pattern_alternatives(pat: &Pattern) -> Vec<&Pattern> {
    match pat {
        Pattern::Or(alts, _) => alts.iter().collect(),
        p => vec![p],
    }
}

/// `bynk.types.empty_range_pattern` for a range whose bounds are inverted
/// (`lo > hi`), or `None` for a well-formed one (#2699, D). Shared by a match
/// pattern and `via schema(...)` (#990), so both reject the same mistake with
/// the same fix: swap the bounds. The fix is `MaybeIncorrect`: a swap is the
/// likeliest intent but the author may have written the wrong number.
pub(crate) fn empty_range_error(r: &IntRange, what: &str) -> Option<CompileError> {
    let (Some(lo), Some(hi)) = (r.lo, r.hi) else {
        return None;
    };
    if lo <= hi {
        return None;
    }
    let swapped = IntRange {
        lo: Some(hi),
        hi: Some(lo),
        lo_text: None,
        hi_text: None,
        span: r.span,
    };
    Some(
        CompileError::new(
            "bynk.types.empty_range_pattern",
            r.span,
            format!(
                "{what} `{}` is empty: its low bound {lo} is greater than its high bound {hi}",
                r.describe()
            ),
        )
        .with_note(
            "bounds are inclusive and the low bound comes first, so `lo..hi` needs `lo <= hi`",
        )
        .with_suggestion(
            "swap the bounds",
            vec![(r.span, swapped.describe())],
            Applicability::MaybeIncorrect,
        ),
    )
}

/// Structural equivalence for duplicate-arm detection: two patterns matching
/// exactly the same set of values. Irrefutable sub-patterns (`_`, name
/// bindings) are all equivalent, and binding *names* do not matter.
fn patterns_equal(a: &Pattern, b: &Pattern) -> bool {
    if a.is_irrefutable() && b.is_irrefutable() {
        return true;
    }
    let (a, b) = (a.peel_as(), b.peel_as());
    match (a, b) {
        (Pattern::Literal { value: x, .. }, Pattern::Literal { value: y, .. }) => x == y,
        (
            Pattern::Variant {
                variant: va,
                bindings: ba,
                ..
            },
            Pattern::Variant {
                variant: vb,
                bindings: bb,
                ..
            },
        ) => {
            va.name == vb.name
                && ba.len() == bb.len()
                && ba.iter().zip(bb).all(|(x, y)| {
                    binding_field(x) == binding_field(y) && patterns_equal(x.pattern(), y.pattern())
                })
        }
        // #2641: the same record type, and every field either matched by an
        // equal sub-pattern or left unconstrained on both sides.
        (
            Pattern::Record {
                type_name: ta,
                fields: fa,
                ..
            },
            Pattern::Record {
                type_name: tb,
                fields: fb,
                ..
            },
        ) => {
            let sub = |fields: &[(Ident, Option<Pattern>)], name: &str| -> Option<Pattern> {
                fields
                    .iter()
                    .find(|(n, _)| n.name == name)
                    .and_then(|(_, p)| p.clone())
            };
            ta.name == tb.name
                && fa.iter().chain(fb.iter()).all(|(n, _)| {
                    match (sub(fa, &n.name), sub(fb, &n.name)) {
                        (None, None) => true,
                        (Some(x), Some(y)) => patterns_equal(&x, &y),
                        (Some(x), None) | (None, Some(x)) => x.is_irrefutable(),
                    }
                })
        }
        _ => false,
    }
}

/// A short human rendering of a pattern for diagnostics (`Err(PollClosed)`,
/// `Ok(_)`, `Pending`, `1`).
fn describe_pattern(pat: &Pattern) -> String {
    match pat {
        Pattern::Wildcard(_) | Pattern::Binding(_) => "_".to_string(),
        Pattern::As { inner, .. } => describe_pattern(inner),
        Pattern::Literal { value, .. } => value.describe(),
        Pattern::Range(r) => r.describe(),
        Pattern::Refined {
            inner, predicate, ..
        } => format!(
            "{} where {}",
            describe_pattern(inner),
            predicate
                .predicates
                .iter()
                .map(|p| p.kind.name())
                .collect::<Vec<_>>()
                .join(" && "),
        ),
        Pattern::Variant {
            variant, bindings, ..
        } => {
            if bindings.is_empty() {
                variant.name.clone()
            } else {
                let inner: Vec<String> = bindings
                    .iter()
                    .map(|b| match &b.kind {
                        PatternBindingKind::Named { field, pattern } => {
                            format!("{}: {}", field.name, describe_pattern(pattern))
                        }
                        PatternBindingKind::Positional { pattern } => describe_pattern(pattern),
                    })
                    .collect();
                format!("{}({})", variant.name, inner.join(", "))
            }
        }
        Pattern::Record {
            type_name, fields, ..
        } => {
            let mut parts: Vec<String> = fields
                .iter()
                .map(|(n, sub)| match sub {
                    Some(p) => format!("{}: {}", n.name, describe_pattern(p)),
                    None => n.name.clone(),
                })
                .collect();
            parts.push("..".to_string());
            format!("{} {{ {} }}", type_name.name, parts.join(", "))
        }
        Pattern::List { elems, rest, .. } => {
            let mut parts: Vec<String> = elems.iter().map(describe_pattern).collect();
            if let Some(r) = rest {
                parts.push(match &r.binder {
                    Some(b) => format!("..{}", b.name),
                    None => "..".to_string(),
                });
            }
            format!("[{}]", parts.join(", "))
        }
        Pattern::Or(alts, _) => alts
            .iter()
            .map(describe_pattern)
            .collect::<Vec<_>>()
            .join(" | "),
    }
}

/// The extensible enum a first-party unit exports that `ty` is, if any, or the
/// built-in `HttpResult` (#4536). Types
/// carry no owning unit, so whether a name is one comes from
/// [`crate::resolver::ResolvedCommons::extensible_enums`], decided once per unit
/// from its provenance. A user's own enum of the same name is never imported
/// from a first-party unit (the two would conflict, `bynk.consumes.name_conflict`).
pub(super) fn extensible_enum(ty: TyId, ctx: &Ctx) -> Option<String> {
    match &*ctx.tys.get(ty) {
        Ty::Named {
            kind: NamedKind::Sum,
            name,
            ..
        } => ctx
            .input
            .extensible_enums
            .contains(name)
            .then(|| name.clone()),
        // #4536: the built-in `HttpResult` is not a first-party enum; the set
        // holds it when the flag beside its variant registry marks it
        // extensible. `HttpResult` is a reserved type name, so no user type
        // shares it, and an input without the set (a suite case body) is
        // under the rule no more than for `FetchError`.
        Ty::HttpResult(..) => ctx
            .input
            .extensible_enums
            .contains("HttpResult")
            .then(|| "HttpResult".to_string()),
        _ => None,
    }
}

/// If `witness` stands for an extensible enum's future variant, at any depth
/// (`Err(<future>)`), the enum's name and the witness as the user writes it,
/// with the future variant shown as `_`.
fn future_variant_witness(witness: &str) -> Option<(String, String)> {
    let start = witness.find(FUTURE_VARIANT_OPEN)?;
    let len = witness[start..].find(FUTURE_VARIANT_CLOSE)?;
    let name = witness[start + 1..start + len].to_string();
    // A multi-field witness can hold several (`Pair(<future>, <future>)`): all
    // are shown as `_`, and the first names the enum.
    let mut shown = String::new();
    let mut in_marker = false;
    for c in witness.chars() {
        match c {
            FUTURE_VARIANT_OPEN => {
                in_marker = true;
                shown.push('_');
            }
            FUTURE_VARIANT_CLOSE => in_marker = false,
            _ if !in_marker => shown.push(c),
            _ => {}
        }
    }
    Some((name, shown))
}

/// #2100 slice 3: a body for a filled-in match arm that is sure to type-check
/// as the match's result: the unrefined built-in scalars, `()`, `None` for an
/// `Option` and `[]` for a `List` (the #852 `field_default_init` set, plus
/// unit), or one of those for `T` when the match is expected to be an
/// `Effect[T]` (an arm body auto-lifts). `expected` is the match's expected
/// type, `first_arm` the first arm body's type when nothing is expected. A
/// user-named type, refined or not, has none.
fn fill_arm_default(
    expected: Option<TyId>,
    first_arm: Option<TyId>,
    tys: &Types,
) -> Option<String> {
    fn plain(ty: TyId, tys: &Types) -> Option<&'static str> {
        Some(match &*tys.get(ty) {
            Ty::Base(BaseType::Int) => "0",
            Ty::Base(BaseType::Float) => "0.0",
            Ty::Base(BaseType::String) => "\"\"",
            Ty::Base(BaseType::Bool) => "false",
            Ty::Unit => "()",
            Ty::Option(_) => "None",
            Ty::List(_) => "[]",
            _ => return None,
        })
    }
    let body = match expected {
        Some(exp) => match &*tys.get(exp) {
            Ty::Effect(inner) => plain(*inner, tys),
            _ => plain(exp, tys),
        },
        None => plain(first_arm?, tys),
    };
    body.map(str::to_string)
}

pub(crate) fn check_is(
    value: &Expr,
    pattern: &Pattern,
    _span: Span,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    report_duplicate_bindings(pattern, ctx);
    let value_ty = type_of(value, None, ctx)?;
    let variants = variants_of(value_ty, &ctx.input.types, tys);
    check_is_pattern(pattern, value_ty, &variants, ctx);
    Some(tys.intern(Ty::Base(BaseType::Bool)))
}

/// The per-pattern-kind body of `check_is` (#474: factored out so an
/// or-pattern's alternatives — each itself one of these kinds — can be
/// validated by recursion). Always tests against the same `value_ty`/
/// `variants`, computed once by the caller.
fn check_is_pattern(
    pattern: &Pattern,
    value_ty: TyId,
    variants: &Option<Vec<VariantInfo>>,
    ctx: &mut Ctx,
) {
    let tys = ctx.tys;
    match pattern {
        Pattern::Wildcard(_) => {
            // `_` matches anything, but is only meaningful over a sum today.
            if variants.is_none() {
                ctx.errors.push(CompileError::new(
                    "bynk.types.is_non_sum",
                    pattern.span(),
                    format!(
                        "the `is` operator requires a sum, `Result`, or `Option` value, but got `{}`",
                        value_ty.display(tys)
                    ),
                ));
            }
        }
        // A bare name binding after `is` is match-only surface (ADR 0169); over a
        // sum it matches anything like `_`, and it introduces no useful narrowing.
        Pattern::Binding(_) => {
            if variants.is_none() {
                ctx.errors.push(CompileError::new(
                    "bynk.types.is_non_sum",
                    pattern.span(),
                    format!(
                        "the `is` operator requires a sum, `Result`, or `Option` value, but got `{}`",
                        value_ty.display(tys)
                    ),
                ));
            }
        }
        // v0.130 (DECISION F): literal patterns are match-only; `x is 31` reads
        // as a type test but would mean value equality — steer to `==`.
        Pattern::Literal { value, .. } => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.is_literal_pattern",
                    pattern.span(),
                    "the `is` operator tests a value's type or refinement, not equality to a literal",
                )
                .with_note(format!(
                    "to compare by value, use `== {}` instead",
                    value.describe()
                )),
            );
        }
        // #2699 (DECISION G): a range after `is` reads as a type test but would
        // mean a value comparison, as a literal does; steer to `match`, a
        // guard, or `InRange`.
        Pattern::Range(r) => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.is_range_pattern",
                    pattern.span(),
                    "the `is` operator tests a value's type or refinement, not membership in a range",
                )
                .with_note(format!(
                    "use a `match` arm `{}`, a guard, or a refinement with `InRange`",
                    r.describe()
                )),
            );
        }
        // #472 (D5, mirrors literal patterns): refined patterns are
        // `match`-only. `is` already has its own refinement check — a bare
        // nullary name resolving to a declared refined type (ADR 0007) —
        // so an inline `_ where P` here would be a confusing near-duplicate.
        // The parser (`parse_eq`) already rejects a *top-level* refined
        // pattern after `is` at parse time (the tree-sitter grammar cannot
        // admit `refined_pattern` inside `is_expr` at all — D4), so this arm
        // is unreachable for any program that reaches the checker; kept for
        // match exhaustiveness and as a defensive second line.
        Pattern::Refined { .. } => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.types.is_refined_pattern",
                    pattern.span(),
                    "the `is` operator does not accept a refined pattern here",
                )
                .with_note(
                    "declare a named refined type and use `x is TypeName`, or use a `match` arm",
                ),
            );
        }
        Pattern::Variant {
            variant,
            bindings,
            type_name,
            ..
        } => {
            // v0.25: a qualified `T.Variant` pattern references `T`.
            if let Some(tn) = type_name
                && ctx.input.types.contains_key(&tn.name)
            {
                ctx.refs.record(tn.span, SymbolKind::Type, &tn.name);
            }
            warn_unreachable_undecodable(variant, value_ty, ctx);
            // 1. Sum-variant interpretation: the name is a variant of `value`'s
            //    sum type. (Takes priority when `value` is that sum.)
            let info = variants
                .as_ref()
                .and_then(|vs| vs.iter().find(|v| v.name == variant.name));
            let Some(info) = info else {
                // 2. v0.13 refinement narrowing: a bare nullary name that
                //    resolves to a refined type whose base matches `value`.
                // #3806: the same for a refined collection, whose base is the collection it names.
                if type_name.is_none()
                    && bindings.is_empty()
                    && let Some(decl) = ctx.input.types.get(&variant.name)
                    && let TypeBody::RefinedCollection { shape, .. } = &decl.body
                    && let Some(base_ty) = resolve_type_ref(shape, &ctx.input.types, tys)
                {
                    if compatible(value_ty, base_ty, tys) {
                        ctx.refs
                            .record(variant.span, SymbolKind::Type, &variant.name);
                        return;
                    }
                    ctx.errors.push(CompileError::new(
                        "bynk.types.is_base_mismatch",
                        pattern.span(),
                        format!(
                            "`is {}` checks a `{}` value, but got `{}`",
                            variant.name,
                            base_ty.display(tys),
                            value_ty.display(tys)
                        ),
                    ));
                    return;
                }
                if type_name.is_none()
                    && bindings.is_empty()
                    && let Some(decl) = ctx.input.types.get(&variant.name)
                    && let TypeBody::Refined { base, .. } = &decl.body
                {
                    if compatible(value_ty, tys.intern(Ty::Base(*base)), tys) {
                        // v0.25: `x is RefinedType` names the type.
                        ctx.refs
                            .record(variant.span, SymbolKind::Type, &variant.name);
                        return;
                    }
                    ctx.errors.push(CompileError::new(
                        "bynk.types.is_base_mismatch",
                        pattern.span(),
                        format!(
                            "`is {}` checks an `{}` value, but got `{}`",
                            variant.name,
                            base.name(),
                            value_ty.display(tys)
                        ),
                    ));
                    return;
                }
                // 3. Neither a variant nor a base-compatible refined type.
                if variants.is_none() {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.is_non_sum",
                        pattern.span(),
                        format!(
                            "the `is` operator requires a sum, `Result`, or `Option` value, but got `{}`",
                            value_ty.display(tys)
                        ),
                    ));
                } else {
                    let err = CompileError::new(
                        "bynk.types.is_unknown_variant",
                        variant.span,
                        format!(
                            "type `{}` has no variant `{}`",
                            value_ty.display(tys),
                            variant.name
                        ),
                    );
                    let err = with_http_outcome_note(err, ctx, &variant.name, value_ty);
                    ctx.errors.push(err);
                }
                return;
            };
            // Just validate bindings shape; binding TYPES introduced via
            // `collect_is_bindings` are handled at the consumer site.
            if !bindings.is_empty() && info.payload.is_empty() {
                ctx.errors.push(CompileError::new(
                    "bynk.types.pattern_arity",
                    pattern.span(),
                    format!(
                        "variant `{}` has no payload, but the pattern binds fields",
                        variant.name
                    ),
                ));
            } else if !bindings.is_empty() {
                let any_named = bindings
                    .iter()
                    .any(|b| matches!(b.kind, PatternBindingKind::Named { .. }));
                if !any_named && bindings.len() != info.payload.len() {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.pattern_arity",
                        pattern.span(),
                        format!(
                            "variant `{}` has {} payload field(s), but the pattern has {} binding(s)",
                            variant.name,
                            info.payload.len(),
                            bindings.len()
                        ),
                    ));
                }
            }
            // #710 review: `is` now *tests* nested refutable payload patterns
            // (they lower like a `match` arm), so it must *check* them too — a
            // mistyped nested variant over a typed scrutinee is a compile error,
            // not a silently never-matching branch. Bindings/wildcards are inert
            // (narrowing only). The loose scrutinee has no `variants` and never
            // reaches here, so this validates exactly the typed path.
            let payload = info.payload.clone();
            validate_is_nested_payloads(bindings, &payload, ctx);
        }
        // #3971: `p as name` after `is` is `p` plus a name for the whole value
        // (bound by `gather_pattern_bindings`).
        Pattern::As { inner, .. } => check_is_pattern(inner, value_ty, variants, ctx),
        // #2641: a record pattern after `is` (parenthesised in source) is
        // checked like a `match` arm's, in a scratch scope: its depth-1 names
        // are collected separately by `gather_pattern_bindings`.
        Pattern::Record { .. } | Pattern::List { .. } => {
            ctx.push_scope();
            check_sub_pattern(pattern, value_ty, ctx);
            ctx.pop_scope();
        }
        // #474 §2.3.6: an or-pattern is legal after `is` (unlike a literal —
        // each alternative is checked by the same D5 rejection above if it is
        // one). Validate every alternative, then the same Rules 1/2 as a
        // `match` arm, via `gather_pattern_bindings` — the exact `(name, Ty)`
        // set an alternative would contribute as `is`-narrowing bindings.
        Pattern::Or(alts, _) => {
            for alt in alts {
                check_is_pattern(alt, value_ty, variants, ctx);
            }
            let mut first: Option<Vec<(String, TyId)>> = None;
            for alt in alts {
                let mut out = Vec::new();
                gather_pattern_bindings(value_ty, alt, &ctx.input.types, &mut out, tys);
                out.sort_by(|a, b| a.0.cmp(&b.0));
                match &first {
                    None => first = Some(out),
                    Some(f) => {
                        let fnames: Vec<&String> = f.iter().map(|(n, _)| n).collect();
                        let names: Vec<&String> = out.iter().map(|(n, _)| n).collect();
                        if fnames != names {
                            ctx.errors.push(
                                CompileError::new(
                                    "bynk.types.or_pattern_binding_mismatch",
                                    alt.span(),
                                    "this alternative of an or-pattern binds a different set of names than an earlier alternative",
                                )
                                .with_note("every alternative of an or-pattern must bind exactly the same set of names"),
                            );
                        }
                        for (n, t) in &out {
                            if let Some((_, ft)) = f.iter().find(|(fname, _)| fname == n)
                                && ft != t
                            {
                                ctx.errors.push(
                                    CompileError::new(
                                        "bynk.types.or_pattern_type_mismatch",
                                        alt.span(),
                                        format!(
                                            "`{n}` has type `{}` in this alternative, but `{}` in an earlier alternative of the same or-pattern",
                                            t.display(tys),
                                            ft.display(tys)
                                        ),
                                    )
                                    .with_note("every alternative of an or-pattern must give a shared binding the same type, including refinement"),
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// #710 review: validate a nested (`is`) payload pattern against its statically
/// known type — variant existence and, recursively, its own payloads. Mirrors
/// `check_pattern`'s variant checks but **binds nothing** (a nested `is` payload
/// only tests; depth-1 narrowing names are collected separately). Non-variant
/// leaves (wildcard / name binding / literal) are inert here.
fn validate_is_pattern(pattern: &Pattern, ty: TyId, ctx: &mut Ctx) {
    let tys = ctx.tys;
    // #3971: `as` names the value; the inner pattern is what is tested.
    let pattern = pattern.peel_as();
    // #2641: a nested record pattern is checked in full, in a scratch scope.
    if let Pattern::Record { .. } | Pattern::List { .. } = pattern {
        ctx.push_scope();
        check_sub_pattern(pattern, ty, ctx);
        ctx.pop_scope();
        return;
    }
    let Pattern::Variant {
        variant, bindings, ..
    } = pattern
    else {
        return;
    };
    // `variants_of` returns an owned list, so no borrow of `ctx.input` is held
    // across the error pushes / recursion below.
    let payload = match variants_of(ty, &ctx.input.types, tys) {
        None => {
            ctx.errors.push(CompileError::new(
                "bynk.types.pattern_type_mismatch",
                pattern.span(),
                format!(
                    "variant pattern `{}` cannot match a value of type `{}`",
                    variant.name,
                    ty.display(tys)
                ),
            ));
            return;
        }
        Some(vs) => match vs.into_iter().find(|v| v.name == variant.name) {
            Some(info) => info.payload,
            None => {
                let err = CompileError::new(
                    "bynk.types.unknown_variant_in_pattern",
                    pattern.span(),
                    format!(
                        "type `{}` has no variant `{}`",
                        ty.display(tys),
                        variant.name
                    ),
                );
                ctx.errors
                    .push(with_http_outcome_note(err, ctx, &variant.name, ty));
                return;
            }
        },
    };
    validate_is_nested_payloads(bindings, &payload, ctx);
}

/// #5292, #5321: an unknown-variant error (`is`, `match`, or a pattern nested in either) for
/// `Handled` or `Rejected` written in a test body against a route's `HttpResult` names what they are:
/// the variants of the `HttpOutcome` only a `system` case's address produces. One helper, so the three
/// sites cannot drift on when the note is attached.
fn with_http_outcome_note(
    err: CompileError,
    ctx: &Ctx<'_>,
    variant: &str,
    value_ty: TyId,
) -> CompileError {
    if ctx.in_test_body
        && matches!(variant, "Handled" | "Rejected")
        && matches!(&*ctx.tys.get(value_ty), Ty::HttpResult(..))
    {
        err.with_note(format!(
            "`{variant}` here is `HttpOutcome`'s: a `system` case's address produces it, and below `system` the call returns the route's own `HttpResult`"
        ))
    } else {
        err
    }
}

/// Recurse into a variant pattern's refutable payload bindings, validating each
/// against the payload field's type (#710 review). Irrefutable bindings
/// (wildcard / name) add no test and are skipped.
fn validate_is_nested_payloads(
    bindings: &[PatternBinding],
    payload: &[(String, TyId)],
    ctx: &mut Ctx,
) {
    for (i, b) in bindings.iter().enumerate() {
        let sub = b.pattern().peel_as();
        // A record pattern with only irrefutable fields is irrefutable, but
        // its field names still need checking (#2641).
        if sub.is_irrefutable() && !matches!(sub, Pattern::Record { .. } | Pattern::List { .. }) {
            continue;
        }
        let field_ty = match &b.kind {
            PatternBindingKind::Named { field, .. } => payload
                .iter()
                .find(|(n, _)| n == &field.name)
                .map(|(_, t)| t),
            PatternBindingKind::Positional { .. } => payload.get(i).map(|(_, t)| t),
        };
        if let Some(ty) = field_ty.cloned() {
            validate_is_pattern(sub, ty, ctx);
        }
    }
}

/// The bindings the `is` tests in a condition introduce when it is true: the
/// tests [`crate::narrowing::matched_is_tests`] proves matched (#1654, the rule
/// the resolver and the emitter share). Later wins on a name collision.
pub(crate) fn collect_is_bindings(expr: &Expr, ctx: &mut Ctx) -> Vec<(String, TyId)> {
    collect_is_bindings_when(expr, true, ctx)
}

/// [`collect_is_bindings`] for either outcome of the condition: `when_true ==
/// false` is the else-branch's scope (`if !(o is Some(v)) { … } else { v }`).
pub(crate) fn collect_is_bindings_when(
    expr: &Expr,
    when_true: bool,
    ctx: &mut Ctx,
) -> Vec<(String, TyId)> {
    // Memoised per (expression, outcome) in `Ctx::is_binding_cache`, at two
    // grains (review of #1695):
    // - each matched `is` test's own bindings, under `(test, true)`. A
    //   left-nested `&&` chain `t1 && … && tN` asks for each lhs subtree once
    //   per enclosing node, so each test is reached O(N) times, but its pattern
    //   walk over `expr_types` (the real work) runs once;
    // - the whole list for the asked `(expr, outcome)`, so a repeated ask (the
    //   two `check_if` calls, a re-visit) returns at once.
    // The structural walk `matched_is_tests` itself is not memoised: over a
    // chain it is O(N²) node visits in total, pointer-chasing only, which keeps
    // the scoping rule in one place (`crate::narrowing`) rather than restating
    // its table here. The collector is a pure read of `expr_types` (populated
    // before it runs) and `ctx.input.types`, so the cache is sound.
    if let Some(cached) = ctx.is_binding_cache.get(&(expr.id, when_true)) {
        return cached.clone();
    }
    let mut out = Vec::new();
    for test in crate::narrowing::matched_is_tests(expr, when_true) {
        // A test's own bindings are the same as asking for the `is` node itself
        // when true, so they share that key.
        out.extend(own_is_bindings(test, ctx));
    }
    ctx.is_binding_cache
        .insert((expr.id, when_true), out.clone());
    out
}

/// #2701: record the names the `is` tests in `cond` bind (when `cond` evaluates
/// to `when_true`) as locals scoped to `scope` — the then-branch, the else-branch
/// or the right operand of `&&`/`implies`, whichever the checker is about to bind
/// them in. Hover, go-to-definition, references and rename read these. Types come
/// from the same per-test bindings the checker binds; a name the checker does not
/// bind (a nested sub-pattern's) has no type here and is skipped.
pub(crate) fn record_is_locals(cond: &Expr, when_true: bool, scope: Span, ctx: &mut Ctx) {
    let tys = ctx.tys;
    for test in crate::narrowing::matched_is_tests(cond, when_true) {
        let ExprKind::Is { pattern, .. } = &test.kind else {
            continue;
        };
        let own = own_is_bindings(test, ctx);
        for id in pattern.bound_names() {
            let Some((_, ty)) = own.iter().rev().find(|(n, _)| *n == id.name) else {
                continue;
            };
            if matches!(&*tys.get(*ty), Ty::Error) {
                continue;
            }
            ctx.locals.record(
                id.name.clone(),
                id.span,
                crate::locals::LocalKind::Let,
                ty.display(tys),
                scope,
            );
        }
    }
}

/// One `is` test's own bindings, memoised under `(test, true)`.
fn own_is_bindings(test: &Expr, ctx: &mut Ctx) -> Vec<(String, TyId)> {
    if let Some(cached) = ctx.is_binding_cache.get(&(test.id, true)) {
        return cached.clone();
    }
    let mut own = Vec::new();
    bindings_of_is_test(test, ctx, &mut own);
    ctx.is_binding_cache.insert((test.id, true), own.clone());
    own
}

/// The bindings one `is` test introduces when it has matched.
fn bindings_of_is_test(expr: &Expr, ctx: &mut Ctx, out: &mut Vec<(String, TyId)>) {
    let tys = ctx.tys;
    let ExprKind::Is { value, pattern } = &expr.kind else {
        return;
    };
    // Recompute value type from the expr_types side-table; this avoids
    // mutating type-checking state.
    let Some(value_ty) = ctx.expr_types.get(&value.id).map(|te| te.ty) else {
        return;
    };
    // v0.13 refinement narrowing: `ident is RefinedType` re-binds the
    // identifier to the refined type in the narrowed branch.
    if let (
        ExprKind::Ident(id),
        Pattern::Variant {
            variant,
            bindings,
            type_name: None,
            ..
        },
    ) = (&value.kind, pattern.as_ref())
        && bindings.is_empty()
        && variants_of(value_ty, &ctx.input.types, tys)
            .is_none_or(|vs| !vs.iter().any(|v| v.name == variant.name))
        && let Some(decl) = ctx.input.types.get(&variant.name)
        && let TypeBody::Refined { base, .. } = &decl.body
        && compatible(value_ty, tys.intern(Ty::Base(*base)), tys)
    {
        out.push((
            id.name.clone(),
            tys.intern(Ty::Named {
                name: variant.name.clone(),
                kind: NamedKind::Refined(*base),
                args: Vec::new(),
            }),
        ));
        return;
    }
    // #3806: `xs is Lines` re-binds `xs` to the refined collection in the narrowed branch.
    if let (
        ExprKind::Ident(id),
        Pattern::Variant {
            variant,
            bindings,
            type_name: None,
            ..
        },
    ) = (&value.kind, pattern.as_ref())
        && bindings.is_empty()
        && variants_of(value_ty, &ctx.input.types, tys)
            .is_none_or(|vs| !vs.iter().any(|v| v.name == variant.name))
        && let Some(decl) = ctx.input.types.get(&variant.name)
        && let TypeBody::RefinedCollection { shape, .. } = &decl.body
        && let Some(base_ty) = resolve_type_ref(shape, &ctx.input.types, tys)
        && compatible(value_ty, base_ty, tys)
    {
        register_refined_collection(decl, &ctx.input.types, tys);
        out.push((id.name.clone(), named_ty(decl, tys)));
        return;
    }
    gather_pattern_bindings(value_ty, pattern, &ctx.input.types, out, tys);
}

fn gather_pattern_bindings(
    value_ty: TyId,
    pattern: &Pattern,
    types: &HashMap<String, Arc<TypeDecl>>,
    out: &mut Vec<(String, TyId)>,
    tys: &Types,
) {
    // #474: when Rule 2 holds, every alternative gives a shared name the same
    // type, so the first alternative's mapping is representative — recurse
    // into it alone rather than merging all alternatives. This is safe even
    // when Rule 2 does *not* hold: `check_is_pattern`'s own `Or` arm is what
    // detects and reports that mismatch (by calling this same function once
    // per alternative and comparing), so by the time this call is reached the
    // violation is already a separate diagnostic — sampling one alternative
    // here is best-effort narrowing for error recovery, not a load-bearing
    // invariant. (Do not add a `debug_assert` that all alternatives agree:
    // the negative fixtures deliberately exercise the disagreeing case.)
    if let Pattern::Or(alts, _) = pattern {
        if let Some(first) = alts.first() {
            gather_pattern_bindings(value_ty, first, types, out, tys);
        }
        return;
    }
    // #3971: `p as name` binds the whole value, then what `p` binds.
    if let Pattern::As { inner, name, .. } = pattern {
        gather_pattern_bindings(value_ty, inner, types, out, tys);
        out.push((name.name.clone(), value_ty));
        return;
    }
    // #2641: a record pattern binds its depth-1 names — shorthand fields and
    // `f: name` — at the field types, like a variant's flat payload bindings.
    if let Pattern::Record {
        type_name, fields, ..
    } = pattern
    {
        let error = tys.intern(Ty::Error);
        let record = match &*tys.get(value_ty) {
            Ty::Named {
                name,
                kind: NamedKind::Record,
                args,
            } if *name == type_name.name => types.get(name).and_then(|d| match &d.body {
                TypeBody::Record(r) => Some((d, r, args.clone())),
                _ => None,
            }),
            _ => None,
        };
        for (fname, sub) in fields {
            let bound = match sub {
                None => Some(fname),
                Some(p) => p.flat_binder(),
            };
            let Some(bound) = bound else { continue };
            let ty = record
                .as_ref()
                .and_then(|(decl, r, args)| {
                    let f = r.fields.iter().find(|f| f.name.name == fname.name)?;
                    instantiate_field_ty(decl, args, &f.type_ref, types, tys)
                })
                .unwrap_or(error);
            out.push((bound.name.clone(), ty));
        }
        return;
    }
    // #2680: a list pattern binds its depth-1 element names at the element
    // type, and `..rest` at the list's own type.
    if let Pattern::List { elems, rest, .. } = pattern {
        let error = tys.intern(Ty::Error);
        let elem_ty = match &*tys.get(value_ty) {
            Ty::List(elem) => Some(*elem),
            _ => None,
        };
        for e in elems {
            if let Some(n) = e.flat_binder() {
                out.push((n.name.clone(), elem_ty.unwrap_or(error)));
            }
        }
        if let Some(binder) = rest.as_ref().and_then(|r| r.binder.as_ref()) {
            out.push((binder.name.clone(), elem_ty.map_or(error, |_| value_ty)));
        }
        return;
    }
    let Pattern::Variant {
        variant, bindings, ..
    } = pattern
    else {
        return;
    };
    // #1663: on a pattern error (already reported by `check_is_pattern`), the
    // names the pattern would have bound are still bound — to the error type,
    // so their uses neither echo as unknown names nor raise further errors.
    let error = tys.intern(Ty::Error);
    let bind_error = |p: &Pattern, out: &mut Vec<(String, TyId)>| {
        out.extend(p.bound_names().into_iter().map(|n| (n.name.clone(), error)));
    };
    let Some(variants) = variants_of(value_ty, types, tys) else {
        bind_error(pattern, out);
        return;
    };
    let Some(info) = variants.iter().find(|v| v.name == variant.name) else {
        bind_error(pattern, out);
        return;
    };
    let any_named = bindings
        .iter()
        .any(|b| matches!(b.kind, PatternBindingKind::Named { .. }));
    if any_named {
        let payload_map: HashMap<&str, TyId> =
            info.payload.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        for b in bindings {
            if let PatternBindingKind::Named { field, pattern } = &b.kind
                && let Some(name) = pattern.flat_binder()
            {
                match payload_map.get(field.name.as_str()) {
                    Some(ty) => out.push((name.name.clone(), *ty)),
                    None => out.push((name.name.clone(), error)),
                }
            }
        }
    } else {
        for (b, (_, ty)) in bindings.iter().zip(info.payload.iter()) {
            if let Some(name) = b.pattern().flat_binder() {
                out.push((name.name.clone(), *ty));
            }
        }
        for b in bindings.iter().skip(info.payload.len()) {
            bind_error(b.pattern(), out);
        }
    }
}

/// #2808: `+` does not join strings; string interpolation is the spelling. The
/// note is always given. The rewrite is offered as machine-applicable only when
/// both operands drop into an interpolated string unchanged: a plain string
/// literal (no `\(`, quote, escape or control character, so its text reads the
/// same inside the new literal) or a name or field path of a scalar the hole
/// rule displays (ADR 0075). Anything else (a call, an arithmetic operand, an
/// opaque value) is left for the author.
fn with_interpolation_hint(
    err: CompileError,
    span: Span,
    lhs: (&Expr, TyId),
    rhs: (&Expr, TyId),
    tys: &Types,
) -> CompileError {
    let err = err.with_note(
        "`+` does not join strings; use string interpolation instead, \
         e.g. `\"hi \\(name)\"` rather than `\"hi \" + name`",
    );
    let (Some(l), Some(r)) = (interpolation_part(lhs, tys), interpolation_part(rhs, tys)) else {
        return err;
    };
    err.with_suggestion(
        "use string interpolation",
        vec![(span, format!("\"{l}{r}\""))],
        Applicability::MachineApplicable,
    )
}

/// The text `operand` contributes inside an interpolated string, or `None` when
/// it cannot be placed there safely.
fn interpolation_part((e, ty): (&Expr, TyId), tys: &Types) -> Option<String> {
    fn path(e: &Expr) -> Option<String> {
        match &e.kind {
            ExprKind::Ident(id) => Some(id.name.clone()),
            ExprKind::FieldAccess { receiver, field } => {
                Some(format!("{}.{}", path(receiver)?, field.name))
            }
            _ => None,
        }
    }
    if let ExprKind::StrLit(text, ..) = &e.kind {
        return text
            .chars()
            .all(|c| c != '\\' && c != '"' && !c.is_control())
            .then(|| text.clone());
    }
    let scalar = matches!(
        ty.base(tys),
        Some(BaseType::String | BaseType::Int | BaseType::Float | BaseType::Bool)
    );
    scalar
        .then(|| path(e).map(|p| format!("\\({p})")))
        .flatten()
}

#[cfg(test)]
mod join_ty_tests {
    use super::{BaseType, NamedKind, Ty, TyId, Types, join_ty};

    fn refined(tys: &Types, name: &str, base: BaseType) -> TyId {
        tys.intern(Ty::Named {
            name: name.to_string(),
            kind: NamedKind::Refined(base),
            args: vec![],
        })
    }
    fn base(tys: &Types, b: BaseType) -> TyId {
        tys.intern(Ty::Base(b))
    }

    /// #726: a refined type and its base join to the base, in either order
    /// (the reported `match r { Ok(e) => e, Err(m) => m }` shape).
    #[test]
    fn refined_and_its_base_widen_to_base() {
        let tys = &Types::new();
        let email = refined(tys, "Email", BaseType::String);
        let string = base(tys, BaseType::String);
        assert_eq!(join_ty(email, string, tys), Some(string));
        assert_eq!(join_ty(string, email, tys), Some(string));
    }

    /// Two distinct refined types over the same base join to that base,
    /// regardless of fold order.
    #[test]
    fn two_refined_over_same_base_join_to_base() {
        let tys = &Types::new();
        let email = refined(tys, "Email", BaseType::String);
        let user = refined(tys, "Username", BaseType::String);
        assert_eq!(join_ty(email, user, tys), Some(base(tys, BaseType::String)));
        assert_eq!(join_ty(user, email, tys), Some(base(tys, BaseType::String)));
    }

    /// Identical types join to themselves — no widening.
    #[test]
    fn identical_refined_types_are_preserved() {
        let tys = &Types::new();
        let email = refined(tys, "Email", BaseType::String);
        assert_eq!(join_ty(email, email, tys), Some(email));
    }

    /// Genuinely unrelated types have no join (still a branch-mismatch error).
    #[test]
    fn unrelated_types_have_no_join() {
        let tys = &Types::new();
        let string = base(tys, BaseType::String);
        let int = base(tys, BaseType::Int);
        assert!(join_ty(string, int, tys).is_none());
        let email = refined(tys, "Email", BaseType::String);
        assert!(join_ty(email, int, tys).is_none());
    }
}

#[cfg(test)]
mod future_witness_tests {
    use super::*;

    /// #2665: a multi-field witness can hold several future variants; every
    /// marker is shown as `_`, so none leaks into a message or a fill-in arm.
    #[test]
    fn every_future_marker_is_shown_as_a_wildcard() {
        let witness = format!(
            "Pair({o}FetchError{c}, {o}Method{c})",
            o = FUTURE_VARIANT_OPEN,
            c = FUTURE_VARIANT_CLOSE
        );
        assert_eq!(
            future_variant_witness(&witness),
            Some(("FetchError".to_string(), "Pair(_, _)".to_string()))
        );
        assert_eq!(future_variant_witness("Pair(_, _)"), None);
    }
}

#[cfg(test)]
mod retry_after_tests {
    use crate::testkit::analyse;

    fn verdict(expr: &str) -> Vec<&'static str> {
        let source = format!(
            "context t.q\n\nservice w from queue(\"jobs\") {{\n  delivery {{ deadLetter: None }}\n  on message(m: String) -> Effect[QueueResult] by Producer {{ {expr} }}\n}}\n"
        );
        analyse(&[("t/q.bynk", &source)]).categories()
    }

    #[test]
    fn a_reason_and_a_duration_are_accepted() {
        assert!(verdict("RetryAfter(\"x\", 30.seconds)").is_empty());
    }

    #[test]
    fn the_wrong_number_of_arguments_is_a_variant_arity_error() {
        assert_eq!(verdict("RetryAfter(\"x\")"), ["bynk.types.variant_arity"]);
        assert_eq!(
            verdict("RetryAfter(\"x\", 1.second, 2)"),
            ["bynk.types.variant_arity"]
        );
    }

    #[test]
    fn the_wrong_argument_type_is_an_argument_mismatch() {
        assert_eq!(
            verdict("RetryAfter(\"x\", 5)"),
            ["bynk.types.argument_mismatch"]
        );
        assert_eq!(
            verdict("RetryAfter(1, 1.second)"),
            ["bynk.types.argument_mismatch"]
        );
    }

    #[test]
    fn a_literal_outside_the_range_is_refused_on_either_side() {
        assert_eq!(
            verdict("RetryAfter(\"x\", 999.milliseconds)"),
            ["bynk.queue.retry_delay_out_of_range"]
        );
        assert_eq!(
            verdict("RetryAfter(\"x\", 25.hours)"),
            ["bynk.queue.retry_delay_out_of_range"]
        );
        assert!(verdict("RetryAfter(\"x\", 24.hours)").is_empty());
        assert!(verdict("RetryAfter(\"x\", 1.second)").is_empty());
    }
}

/// The agent a synthetic `self` record (`__<Agent>Self`) stands for.
pub(super) fn self_record_agent(record: &str) -> Option<&str> {
    record.strip_prefix("__")?.strip_suffix("Self")
}

/// #4291: `self.<name>` inside an agent handler where `<name>` is not the key.
/// An operation is refused with the supported spelling; any other name is an
/// unknown field of the agent, named by the agent.
pub(super) fn agent_self_member_error(
    agent: &str,
    field: &Ident,
    unknown: (&'static str, &str),
    ctx: &Ctx,
) -> CompileError {
    let is_op = ctx.input.agents.get(agent).is_some_and(|a| {
        a.handlers
            .iter()
            .any(|h| h.method_name.as_ref().is_some_and(|n| n.name == field.name))
    });
    let is_timer = ctx.input.agents.get(agent).is_some_and(|a| {
        a.handlers
            .iter()
            .any(|h| h.is_timer() && h.method_name.as_ref().is_some_and(|n| n.name == field.name))
    });
    if is_timer {
        return super::timers::not_callable(agent, field, false);
    }
    if is_op {
        return CompileError::new(
            "bynk.agents.self_operation",
            field.span,
            format!(
                "`self.{op}` cannot call the agent's own operation: `self` is the agent's key, \
                 not a handle to `{agent}`",
                op = field.name
            ),
        )
        .with_note(format!(
            "call it on the agent, `{agent}(key).{}(…)`",
            field.name
        ));
    }
    let (code, noun) = unknown;
    CompileError::new(
        code,
        field.span,
        format!("`self` in agent `{agent}` has no {noun} `{}`", field.name),
    )
    .with_note(
        "`self` carries the agent's key; its `store` fields are read by name, without `self`",
    )
}

/// The error for a field a record lacks. #4291: `self` in an agent handler is a
/// synthetic record, so it names the agent, never that record.
fn unknown_record_field_error(name: &str, field: &Ident, ctx: &Ctx) -> CompileError {
    if let Some(agent) = self_record_agent(name) {
        return agent_self_member_error(agent, field, ("bynk.types.unknown_field", "field"), ctx);
    }
    let error = CompileError::new(
        "bynk.types.unknown_field",
        field.span,
        format!("record type `{}` has no field `{}`", name, field.name),
    )
    // Finding #46: `decl` comes from the combined cross-file symbol
    // table — see resolver.rs:1029 for the full rationale.
    .with_note("type declared here");
    // #5297: a `trace` record holds an operation's arguments except a `Secret` or an `Authorization`:
    // the note is for the field of one the record leaves out, not for any other that is missing.
    if call_record_omits_field(name, &field.name, ctx) {
        return error.with_note(
            "a call record holds the operation's arguments except a `Secret` or an `Authorization`, which are not recorded, so `trace` cannot read them",
        );
    }
    error
}

/// #5297: whether `record` is the call record (`call_record_type_name`) of a capability operation that
/// takes a parameter named `field` its record leaves out, found from the operations the unit consumes.
fn call_record_omits_field(record: &str, field: &str, ctx: &Ctx) -> bool {
    ctx.caps.capabilities.iter().any(|(cap, info)| {
        info.ops.iter().any(|op| {
            super::call_record_type_name(cap, &op.name) == record
                && op
                    .param_names
                    .iter()
                    .zip(&op.params)
                    .any(|(n, ty)| n == field && call_record_omits_ty(*ty, ctx))
        })
    })
}

/// The error for a method a receiver type lacks. #4291: `self` in an agent handler is a synthetic
/// record, so it names the agent, never that record.
pub(super) fn method_not_found_error(type_name: &str, method: &Ident, ctx: &Ctx) -> CompileError {
    if let Some(agent) = self_record_agent(type_name) {
        return agent_self_member_error(
            agent,
            method,
            ("bynk.types.method_not_found", "method"),
            ctx,
        );
    }
    CompileError::new(
        "bynk.types.method_not_found",
        method.span,
        format!(
            "type `{type_name}` has no instance method named `{}`",
            method.name
        ),
    )
}

#[cfg(test)]
mod observation_param_hint_tests {
    use super::*;

    fn unknown(name: &str) -> CompileError {
        CompileError::new(
            "bynk.resolve.unknown_name",
            bynk_syntax::span::Span::new(0, name.len()),
            format!("unknown name `{name}`"),
        )
    }

    #[test]
    fn a_short_parameter_does_not_match_an_unrelated_short_name() {
        let params = vec!["to".to_string()];
        for name in ["x", "ab", "id"] {
            let e = suggest_observation_param(unknown(name), &params);
            assert!(e.suggestions.is_empty(), "{name}: {:?}", e.suggestions);
        }
    }

    #[test]
    fn a_short_parameter_still_matches_a_one_letter_slip() {
        let params = vec!["to".to_string()];
        let e = suggest_observation_param(unknown("too"), &params);
        assert_eq!(e.suggestions.len(), 1);
    }
}
