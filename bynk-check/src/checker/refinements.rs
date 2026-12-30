//! Refinement, literal, and zero-value logic.
//!
//! Split out of `checker.rs` (v0.29.10) verbatim; the parent module
//! re-exports these via `use refinements::*`.

use super::*;

/// #3806: the collections a length predicate can bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionKind {
    List,
    Map,
    Set,
}

impl CollectionKind {
    fn name(self) -> &'static str {
        match self {
            CollectionKind::List => "List",
            CollectionKind::Map => "Map",
            CollectionKind::Set => "Set",
        }
    }
}

/// #3806: the collection `r` is, if it is a `List`, `Map` or `Set`.
fn collection_kind(r: &TypeRef) -> Option<CollectionKind> {
    match r {
        TypeRef::List(..) => Some(CollectionKind::List),
        TypeRef::Map(..) => Some(CollectionKind::Map),
        TypeRef::Set(..) => Some(CollectionKind::Set),
        _ => None,
    }
}

/// #3806: the collection a record field of type `r` holds: a written `List`, `Map` or `Set`, or a
/// named type that is a refined collection. A collection under an `Option` is not one.
fn field_collection_kind(
    r: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Option<CollectionKind> {
    match r {
        TypeRef::Named(id) => match types.get(&id.name).map(|t| &t.body) {
            Some(TypeBody::RefinedCollection { shape, .. }) => collection_kind(shape),
            _ => None,
        },
        other => collection_kind(other),
    }
}

/// #3806: check a refinement on a collection of `kind`: only the length predicates apply, with the
/// string rules for a negative argument and an empty range. `refinement` is the whole `where`
/// clause.
fn check_collection_refinement(
    kind: CollectionKind,
    base_span: Span,
    refinement: &Refinement,
    errors: &mut Vec<CompileError>,
) {
    for ann in &refinement.annotations {
        errors.push(
            CompileError::new(
                "bynk.types.unknown_annotation",
                ann.name.span,
                format!("unknown annotation `@{}` after a refinement", ann.name.name),
            )
            .with_note("a refinement on a collection takes no annotation"),
        );
    }
    for pred in &refinement.predicates {
        // A bound written as a constant that did not resolve is reported here, as for a string.
        if pred.pending.is_some() {
            errors.extend(crate::refinement_consts::pending_errors(
                pred,
                BaseType::String,
            ));
            continue;
        }
        if !matches!(
            pred.kind,
            PredKind::MinLength(_)
                | PredKind::MaxLength(_)
                | PredKind::Length(_)
                | PredKind::NonEmpty
        ) {
            errors.push(
                CompileError::new(
                    "bynk.types.predicate_base_mismatch",
                    pred.span,
                    format!(
                        "predicate `{}` cannot be applied to base type `{}`",
                        pred.kind.name(),
                        kind.name()
                    ),
                )
                .with_label(
                    base_span,
                    format!("base type `{}` declared here", kind.name()),
                )
                .with_note(
                    "only `NonEmpty`, `MinLength`, `MaxLength` and `Length` apply to a `List`, `Map` or `Set`",
                ),
            );
            continue;
        }
        if let PredKind::MinLength(n) | PredKind::MaxLength(n) | PredKind::Length(n) = &pred.kind
            && *n < 0
        {
            errors.push(CompileError::new(
                "bynk.types.negative_length",
                pred.span,
                format!("length argument must be non-negative, got {n}"),
            ));
        }
    }
    // `NonEmpty` is `MinLength(1)` and the rest are counts, so the string rule for a range no
    // length can satisfy is the collection's too.
    if refinement.predicates.iter().all(|p| {
        p.pending.is_none()
            && matches!(
                p.kind,
                PredKind::MinLength(_)
                    | PredKind::MaxLength(_)
                    | PredKind::Length(_)
                    | PredKind::NonEmpty
            )
    }) {
        check_string_refinement_consistency(refinement, errors);
    }
}

/// #4879: an `event`'s fields get the refinement validation a `type` record's do. An event body is
/// a record body, and the checker already sees an event as the synthetic record
/// `EventDecl::as_type_decl` builds, so its fields (a collection's length bound included, #3806)
/// meet the rules a record's do.
pub(crate) fn check_event_decl(
    e: &EventDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
    errors: &mut Vec<CompileError>,
) {
    check_type_decl(&e.as_type_decl(), types, tys, errors);
}

pub(crate) fn check_type_decl(
    t: &TypeDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
    errors: &mut Vec<CompileError>,
) {
    match &t.body {
        TypeBody::RefinedCollection {
            shape,
            shape_span,
            refinement,
        } => {
            let has_predicate = refinement
                .as_ref()
                .is_some_and(|r| !r.predicates.is_empty());
            if !has_predicate {
                // A collection type carries a predicate in v1 (D3): without one it would be the
                // first nominal `List`, which is not decided.
                errors.push(
                    CompileError::new(
                        "bynk.types.collection_type_needs_refinement",
                        *shape_span,
                        format!("type `{}` names a collection with no predicate", t.name.name),
                    )
                    .with_note(
                        "a type declared over a `List`, `Map` or `Set` must carry a length predicate, \
                         such as `where MaxLength(100)`; to use the collection as it is, write it \
                         where it is used",
                    ),
                );
            } else if let Some(r) = refinement
                && let Some(kind) = collection_kind(shape)
            {
                check_collection_refinement(kind, *shape_span, r, errors);
            }
        }
        TypeBody::Refined {
            base,
            base_span,
            refinement,
        } => {
            check_refinement(*base, *base_span, refinement.as_ref(), errors);
        }
        TypeBody::Opaque {
            base,
            base_span,
            refinement,
        } => {
            // Opaque types share refinement-validity rules with refined types.
            check_refinement(*base, *base_span, refinement.as_ref(), errors);
        }
        TypeBody::Record(r) => {
            for f in &r.fields {
                if let Some(ref_r) = &f.refinement {
                    // Inline refinements on fields must apply to the field's base type.
                    if field_base_type(&f.type_ref, types).is_none()
                        && let Some(kind) = field_collection_kind(&f.type_ref, types)
                    {
                        // #3806: a refinement on a collection field.
                        check_collection_refinement(kind, f.type_ref.span(), ref_r, errors);
                    } else if let Some(b) = field_base_type(&f.type_ref, types) {
                        check_refinement(b, f.type_ref.span(), Some(ref_r), errors);
                        // #2686: an example is the field's own value only where
                        // the field is a base type; a named type's example is
                        // the type's, checked at its declaration.
                        if matches!(f.type_ref, TypeRef::Named(_)) {
                            for ann in &ref_r.annotations {
                                errors.push(
                                    CompileError::new(
                                        "bynk.types.example_on_named_field",
                                        ann.span,
                                        format!(
                                            "`@{}` on field `{}` of a named type has no effect",
                                            ann.name.name, f.name.name
                                        ),
                                    )
                                    .with_note("put the `@example` on the named type's declaration instead"),
                                );
                            }
                        }
                    } else {
                        errors.push(CompileError::new(
                            "bynk.types.field_refinement_not_base",
                            ref_r.span,
                            format!(
                                "inline refinement on field `{}` requires a base or refined type",
                                f.name.name
                            ),
                        ));
                    }
                }
            }
        }
        TypeBody::Sum(s) => {
            check_embeds(&t.name.name, s, types, errors, tys);
        }
    }
}

/// v0.154 (ADR 0178): validate a sum's declared error embeddings. Each
/// `embeds E as V` requires the named variant `V` to exist in this sum and to
/// have **exactly one payload field whose type is `E`** — that is the shape a
/// value of `E` auto-wraps into. A source type may be embedded by at most one
/// variant, so `?`'s conversion is unambiguous.
pub(crate) fn check_embeds(
    sum_name: &str,
    s: &SumBody,
    types: &HashMap<String, Arc<TypeDecl>>,
    errors: &mut Vec<CompileError>,
    tys: &Types,
) {
    let mut seen_sources: Vec<TyId> = Vec::new();
    for clause in &s.embeds {
        let Some(source_ty) = resolve_type_ref(&clause.source_type, types, tys) else {
            // An unresolvable type ref is already reported by reference
            // resolution; skip to avoid a duplicate error.
            continue;
        };
        // The named variant must exist in this sum.
        let Some(variant) = s
            .variants
            .iter()
            .find(|v| v.name.name == clause.variant.name)
        else {
            errors.push(CompileError::new(
                "bynk.types.embeds_unknown_variant",
                clause.variant.span,
                format!(
                    "`embeds … as {}` names no variant of `{}`",
                    clause.variant.name, sum_name
                ),
            ));
            continue;
        };
        // The variant must be a single-payload wrapper of the embedded type.
        if variant.payload.len() != 1 {
            errors.push(
                CompileError::new(
                    "bynk.types.embeds_variant_shape",
                    clause.span,
                    format!(
                        "`embeds … as {}` requires `{}` to have exactly one payload field, but it has {}",
                        clause.variant.name,
                        clause.variant.name,
                        variant.payload.len()
                    ),
                )
                .with_note("a value of the embedded type is wrapped into that single field"),
            );
            continue;
        }
        let field_ty = resolve_type_ref(&variant.payload[0].type_ref, types, tys);
        if let Some(field_ty) = &field_ty
            && !compatible(source_ty, *field_ty, tys)
        {
            errors.push(CompileError::new(
                "bynk.types.embeds_variant_shape",
                clause.span,
                format!(
                    "`embeds {} as {}` — but `{}`'s payload field has type `{}`, not `{}`",
                    source_ty.display(tys),
                    clause.variant.name,
                    clause.variant.name,
                    field_ty.display(tys),
                    source_ty.display(tys)
                ),
            ));
            continue;
        }
        // The same source type may be embedded once at most (unambiguous `?`).
        if seen_sources.iter().any(|t| compatible(*t, source_ty, tys)) {
            errors.push(CompileError::new(
                "bynk.types.embeds_ambiguous",
                clause.span,
                format!(
                    "`{}` is embedded more than once by `{}` — the conversion would be ambiguous",
                    source_ty.display(tys),
                    sum_name
                ),
            ));
            continue;
        }
        seen_sources.push(source_ty);
    }
}

/// #4921: what an inline field refinement means for a value written into the field when its record
/// is built. The one function the checker (to refuse a literal) and the emitter (to decide which
/// fields still need a run-time check) both ask, so the two cannot disagree: the emitter discharges
/// a field only when this says [`FieldBound::Satisfied`], and every other answer that has a bound is
/// checked at run time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldBound {
    /// The field has no inline refinement on a scalar or a collection: nothing to check.
    Unbounded,
    /// The value is a literal that satisfies every predicate: checked now, nothing at run time.
    Satisfied,
    /// The value is a literal that fails `predicate`: a compile-time refusal.
    Violated { predicate: String, literal: String },
    /// The value is not a literal (or has no value here, as a shorthand): checked at run time.
    Runtime,
}

/// [`FieldBound`] for `value` written into `field` of a record declared against `types`.
pub fn field_bound(
    field: &RecordField,
    value: Option<&Expr>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> FieldBound {
    let Some(refinement) = field.refinement.as_ref() else {
        return FieldBound::Unbounded;
    };
    if refinement.predicates.is_empty() {
        return FieldBound::Unbounded;
    }
    let Some(base) = field_base_type(&field.type_ref, types) else {
        // #3806: a length bound on a collection field. No collection has a literal form that
        // is admitted (a `Lines` is built by `.of`), so the count is always checked as the
        // record is built.
        return if field_collection_kind(&field.type_ref, types).is_some() {
            FieldBound::Runtime
        } else {
            FieldBound::Unbounded
        };
    };
    let Some(lit) = value.and_then(const_literal) else {
        return FieldBound::Runtime;
    };
    if !literal_matches_base(&lit, base) {
        return FieldBound::Runtime;
    }
    match first_failed_predicate(refinement, &lit) {
        Some(failed) => FieldBound::Violated {
            predicate: failed.name().to_string(),
            literal: lit.display(),
        },
        None => FieldBound::Satisfied,
    }
}

/// #4921: refuse a literal written into a record field whose inline refinement it fails, with the
/// code a literal in a refined position draws.
pub(crate) fn check_field_literal(
    record: &str,
    field: &RecordField,
    value: &Expr,
    types: &HashMap<String, Arc<TypeDecl>>,
    errors: &mut Vec<CompileError>,
) {
    if let FieldBound::Violated { predicate, literal } = field_bound(field, Some(value), types) {
        errors.push(
            CompileError::new(
                "bynk.refine.literal_violates",
                value.span,
                format!(
                    "literal {literal} does not satisfy `{predicate}` required by field `{}` of `{record}`",
                    field.name.name
                ),
            )
            .with_label(field.name.span, "field declared here"),
        );
    }
}

/// The base type of a field's type-ref (chasing through named refined types).
fn field_base_type(r: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> Option<BaseType> {
    match r {
        TypeRef::Base(b, _) => Some(*b),
        TypeRef::Named(id) => match types.get(&id.name).map(|t| &t.body) {
            Some(TypeBody::Refined { base, .. }) => Some(*base),
            _ => None,
        },
        _ => None,
    }
}

/// The implicit base type of a TypeDecl whose constructor would be `T.of`:
/// Refined and Opaque types alike share the `of(base) -> Result[T, _]` shape.
/// Returns None for record / sum types.
pub(crate) fn type_decl_base(decl: &TypeDecl) -> Option<BaseType> {
    match &decl.body {
        TypeBody::Refined { base, .. } => Some(*base),
        TypeBody::Opaque { base, .. } => Some(*base),
        _ => None,
    }
}

/// The refinement attached to a refined or opaque type declaration, if any.
pub(crate) fn type_decl_refinement(decl: &TypeDecl) -> Option<&Refinement> {
    match &decl.body {
        TypeBody::Refined { refinement, .. } | TypeBody::Opaque { refinement, .. } => {
            refinement.as_ref()
        }
        _ => None,
    }
}

/// Extract a compile-time literal from an expression, if it is one v0.9.4's
/// static refinement check accepts: an int/string/bool/unit literal, or a unary
/// minus applied directly to an int literal. Anything else (arithmetic, idents,
/// calls) is not statically evaluated and keeps the runtime `Result` path.
pub(crate) fn const_literal(e: &Expr) -> Option<ConstLit> {
    match &e.kind {
        ExprKind::IntLit { value: n, .. } => Some(ConstLit::Int(*n)),
        ExprKind::FloatLit { value, .. } => Some(ConstLit::Float(*value)),
        ExprKind::DecimalLit { coef, scale, .. } => Some(ConstLit::Decimal(coef.clone(), *scale)),
        ExprKind::DurationLit { millis, .. } => Some(ConstLit::Duration(*millis)),
        ExprKind::StrLit(s, ..) => Some(ConstLit::Str(s.clone())),
        ExprKind::BoolLit(b) => Some(ConstLit::Bool(*b)),
        ExprKind::UnitLit => Some(ConstLit::Unit),
        ExprKind::UnaryOp(UnaryOp::Neg, inner) => match &inner.kind {
            ExprKind::IntLit { value: n, .. } => Some(ConstLit::Int(n.checked_neg()?)),
            ExprKind::FloatLit { value, .. } => Some(ConstLit::Float(-*value)),
            ExprKind::DecimalLit { coef, scale, .. } => {
                Some(ConstLit::Decimal(format!("-{coef}"), *scale))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Evaluate a single predicate against a constant literal. A predicate whose
/// expected base type doesn't match the literal (e.g. a length predicate on an
/// int) returns `true` here — the base/predicate mismatch is a declaration-time
/// error reported by `check_refinement`, not a construction concern. String
/// length is measured in code points (#3949), the unit the emitted run-time
/// check (`__bynkCodePointLength`), `chars()` and OpenAPI's `maxLength` use too.
pub(crate) fn eval_predicate(pred: &PredKind, lit: &ConstLit) -> bool {
    match (pred, lit) {
        (PredKind::NonNegative, ConstLit::Int(n)) => *n >= 0,
        (PredKind::Positive, ConstLit::Int(n)) => *n > 0,
        (PredKind::InRange(lo, hi), ConstLit::Int(n)) => lo.value <= *n && *n <= hi.value,
        (PredKind::NonNegative, ConstLit::Float(v)) => *v >= 0.0,
        (PredKind::Positive, ConstLit::Float(v)) => *v > 0.0,
        (PredKind::InRangeF(lo, hi), ConstLit::Float(v)) => lo.value <= *v && *v <= hi.value,
        (PredKind::NonNegative, ConstLit::Decimal(c, _)) => bynk_syntax::decimal::sign(c) >= 0,
        (PredKind::Positive, ConstLit::Decimal(c, _)) => bynk_syntax::decimal::sign(c) > 0,
        (PredKind::InRangeD(lo, hi), ConstLit::Decimal(c, s)) => {
            use std::cmp::Ordering::Greater;
            bynk_syntax::decimal::cmp(&lo.coef, lo.scale, c, *s) != Greater
                && bynk_syntax::decimal::cmp(c, *s, &hi.coef, hi.scale) != Greater
        }
        (PredKind::NonNegative, ConstLit::Duration(ms)) => *ms >= 0,
        (PredKind::Positive, ConstLit::Duration(ms)) => *ms > 0,
        (PredKind::InRangeDur(lo, hi), ConstLit::Duration(ms)) => {
            lo.millis <= *ms && *ms <= hi.millis
        }
        (PredKind::AtLeast(b), lit) => {
            bound_cmp(b, lit).is_none_or(|o| o != std::cmp::Ordering::Less)
        }
        (PredKind::AtMost(b), lit) => {
            bound_cmp(b, lit).is_none_or(|o| o != std::cmp::Ordering::Greater)
        }
        (PredKind::MinLength(k), ConstLit::Str(s)) => s.chars().count() as i64 >= *k,
        (PredKind::MaxLength(k), ConstLit::Str(s)) => (s.chars().count() as i64) <= *k,
        (PredKind::Length(k), ConstLit::Str(s)) => s.chars().count() as i64 == *k,
        (PredKind::NonEmpty, ConstLit::Str(s)) => !s.is_empty(),
        (PredKind::IsoDate, ConstLit::Str(s)) => bynk_syntax::ast::is_iso_date(s),
        (PredKind::Cron, ConstLit::Str(s)) => bynk_syntax::cron::is_cron_expression(s).is_ok(),
        (PredKind::Matches(pat), ConstLit::Str(s)) => {
            // Evaluated with the same engine semantics the emitted
            // `RegExp` runs under (ECMAScript, Unicode mode, the pattern's
            // own leading flags; #3950).
            let (pat, flags) = bynk_syntax::ast::matches_pattern_and_flags(pat);
            regress::Regex::with_flags(&format!("^(?:{pat})$"), flags.as_str())
                .map(|re| re.find(s).is_some())
                .unwrap_or(false)
        }
        _ => true,
    }
}

/// #3948: how the literal compares with a one-sided bound (`lit` against
/// `bound`), or `None` when they are of different bases (a base/predicate
/// mismatch, reported at the declaration).
fn bound_cmp(bound: &PredBound, lit: &ConstLit) -> Option<std::cmp::Ordering> {
    match (bound, lit) {
        (PredBound::Int(b), ConstLit::Int(n)) => Some(n.cmp(&b.value)),
        (PredBound::Float(b), ConstLit::Float(v)) => v.partial_cmp(&b.value),
        (PredBound::Decimal(b), ConstLit::Decimal(c, s)) => {
            Some(bynk_syntax::decimal::cmp(c, *s, &b.coef, b.scale))
        }
        (PredBound::Duration(b), ConstLit::Duration(ms)) => Some(ms.cmp(&b.millis)),
        _ => None,
    }
}

/// The first predicate the literal fails, or `None` if it satisfies them all.
pub(crate) fn first_failed_predicate<'a>(
    refinement: &'a Refinement,
    lit: &ConstLit,
) -> Option<&'a PredKind> {
    // #1651: the runtime checks' order, so a literal rejected here names the
    // predicate the boundary would.
    bynk_syntax::ast::in_check_order(&refinement.predicates, |p| &p.kind)
        .into_iter()
        .find(|p| !eval_predicate(&p.kind, lit))
        .map(|p| &p.kind)
}

/// `LocaleTag`'s refinement, read once from the firstparty `bynk.locale.types`
/// source — the single source of truth the emitter also lowers to a
/// `new RegExp(...)`. `None` only if that type ever loses its refinement or the
/// firstparty source stops parsing (both guarded elsewhere), in which case the
/// tag check below accepts everything rather than spuriously rejecting.
fn locale_tag_refinement() -> Option<&'static Refinement> {
    use std::sync::OnceLock;
    static REFINEMENT: OnceLock<Option<Refinement>> = OnceLock::new();
    REFINEMENT
        .get_or_init(|| {
            let src = crate::firstparty::BYNK_LOCALE_TYPES_SRC;
            let tokens = bynk_syntax::lexer::tokenize(src).ok()?;
            let unit = bynk_syntax::parser::parse_unit(&tokens, src).ok()?;
            let bynk_syntax::ast::SourceUnit::Commons(commons) = unit else {
                return None;
            };
            commons.items.iter().find_map(|item| match item {
                CommonsItem::Type(t) if t.name.name == "LocaleTag" => {
                    type_decl_refinement(t).cloned()
                }
                _ => None,
            })
        })
        .as_ref()
}

/// The pattern `LocaleTag`'s refinement matches against, for a diagnostic that
/// names it. `None` if the type carries no `Matches` predicate.
pub fn locale_tag_pattern() -> Option<&'static str> {
    locale_tag_refinement()?.predicates.iter().find_map(|p| {
        if let PredKind::Matches(pat) = &p.kind {
            Some(pat.as_str())
        } else {
            None
        }
    })
}

/// Whether `tag` satisfies `LocaleTag`'s refinement — the check behind
/// `bynk.messages.invalid_locale_tag`. Evaluated with the same regex-engine
/// semantics (`regress`, anchored, no flags) the emitted `new RegExp(...)`
/// runs under, so a tag accepted here is one the runtime cast is honest about.
pub fn locale_tag_accepts(tag: &str) -> bool {
    match locale_tag_refinement() {
        Some(refinement) => {
            first_failed_predicate(refinement, &ConstLit::Str(tag.to_string())).is_none()
        }
        None => true,
    }
}

pub(crate) fn literal_matches_base(lit: &ConstLit, base: BaseType) -> bool {
    matches!(
        (lit, base),
        (ConstLit::Int(_), BaseType::Int)
            | (ConstLit::Str(_), BaseType::String)
            | (ConstLit::Bool(_), BaseType::Bool)
            | (ConstLit::Float(_), BaseType::Float)
            | (ConstLit::Decimal(..), BaseType::Decimal)
            | (ConstLit::Duration(_), BaseType::Duration)
    )
}

/// v0.9.4: expected-type-directed literal admission. When a position expects a
/// **refined** type `T` and `expr` is a compile-time literal of `T`'s base, the
/// literal takes the type `T` directly (the emitter lowers it to an inline brand
/// cast, `(lit as T)` — ADR 0182); a literal that violates the refinement is a
/// compile error. Returns `None` when no refined type is expected (so the caller
/// keeps the literal's base type) — `.of` remains the only constructor for
/// runtime values.
/// Opaque types are intentionally excluded: their representation is hidden, so
/// they are still built via `T.of(...)`.
///
/// Looks through one `Effect[_]` layer first (Locale capability track, slice 1,
/// #844): a `stub Cap.op() returns <lit>` RHS is checked as a bare tail value
/// against the op's full `Effect[T]` return type (§tail-position auto-lift
/// handles the reverse direction, wrapping a matched bare value back up to
/// `Effect[T]`), so a refined `T` reached only through that wrapper must still
/// be visible here or the literal falls back to its unrefined base type and the
/// auto-lift's own `compatible` check then rejects it.
pub(crate) fn admit_refined_literal(
    expr: &Expr,
    expected: Option<TyId>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let input = ctx.input;
    admit_refined_literal_in(expr, expected, &input.types, ctx)
}

/// [`admit_refined_literal`] against an explicit declaration table: the one
/// that declares `expected`'s names. #2025: a cross-context argument's
/// parameter type is named in the consumed context's table, so a literal
/// passed straight to it is checked against the callee's declaration, not
/// whatever the caller binds under that name (or nothing, when the caller
/// has no `uses` of the declaring commons).
pub(crate) fn admit_refined_literal_in(
    expr: &Expr,
    expected: Option<TyId>,
    types: &HashMap<String, Arc<TypeDecl>>,
    ctx: &mut Ctx,
) -> Option<TyId> {
    let tys = ctx.tys;
    let expected = match expected.map(|e| tys.get(e)).as_deref() {
        Some(Ty::Effect(inner)) => Some(*inner),
        _ => expected,
    };
    let expected_node = expected.map(|e| tys.get(e));
    let Some(Ty::Named {
        name,
        kind: NamedKind::Refined(base),
        ..
    }) = expected_node.as_deref()
    else {
        return None;
    };
    let lit = const_literal(expr)?;
    if !literal_matches_base(&lit, *base) {
        return None;
    }
    let decl = types.get(name)?.clone();
    if let Some(refinement) = type_decl_refinement(&decl)
        && let Some(failed) = first_failed_predicate(refinement, &lit)
    {
        ctx.errors.push(CompileError::new(
            "bynk.refine.literal_violates",
            expr.span,
            format!(
                "literal {} does not satisfy `{}` required by type `{}`",
                lit.display(),
                failed.name(),
                name
            ),
        ));
    }
    Some(named_ty(&decl, tys))
}

pub(crate) fn check_refinement(
    base: BaseType,
    base_span: Span,
    refinement: Option<&Refinement>,
    errors: &mut Vec<CompileError>,
) {
    let Some(refinement) = refinement else {
        return;
    };

    check_refinement_annotations(base, refinement, errors);

    for pred in &refinement.predicates {
        // #3951: a constant that did not resolve to a literal is reported
        // here; the predicate's own kind is a placeholder until it does.
        if pred.pending.is_some() {
            errors.extend(crate::refinement_consts::pending_errors(pred, base));
            continue;
        }
        if !pred_applies_to(&pred.kind, base) {
            // v0.21: `InRange` bounds must match the numeric base type —
            // `Float where InRange(0, 1)` is the no-coercion rule applied
            // to refinement bounds, not a predicate/base mismatch.
            let numeric_bound_mismatch = matches!(
                (&pred.kind, base),
                (
                    PredKind::InRange(_, _),
                    BaseType::Float | BaseType::Decimal | BaseType::Duration
                ) | (
                    PredKind::InRangeF(_, _),
                    BaseType::Int | BaseType::Decimal | BaseType::Duration
                ) | (
                    PredKind::InRangeD(_, _),
                    BaseType::Int | BaseType::Float | BaseType::Duration
                ) | (
                    PredKind::InRangeDur(_, _),
                    BaseType::Int | BaseType::Float | BaseType::Decimal
                )
            ) || matches!(
                &pred.kind,
                PredKind::AtLeast(b) | PredKind::AtMost(b)
                    if is_ordered_numeric(base) && b.base() != base
            );
            if numeric_bound_mismatch {
                let (pred_name, bounds) = match &pred.kind {
                    PredKind::InRange(..) => ("InRange", "`Int`"),
                    PredKind::InRangeF(..) => ("InRange", "`Float`"),
                    PredKind::InRangeD(..) => ("InRange", "`Decimal`"),
                    PredKind::InRangeDur(..) => ("InRange", "`Duration`"),
                    PredKind::AtLeast(b) => ("AtLeast", bound_type_name(b)),
                    PredKind::AtMost(b) => ("AtMost", bound_type_name(b)),
                    _ => ("InRange", "`Decimal`"),
                };
                let want = match (base, pred_name) {
                    (BaseType::Float, "InRange") => "`InRange(0.0, 1.0)`".to_string(),
                    (BaseType::Decimal, "InRange") => "`InRange(0.00d, 1.00d)`".to_string(),
                    (BaseType::Duration, "InRange") => "`InRange(1.second, 1.day)`".to_string(),
                    (_, "InRange") => "`InRange(0, 1)`".to_string(),
                    (BaseType::Float, n) => format!("`{n}(0.0)`"),
                    (BaseType::Decimal, n) => format!("`{n}(0.00d)`"),
                    (BaseType::Duration, n) => format!("`{n}(1.second)`"),
                    (_, n) => format!("`{n}(0)`"),
                };
                errors.push(
                    CompileError::new(
                        "bynk.types.no_numeric_coercion",
                        pred.span,
                        format!(
                            "`{pred_name}` bounds are {bounds} literals, but the base type is `{}`",
                            base.name()
                        ),
                    )
                    .with_label(
                        base_span,
                        format!("base type `{}` declared here", base.name()),
                    )
                    .with_note(format!(
                        "refinement bounds must match the base type — e.g. {want}"
                    )),
                );
                continue;
            }
            errors.push(
                CompileError::new(
                    "bynk.types.predicate_base_mismatch",
                    pred.span,
                    format!(
                        "predicate `{}` cannot be applied to base type `{}`",
                        pred.kind.name(),
                        base.name()
                    ),
                )
                .with_label(
                    base_span,
                    format!("base type `{}` declared here", base.name()),
                )
                .with_note(predicate_base_help(pred.kind.name())),
            );
        }
        match &pred.kind {
            PredKind::Matches(literal) => {
                // Validate with ECMAScript semantics (the `regress` engine):
                // the emitted check runs the pattern under JS `RegExp`, so a
                // pattern the Rust `regex` crate accepts but JS rejects
                // (`(?P<name>…)`) would otherwise compile cleanly and then
                // throw at runtime — a 500 on the request path instead of a
                // compile error. #3950: in Unicode mode (`u`), as the kernel's
                // regex literals are, and with their leading flag group.
                let max_len = refinement
                    .predicates
                    .iter()
                    .filter_map(|p| match p.kind {
                        PredKind::MaxLength(n) | PredKind::Length(n) => Some(n),
                        // `IsoDate` admits only `YYYY-MM-DD`.
                        PredKind::IsoDate => Some(10),
                        _ => None,
                    })
                    .min();
                let refused = check_matches_pattern(literal, pred.span, max_len).err();
                // A bounded polynomial pattern is only a warning, so it still runs.
                if refused
                    .as_ref()
                    .is_none_or(|e| e.category == "bynk.types.polynomial_regex_capped")
                {
                    errors.extend(inline_flags_warning(literal, pred.span));
                    errors.extend(repeated_group_name_warning(literal, pred.span));
                }
                errors.extend(refused);
            }
            PredKind::InRange(lo, hi) => {
                if lo.value > hi.value {
                    errors.push(
                        CompileError::new(
                            "bynk.types.inverted_range",
                            pred.span,
                            format!(
                                "`InRange({}, {})` has its bounds inverted (`min` must be ≤ `max`)",
                                lo.value, hi.value
                            ),
                        )
                        // v0.40 (ADR 0073): a machine-applicable swap — replace
                        // each bound's text with the other's, in place.
                        .with_suggestion(
                            "swap the bounds",
                            vec![
                                (lo.span, hi.value.to_string()),
                                (hi.span, lo.value.to_string()),
                            ],
                            Applicability::MachineApplicable,
                        ),
                    );
                }
            }
            PredKind::InRangeF(lo, hi) => {
                if lo.value > hi.value {
                    errors.push(
                        CompileError::new(
                            "bynk.types.inverted_range",
                            pred.span,
                            format!(
                                "`InRange({}, {})` has its bounds inverted (`min` must be ≤ `max`)",
                                lo.lexeme, hi.lexeme
                            ),
                        )
                        .with_suggestion(
                            "swap the bounds",
                            vec![(lo.span, hi.lexeme.clone()), (hi.span, lo.lexeme.clone())],
                            Applicability::MachineApplicable,
                        ),
                    );
                }
            }
            PredKind::InRangeD(lo, hi) => {
                if bynk_syntax::decimal::cmp(&lo.coef, lo.scale, &hi.coef, hi.scale)
                    == std::cmp::Ordering::Greater
                {
                    errors.push(
                        CompileError::new(
                            "bynk.types.inverted_range",
                            pred.span,
                            format!(
                                "`InRange({}, {})` has its bounds inverted (`min` must be ≤ `max`)",
                                lo.lexeme, hi.lexeme
                            ),
                        )
                        .with_suggestion(
                            "swap the bounds",
                            vec![(lo.span, hi.lexeme.clone()), (hi.span, lo.lexeme.clone())],
                            Applicability::MachineApplicable,
                        ),
                    );
                }
            }
            PredKind::InRangeDur(lo, hi) => {
                if lo.millis > hi.millis {
                    errors.push(
                        CompileError::new(
                            "bynk.types.inverted_range",
                            pred.span,
                            format!(
                                "`InRange({}, {})` has its bounds inverted (`min` must be ≤ `max`)",
                                lo.lexeme, hi.lexeme
                            ),
                        )
                        .with_suggestion(
                            "swap the bounds",
                            vec![(lo.span, hi.lexeme.clone()), (hi.span, lo.lexeme.clone())],
                            Applicability::MachineApplicable,
                        ),
                    );
                }
            }
            PredKind::MinLength(n) | PredKind::MaxLength(n) | PredKind::Length(n) => {
                if *n < 0 {
                    errors.push(CompileError::new(
                        "bynk.types.negative_length",
                        pred.span,
                        format!("length argument must be non-negative, got {n}"),
                    ));
                }
            }
            PredKind::AtLeast(_)
            | PredKind::AtMost(_)
            | PredKind::NonNegative
            | PredKind::Positive
            | PredKind::NonEmpty
            | PredKind::IsoDate
            | PredKind::Cron => {}
        }
    }

    let all_compatible = refinement
        .predicates
        .iter()
        .all(|p| pred_applies_to(&p.kind, base));
    if !all_compatible {
        return;
    }
    match base {
        BaseType::Int => check_int_refinement_consistency(refinement, errors),
        // #3806, slice 5: a `Bytes` takes the length predicates, whose range rules are a string's.
        BaseType::String | BaseType::Bytes => {
            check_string_refinement_consistency(refinement, errors)
        }
        BaseType::Bool => {}
        BaseType::Float => check_float_refinement_consistency(refinement, errors),
        // #3948: `Duration` takes the numeric predicates; `Instant` takes none, so a refined
        // one is rejected upstream.
        BaseType::Duration => check_duration_refinement_consistency(refinement, errors),
        BaseType::Instant => {}
        // #2622: an inverted `InRange` is reported above; #3948: bounds that
        // contradict each other across predicates are reported here.
        BaseType::Decimal => check_decimal_refinement_consistency(refinement, errors),
    }
}

fn pred_applies_to(pred: &PredKind, base: BaseType) -> bool {
    // #3948: a one-sided bound applies to an ordered numeric base whose own
    // literal it is; a bound of another type is `no_numeric_coercion`.
    if let PredKind::AtLeast(b) | PredKind::AtMost(b) = pred {
        return is_ordered_numeric(base) && b.base() == base;
    }
    matches!(
        (pred, base),
        (PredKind::Matches(_), BaseType::String)
            | (PredKind::InRange(_, _), BaseType::Int)
            | (PredKind::InRangeF(_, _), BaseType::Float)
            | (PredKind::InRangeD(_, _), BaseType::Decimal)
            | (PredKind::InRangeDur(_, _), BaseType::Duration)
            | (PredKind::MinLength(_), BaseType::String | BaseType::Bytes)
            | (PredKind::MaxLength(_), BaseType::String | BaseType::Bytes)
            | (PredKind::Length(_), BaseType::String | BaseType::Bytes)
            | (
                PredKind::NonNegative,
                BaseType::Int | BaseType::Float | BaseType::Decimal | BaseType::Duration
            )
            | (
                PredKind::Positive,
                BaseType::Int | BaseType::Float | BaseType::Decimal | BaseType::Duration
            )
            | (PredKind::NonEmpty, BaseType::String | BaseType::Bytes)
            | (PredKind::IsoDate, BaseType::String)
            | (PredKind::Cron, BaseType::String)
    )
}

/// #3948: the bases the numeric predicates (`InRange`, `AtLeast`, `AtMost`) apply to.
fn is_ordered_numeric(base: BaseType) -> bool {
    matches!(
        base,
        BaseType::Int | BaseType::Float | BaseType::Decimal | BaseType::Duration
    )
}

fn bound_type_name(b: &PredBound) -> &'static str {
    match b {
        PredBound::Int(_) => "`Int`",
        PredBound::Float(_) => "`Float`",
        PredBound::Decimal(_) => "`Decimal`",
        PredBound::Duration(_) => "`Duration`",
    }
}

fn predicate_base_help(name: &str) -> &'static str {
    match name {
        "Matches" | "MinLength" | "MaxLength" | "Length" | "NonEmpty" | "IsoDate" | "Cron" => {
            "this predicate applies to `String` only"
        }
        "NonNegative" | "Positive" => {
            "this predicate applies to `Int`, `Float`, `Decimal` and `Duration` only"
        }
        "InRange" | "AtLeast" | "AtMost" => {
            "this predicate applies to `Int`, `Float`, `Decimal` and `Duration` only, with bounds matching the base"
        }
        _ => "see the documentation for valid predicate-base combinations",
    }
}

pub(crate) fn check_int_refinement_consistency(
    refinement: &Refinement,
    errors: &mut Vec<CompileError>,
) {
    let mut lo: i64 = i64::MIN;
    let mut hi: i64 = i64::MAX;
    for p in &refinement.predicates {
        match &p.kind {
            PredKind::Positive => lo = lo.max(1),
            PredKind::NonNegative => lo = lo.max(0),
            PredKind::InRange(a, b) => {
                lo = lo.max(a.value);
                hi = hi.min(b.value);
            }
            PredKind::AtLeast(PredBound::Int(a)) => lo = lo.max(a.value),
            PredKind::AtMost(PredBound::Int(b)) => hi = hi.min(b.value),
            _ => {}
        }
    }
    if lo > hi {
        errors.push(
            CompileError::new(
                "bynk.types.empty_refinement",
                refinement.span,
                "this refinement has no valid values — the predicates contradict each other",
            )
            .with_note(format!(
                "the effective range is `{lo}..={hi}`, which is empty"
            )),
        );
    }
}

pub(crate) fn check_float_refinement_consistency(
    refinement: &Refinement,
    errors: &mut Vec<CompileError>,
) {
    let mut lo = f64::NEG_INFINITY;
    let mut hi = f64::INFINITY;
    // `Positive` excludes the lower endpoint (0.0 itself is not positive).
    let mut lo_exclusive = false;
    for p in &refinement.predicates {
        match &p.kind {
            PredKind::Positive if 0.0 >= lo => {
                lo = 0.0;
                lo_exclusive = true;
            }
            PredKind::NonNegative if 0.0 > lo => {
                lo = 0.0;
                lo_exclusive = false;
            }
            PredKind::InRangeF(a, b) => {
                if a.value > lo {
                    lo = a.value;
                    lo_exclusive = false;
                }
                hi = hi.min(b.value);
            }
            PredKind::AtLeast(PredBound::Float(a)) if a.value > lo => {
                lo = a.value;
                lo_exclusive = false;
            }
            PredKind::AtMost(PredBound::Float(b)) => hi = hi.min(b.value),
            _ => {}
        }
    }
    if lo > hi || (lo == hi && lo_exclusive) {
        errors.push(
            CompileError::new(
                "bynk.types.empty_refinement",
                refinement.span,
                "this refinement has no valid values — the predicates contradict each other",
            )
            .with_note(format!(
                "the effective range is `{lo}..={hi}`{}, which is empty",
                if lo_exclusive {
                    " (lower bound exclusive)"
                } else {
                    ""
                }
            )),
        );
    }
}

/// #3948: the `Duration` twin of the integer check, over milliseconds.
pub(crate) fn check_duration_refinement_consistency(
    refinement: &Refinement,
    errors: &mut Vec<CompileError>,
) {
    let mut lo: i64 = i64::MIN;
    let mut hi: i64 = i64::MAX;
    for p in &refinement.predicates {
        match &p.kind {
            PredKind::Positive => lo = lo.max(1),
            PredKind::NonNegative => lo = lo.max(0),
            // An inverted range is `inverted_range`'s to report, once.
            PredKind::InRangeDur(a, b) if a.millis <= b.millis => {
                lo = lo.max(a.millis);
                hi = hi.min(b.millis);
            }
            PredKind::AtLeast(PredBound::Duration(a)) => lo = lo.max(a.millis),
            PredKind::AtMost(PredBound::Duration(b)) => hi = hi.min(b.millis),
            _ => {}
        }
    }
    if lo > hi {
        errors.push(
            CompileError::new(
                "bynk.types.empty_refinement",
                refinement.span,
                "this refinement has no valid values — the predicates contradict each other",
            )
            .with_note(format!(
                "the effective range is `{lo}..={hi}` milliseconds, which is empty"
            )),
        );
    }
}

/// #3948: the `Decimal` check — a lower bound above an upper bound, across
/// `InRange`, `AtLeast`, `AtMost`, `NonNegative` and `Positive`.
pub(crate) fn check_decimal_refinement_consistency(
    refinement: &Refinement,
    errors: &mut Vec<CompileError>,
) {
    use bynk_syntax::decimal::cmp;
    use std::cmp::Ordering;
    // (coefficient, scale, exclusive)
    let mut lo: Option<(String, u32, bool)> = None;
    let mut hi: Option<(String, u32)> = None;
    let raise = |lo: &mut Option<(String, u32, bool)>, c: &str, s: u32, excl: bool| {
        let replace = match lo {
            None => true,
            Some((lc, ls, lx)) => match cmp(c, s, lc, *ls) {
                Ordering::Greater => true,
                Ordering::Equal => excl && !*lx,
                Ordering::Less => false,
            },
        };
        if replace {
            *lo = Some((c.to_string(), s, excl));
        }
    };
    for p in &refinement.predicates {
        match &p.kind {
            PredKind::Positive => raise(&mut lo, "0", 0, true),
            PredKind::NonNegative => raise(&mut lo, "0", 0, false),
            // An inverted range is `inverted_range`'s to report, once.
            PredKind::InRangeD(a, b)
                if cmp(&a.coef, a.scale, &b.coef, b.scale) != Ordering::Greater =>
            {
                raise(&mut lo, &a.coef, a.scale, false);
                if hi
                    .as_ref()
                    .is_none_or(|(c, s)| cmp(&b.coef, b.scale, c, *s) == Ordering::Less)
                {
                    hi = Some((b.coef.clone(), b.scale));
                }
            }
            PredKind::AtLeast(PredBound::Decimal(a)) => raise(&mut lo, &a.coef, a.scale, false),
            PredKind::AtMost(PredBound::Decimal(b))
                if hi
                    .as_ref()
                    .is_none_or(|(c, s)| cmp(&b.coef, b.scale, c, *s) == Ordering::Less) =>
            {
                hi = Some((b.coef.clone(), b.scale));
            }
            _ => {}
        }
    }
    if let (Some((lc, ls, lx)), Some((hc, hs))) = (&lo, &hi) {
        let o = cmp(lc, *ls, hc, *hs);
        if o == Ordering::Greater || (o == Ordering::Equal && *lx) {
            errors.push(
                CompileError::new(
                    "bynk.types.empty_refinement",
                    refinement.span,
                    "this refinement has no valid values — the predicates contradict each other",
                )
                .with_note(format!(
                    "the effective range is `{}..={}`{}, which is empty",
                    bynk_syntax::decimal::render(lc, *ls),
                    bynk_syntax::decimal::render(hc, *hs),
                    if *lx { " (lower bound exclusive)" } else { "" }
                )),
            );
        }
    }
}

pub(crate) fn check_string_refinement_consistency(
    refinement: &Refinement,
    errors: &mut Vec<CompileError>,
) {
    let mut min_len: i64 = 0;
    let mut max_len: i64 = i64::MAX;
    let mut exact_len: Option<i64> = None;
    for p in &refinement.predicates {
        match &p.kind {
            PredKind::MinLength(n) => min_len = min_len.max(*n),
            PredKind::MaxLength(n) => max_len = max_len.min(*n),
            PredKind::NonEmpty => min_len = min_len.max(1),
            // #2867: `YYYY-MM-DD` is exactly ten characters.
            PredKind::IsoDate => {
                min_len = min_len.max(10);
                max_len = max_len.min(10);
            }
            // #3873: `* * * * *` is the shortest valid schedule, nine characters.
            PredKind::Cron => min_len = min_len.max(9),
            PredKind::Length(n) => {
                if let Some(prev) = exact_len {
                    if prev != *n {
                        errors.push(CompileError::new(
                            "bynk.types.empty_refinement",
                            refinement.span,
                            format!(
                                "conflicting exact lengths: `Length({prev})` and `Length({n})` cannot both hold"
                            ),
                        ));
                    }
                } else {
                    exact_len = Some(*n);
                }
                min_len = min_len.max(*n);
                max_len = max_len.min(*n);
            }
            _ => {}
        }
    }
    if min_len > max_len {
        errors.push(
            CompileError::new(
                "bynk.types.empty_refinement",
                refinement.span,
                "this refinement has no valid values — minimum length exceeds maximum length",
            )
            .with_note(format!(
                "the effective length range is `{min_len}..={max_len}`, which is empty"
            )),
        );
    }
}

// -- function body type checking --

/// v0.9.1: `assert e` as an expression. Test-privileged. Requires `e : Bool`.
/// Always yields type `()`.
/// True if a refinement cannot be satisfied by a generated default value — i.e.
/// it contains a `Matches` predicate, where bare `Val[T]` must be given an
/// explicit pin instead.
pub(crate) fn refinement_needs_pin(refinement: &Refinement) -> bool {
    refinement.predicates.iter().any(|p| {
        matches!(
            p.kind,
            PredKind::Matches(_) | PredKind::IsoDate | PredKind::Cron
        )
    })
}

/// #2686: the `@example(<arg>)` annotation's argument on a refinement, if
/// one is written (well-formed or not: `check_refinement_annotations`
/// reports a malformed one, and `Val` must not pile a `needs_pin` on top).
pub fn refinement_example(refinement: &Refinement) -> Option<&Expr> {
    refinement
        .annotations
        .iter()
        .find(|a| a.name.name == "example")
        .and_then(|a| a.args.first())
        .map(|a| &a.value)
}

/// #2686: whether bare `Val` still has no value for this refinement: it needs
/// a pin (`Matches`, `IsoDate`) and carries no `@example`.
pub(crate) fn refinement_needs_pin_without_example(refinement: &Refinement) -> bool {
    refinement_needs_pin(refinement) && refinement_example(refinement).is_none()
}

/// #2686: validate the `@…` annotations after a type's or field's refinement.
/// The only name is `example`; its one argument is a literal of the base type
/// that satisfies every predicate (the check `Val[T](lit)` applies to a pin),
/// and it is allowed only where `Val` has no value of its own.
fn check_refinement_annotations(
    base: BaseType,
    refinement: &Refinement,
    errors: &mut Vec<CompileError>,
) {
    let mut seen = false;
    for ann in &refinement.annotations {
        if ann.name.name != "example" {
            errors.push(
                CompileError::new(
                    "bynk.types.unknown_annotation",
                    ann.name.span,
                    format!("unknown annotation `@{}` after a refinement", ann.name.name),
                )
                .with_note("the only annotation here is `@example(<literal>)`"),
            );
            continue;
        }
        if seen {
            errors.push(CompileError::new(
                "bynk.types.duplicate_example",
                ann.span,
                "a refinement takes at most one `@example`",
            ));
            continue;
        }
        seen = true;
        let arg = match ann.args.as_slice() {
            [a] if a.label.is_none() => &a.value,
            _ => {
                errors.push(CompileError::new(
                    "bynk.types.example_not_literal",
                    ann.span,
                    "`@example` takes exactly one literal value",
                ));
                continue;
            }
        };
        let lit = match const_literal(arg) {
            Some(l) if literal_matches_base(&l, base) => l,
            _ => {
                errors.push(CompileError::new(
                    "bynk.types.example_not_literal",
                    arg.span,
                    format!(
                        "`@example` requires a literal `{}` value, or a `{}` constant bound to one",
                        base.name(),
                        base.name()
                    ),
                ));
                continue;
            }
        };
        if !refinement_needs_pin(refinement) {
            errors.push(
                CompileError::new(
                    "bynk.types.example_unneeded",
                    ann.span,
                    "`@example` is only for a `Matches` or `IsoDate` refinement, which `Val` cannot generate",
                )
                .with_note("`Val` already fabricates a value for every other refinement"),
            );
            continue;
        }
        if let Some(failed) = first_failed_predicate(refinement, &lit) {
            errors.push(CompileError::new(
                "bynk.types.example_violates",
                arg.span,
                format!(
                    "the example {} does not satisfy `{}`",
                    lit.display(),
                    failed.name()
                ),
            ));
        }
    }
}

/// A target-neutral zero value: what a state field holds before it is first
/// written. The checker decides *whether* a type has one; each backend decides
/// how to spell it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZeroValue {
    /// `0`: the zero of `Int`, `Float`, `Duration` (milliseconds) and
    /// `Instant` (epoch milliseconds, the Unix epoch).
    Number,
    /// `false`.
    False,
    /// The empty string.
    EmptyString,
    /// The empty octet sequence (the zero of `Bytes`, ADR 0142).
    EmptyBytes,
    /// An `Option`'s zero, `None`, whatever its inner type.
    None,
    /// The empty `List`. Only [`absent_field_value`] yields it, as with the two below.
    EmptyList,
    /// The empty `Map`.
    EmptyMap,
    /// The empty `Set`.
    EmptySet,
    /// A record's zero: each field's zero, in declaration order.
    Record(Vec<(String, ZeroValue)>),
}

/// The zero value of `type_ref` (with an optional inline field refinement), or
/// `None` if the type is not zeroable.
pub fn zero_value(
    type_ref: &TypeRef,
    inline: Option<&Refinement>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Option<ZeroValue> {
    zero_value_inner(type_ref, inline, types, false, &mut Vec::new())
}

/// What a migration step reads for an old field the stored record lacks (#5597): the type's zero
/// value, where a collection is empty. A collection has no [`zero_value`], so a state field of one
/// still needs an initialiser; but an old record says nothing of a `store Map` that was empty when it
/// was written, so there an absent collection *is* the empty one. `None` when the type has no such
/// value, or its refinement refuses it.
pub fn absent_field_value(
    type_ref: &TypeRef,
    inline: Option<&Refinement>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Option<ZeroValue> {
    zero_value_inner(type_ref, inline, types, true, &mut Vec::new())
}

/// Whether `type_ref` has a zero value.
pub fn is_zeroable(
    type_ref: &TypeRef,
    inline: Option<&Refinement>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> bool {
    zero_value(type_ref, inline, types).is_some()
}

fn zero_value_inner(
    type_ref: &TypeRef,
    inline: Option<&Refinement>,
    types: &HashMap<String, Arc<TypeDecl>>,
    empty_collections: bool,
    visiting: &mut Vec<String>,
) -> Option<ZeroValue> {
    match type_ref {
        TypeRef::List(..) | TypeRef::Map(..) | TypeRef::Set(..) if empty_collections => {
            empty_collection(type_ref, inline)
        }
        TypeRef::Base(b, _) => {
            if refinement_admits_zero(*b, inline) {
                zero_of_base(*b)
            } else {
                None
            }
        }
        // Option's zero is None, regardless of the inner type.
        TypeRef::Option(_, _) => Some(ZeroValue::None),
        TypeRef::Named(id) => {
            let decl = types.get(&id.name)?;
            match &decl.body {
                TypeBody::Refined {
                    base, refinement, ..
                } => {
                    if refinement_admits_zero(*base, refinement.as_ref()) {
                        zero_of_base(*base)
                    } else {
                        None
                    }
                }
                TypeBody::RefinedCollection {
                    shape, refinement, ..
                } if empty_collections => empty_collection(shape, refinement.as_ref()),
                // #3806: a refined collection has no zero value yet (slice 2 gives it one).
                TypeBody::RefinedCollection { .. } => None,
                TypeBody::Record(rec) => {
                    // A record cycle (`A = { b: B }`, `B = { a: A }`) has no
                    // finite zero value; without this guard the recursion is
                    // unbounded and overflows the stack. The resolver rejects
                    // such cycles, but this walk must terminate regardless of
                    // what reaches it.
                    if visiting.iter().any(|n| n == &id.name) {
                        return None;
                    }
                    visiting.push(id.name.clone());
                    let z =
                        agent_state_zero_record(&rec.fields, types, empty_collections, visiting);
                    visiting.pop();
                    z
                }
                // Non-Option sum types and opaque types have no defined zero.
                TypeBody::Sum(_) | TypeBody::Opaque { .. } => None,
            }
        }
        // Result / Effect / HttpResult / ValidationError / Unit are not
        // admissible state-field types and have no zero.
        _ => None,
    }
}

/// The zero record for a set of fields, or `None` if any field is not
/// zeroable.
fn agent_state_zero_record(
    fields: &[RecordField],
    types: &HashMap<String, Arc<TypeDecl>>,
    empty_collections: bool,
    visiting: &mut Vec<String>,
) -> Option<ZeroValue> {
    let mut parts = Vec::new();
    for f in fields {
        let z = zero_value_inner(
            &f.type_ref,
            f.refinement.as_ref(),
            types,
            empty_collections,
            visiting,
        )?;
        parts.push((f.name.name.clone(), z));
    }
    Some(ZeroValue::Record(parts))
}

/// The empty collection of `shape`, unless a predicate refuses it. As in [`refinement_admits_zero`],
/// a predicate not known to admit the empty collection refuses it.
fn empty_collection(shape: &TypeRef, refinement: Option<&Refinement>) -> Option<ZeroValue> {
    let admitted = refinement.is_none_or(|r| {
        r.predicates.iter().all(|p| match &p.kind {
            PredKind::MinLength(n) => *n <= 0,
            PredKind::MaxLength(n) => *n >= 0,
            PredKind::Length(n) => *n == 0,
            _ => false,
        })
    });
    if !admitted {
        return None;
    }
    match shape {
        TypeRef::List(..) => Some(ZeroValue::EmptyList),
        TypeRef::Map(..) => Some(ZeroValue::EmptyMap),
        TypeRef::Set(..) => Some(ZeroValue::EmptySet),
        _ => None,
    }
}

fn zero_of_base(b: BaseType) -> Option<ZeroValue> {
    Some(match b {
        BaseType::Int | BaseType::Float | BaseType::Duration | BaseType::Instant => {
            ZeroValue::Number
        }
        BaseType::Bool => ZeroValue::False,
        BaseType::String => ZeroValue::EmptyString,
        BaseType::Bytes => ZeroValue::EmptyBytes,
        // #2622: a `Decimal`'s zero is a runtime value (`0d`), not an inline
        // literal, so a bare `Decimal` state field has no zero default.
        BaseType::Decimal => return None,
    })
}

/// Whether the zero value of `base` satisfies every predicate in `refinement`.
/// Conservative: any predicate we cannot prove admits the zero returns false,
/// surfacing the `non_zeroable_state_field` diagnostic rather than risking an
/// invalid fresh state.
fn refinement_admits_zero(base: BaseType, refinement: Option<&Refinement>) -> bool {
    let Some(r) = refinement else {
        return true;
    };
    r.predicates.iter().all(|p| pred_admits_zero(base, &p.kind))
}

fn pred_admits_zero(base: BaseType, k: &PredKind) -> bool {
    match base {
        BaseType::Int => match k {
            PredKind::NonNegative => true,
            PredKind::Positive => false,
            PredKind::InRange(lo, hi) => lo.value <= 0 && 0 <= hi.value,
            PredKind::AtLeast(PredBound::Int(b)) => b.value <= 0,
            PredKind::AtMost(PredBound::Int(b)) => b.value >= 0,
            // Length/Matches predicates don't apply to Int; reject conservatively.
            _ => false,
        },
        BaseType::String => match k {
            PredKind::Matches(p) => regex_matches_empty(p),
            PredKind::MinLength(n) => *n <= 0,
            PredKind::MaxLength(n) => *n >= 0,
            PredKind::Length(n) => *n == 0,
            PredKind::NonEmpty => false,
            // Numeric predicates don't apply to String; reject conservatively.
            _ => false,
        },
        // #3806, slice 5: the empty `Bytes` is the zero; the length predicates read its octets.
        BaseType::Bytes => match k {
            PredKind::MinLength(n) => *n <= 0,
            PredKind::MaxLength(n) => *n >= 0,
            PredKind::Length(n) => *n == 0,
            PredKind::NonEmpty => false,
            _ => false,
        },
        // The only Bool zero is `false`; no Bool refinement predicates exist.
        BaseType::Bool => true,
        // No refinement predicate applies to an `Instant`, so the question is vacuous — admit it
        // (mirrors `Bool`).
        BaseType::Instant => true,
        // #3948: `Duration`'s zero is `0.milliseconds`.
        BaseType::Duration => match k {
            PredKind::NonNegative => true,
            PredKind::Positive => false,
            PredKind::InRangeDur(lo, hi) => lo.millis <= 0 && 0 <= hi.millis,
            PredKind::AtLeast(PredBound::Duration(b)) => b.millis <= 0,
            PredKind::AtMost(PredBound::Duration(b)) => b.millis >= 0,
            _ => false,
        },
        BaseType::Decimal => match k {
            PredKind::NonNegative => true,
            PredKind::Positive => false,
            PredKind::InRangeD(lo, hi) => {
                bynk_syntax::decimal::sign(&lo.coef) <= 0
                    && bynk_syntax::decimal::sign(&hi.coef) >= 0
            }
            PredKind::AtLeast(PredBound::Decimal(b)) => bynk_syntax::decimal::sign(&b.coef) <= 0,
            PredKind::AtMost(PredBound::Decimal(b)) => bynk_syntax::decimal::sign(&b.coef) >= 0,
            _ => false,
        },
        BaseType::Float => match k {
            PredKind::NonNegative => true,
            PredKind::Positive => false,
            PredKind::InRangeF(lo, hi) => lo.value <= 0.0 && 0.0 <= hi.value,
            PredKind::AtLeast(PredBound::Float(b)) => b.value <= 0.0,
            PredKind::AtMost(PredBound::Float(b)) => b.value >= 0.0,
            // Other predicates don't apply to Float; reject conservatively.
            _ => false,
        },
    }
}

/// Does the refinement pattern match the empty string? Anchored exactly as the
/// emitted refined-type constructor anchors it (`^(?:pattern)$`), and
/// evaluated with the same engine semantics (ECMAScript, no flags).
fn regex_matches_empty(pattern: &str) -> bool {
    let (pattern, flags) = bynk_syntax::ast::matches_pattern_and_flags(pattern);
    match regress::Regex::with_flags(&format!("^(?:{pattern})$"), flags.as_str()) {
        Ok(re) => re.find("").is_some(),
        Err(_) => false,
    }
}

/// #2895: the nested-quantifier first pass is a structural over-approximation:
/// it flags any repeated group holding an unbounded quantifier, including
/// unambiguous ones such as the slug `[a-z]+(-[a-z]+)*`, where each repetition
/// must open with a literal `-` that neither `[a-z]+` can match. A flagged
/// pattern is refused unless the automaton analysis (`regex_ambiguity`) proves
/// it linear: it decides on the pattern's character sets (what can end one
/// repetition against what must start the next), covers the nested shapes
/// (`(a+)+`, `([a-z]+)*`, `(\w+\s?)*`, an optional separator `(-?[a-z]+)*`)
/// as exponential, and treats anything it cannot analyse as unsafe.
fn proved_linear(pat: &str, flags: &str) -> bool {
    use super::regex_ambiguity::{Verdict, analyse_with_flags};
    analyse_with_flags(pat, flags) == Verdict::Linear
}

/// #1651: the diagnostic for a `Matches` pattern the automaton ambiguity
/// analysis (`regex_ambiguity`) does not prove linear, or `None` when it does.
///
/// Exponential ambiguity, and a pattern the analysis cannot bound, are errors.
/// Polynomial ambiguity is an error unless the refinement also bounds the
/// input's length (`MaxLength` or `Length`) tightly enough for the
/// polynomial's degree (`bound^degree` within [`POLYNOMIAL_STEP_CAP`]): the
/// emitter checks length predicates before `Matches`
/// (`bynk_syntax::ast::in_check_order`), so such a bound caps the cost, and it
/// is a warning.
/// `label` names the pattern in the message (`` `Matches("…")` ``, or a K6c
/// regex argument). `bound` is the input-length bound a refinement states:
/// `Some(None)` when it could state one but does not, `None` when no bound is
/// possible (a K6c regex method runs on any string), which changes the advice.
fn ambiguity_diagnostic(
    pat: &str,
    flags: &str,
    span: Span,
    label: &str,
    bound: Option<Option<i64>>,
) -> Option<CompileError> {
    use super::regex_ambiguity::{Verdict, analyse_with_flags};
    // K6c (#2600): the flags change what `.` and a cased letter match, so the
    // analysis must read the pattern under them (`Matches` has none).
    Some(match analyse_with_flags(pat, flags) {
        Verdict::Linear => return None,
        Verdict::Exponential(a, b) => CompileError::new(
            "bynk.types.catastrophic_regex",
            span,
            format!(
                "the pattern in {label} can match the same text in \
                 exponentially many ways, which can cause catastrophic backtracking (ReDoS)"
            ),
        )
        .with_note(format!(
            "inside a repetition, `{a}` and `{b}` can match the same character on \
             different paths, so each repetition doubles the ways a near-miss input \
             is tried; make the alternatives (or repeat counts) inside the loop \
             unambiguous, e.g. `(a|aa)+` as `a+`"
        )),
        Verdict::Unanalysable(why) => CompileError::new(
            "bynk.types.catastrophic_regex",
            span,
            format!(
                "the pattern in {label} cannot be shown free of catastrophic \
                 backtracking (ReDoS): {why}"
            ),
        )
        .with_note(
            "the boundary check runs this pattern on request input under a backtracking \
             engine, so a pattern that cannot be analysed is rejected; simplify it",
        ),
        Verdict::Polynomial(degree, a, b) => {
            let largest = largest_safe_bound(degree);
            let (code, advice) = match bound.flatten() {
                Some(n) if n <= largest => (
                    "bynk.types.polynomial_regex_capped",
                    format!(
                        "the refinement bounds the input at {n} characters, which keeps \
                         the cost small, so this is a warning; rewrite the pattern so the \
                         repetitions cannot overlap to silence it"
                    ),
                ),
                Some(n) => (
                    "bynk.types.polynomial_regex",
                    format!(
                        "the refinement bounds the input at {n} characters, but at degree \
                         {degree} that still allows about {n}^{degree} steps; lower the \
                         bound to at most {largest}, or rewrite the pattern so the \
                         repetitions cannot overlap"
                    ),
                ),
                None if bound.is_some() => (
                    "bynk.types.polynomial_regex",
                    format!(
                        "add a `MaxLength(n)` predicate with `n` at most {largest} to bound \
                         the input, or rewrite the pattern so the repetitions cannot overlap"
                    ),
                ),
                None => (
                    "bynk.types.polynomial_regex",
                    "a regex method runs on input of any length, so rewrite the pattern so \
                     the repetitions cannot overlap"
                        .to_string(),
                ),
            };
            CompileError::new(
                code,
                span,
                format!(
                    "the pattern in {label} can split the same text between \
                     repetitions in many ways, so matching time grows with the input's \
                     length to the power {degree} (ReDoS)"
                ),
            )
            .with_note(format!(
                "`{a}` and `{b}` repeat in sequence and can match the same characters, as \
                 in `\\d*\\d*`; {advice}"
            ))
        }
    })
}

/// #3950: validate a `Matches` argument: the leading flag group (`(?i)`, `(?s)`;
/// each at most once, and not `m`, which means nothing under `Matches`'
/// whole-string anchoring), then the pattern in Unicode mode, then the ReDoS
/// analyses under the same flags. `max_len` is the tightest length bound the
/// refinement states: length predicates run before `Matches`
/// (`in_check_order`), so it caps the input the pattern ever sees.
fn check_matches_pattern(
    literal: &str,
    span: Span,
    max_len: Option<i64>,
) -> Result<(), CompileError> {
    let label = format!("`Matches(\"{literal}\")`");
    let (pat, flags) = match leading_flag_group(literal) {
        Some((pat, flags)) => {
            let mut seen = String::new();
            for c in flags.chars() {
                if c == 'm' {
                    return Err(CompileError::new(
                        "bynk.types.invalid_regex",
                        span,
                        format!("the `(?m)` flag in {label} has no meaning under `Matches`"),
                    )
                    .with_note(
                        "`Matches` tests the whole string, so `^` and `$` already mean its start \
                         and end; use `(?i)` or `(?s)`, or drop the group",
                    ));
                }
                if !"is".contains(c) || seen.contains(c) {
                    return Err(CompileError::new(
                        "bynk.types.invalid_regex",
                        span,
                        format!("invalid inline flags `(?{flags})` in {label}"),
                    )
                    .with_note("`Matches` accepts `(?i)` and `(?s)`, each at most once"));
                }
                seen.push(c);
            }
            (pat.to_string(), format!("{seen}u"))
        }
        None => (literal.to_string(), "u".to_string()),
    };
    if let Err(e) = regress::Regex::with_flags(&pat, flags.as_str()) {
        return Err(CompileError::new(
            "bynk.types.invalid_regex",
            span,
            format!("invalid regular expression in {label}"),
        )
        .with_note(format!(
            "regex parse error (JS `RegExp` semantics, Unicode mode): {e}"
        ))
        .with_note(
            "every Bynk regex runs in Unicode mode (`u`), where an identity escape such as `\\-` \
             outside a class is an error: drop a needless backslash",
        ));
    }
    if has_nested_unbounded_quantifier(&pat) && !proved_linear(&pat, &flags) {
        // The emitted boundary check runs this pattern under JS `RegExp`, a
        // backtracking engine. A repeated group that itself contains an
        // unbounded quantifier (`(a+)+`) makes matching take exponential time
        // on a crafted near-miss input — a refined `String` on an HTTP boundary
        // would let an unauthenticated client stall the Worker (ReDoS, #724).
        // Reject the pattern at compile time rather than ship the hazard. This
        // cheap first pass keeps its own, clearer message; the ambiguity
        // analysis below covers the rest.
        return Err(CompileError::new(
            "bynk.types.catastrophic_regex",
            span,
            format!(
                "the pattern in {label} nests unbounded quantifiers, which can cause \
                 catastrophic backtracking (ReDoS)"
            ),
        )
        .with_note(
            "a repeated group that itself contains `*`, `+`, or `{n,}` makes matching take \
             exponential time on crafted input; restructure the pattern so no unbounded \
             quantifier is nested inside another",
        ));
    }
    match ambiguity_diagnostic(&pat, &flags, span, &label, Some(max_len)) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// K6c (#2594's sibling, #2600): check a regex method's pattern argument the
/// way a `Matches` pattern is checked: valid under ECMAScript semantics
/// (`regress`), no nested unbounded quantifier, and no ambiguity the automaton
/// analysis finds — with no length bound to excuse a polynomial one. A pattern
/// may open with one inline-flag group, `(?i)`, `(?m)`, `(?s)` or a
/// combination, which JS lacks; it is stripped here and returned as the
/// `RegExp` flags. On success, the pattern without that group and its flags.
pub(crate) fn check_regex_literal(
    literal: &str,
    span: Span,
) -> Result<(String, String), CompileError> {
    let label = format!("`\"{literal}\"`");
    let (pat, flags) = match leading_flag_group(literal) {
        Some((pat, flags)) => {
            let mut seen = String::new();
            for c in flags.chars() {
                if !"ims".contains(c) || seen.contains(c) {
                    return Err(CompileError::new(
                        "bynk.types.invalid_regex",
                        span,
                        format!("invalid inline flags `(?{flags})` in {label}"),
                    )
                    .with_note("the inline flags are `i`, `m` and `s`, each at most once"));
                }
                seen.push(c);
            }
            (pat.to_string(), seen)
        }
        None => (literal.to_string(), String::new()),
    };
    // #3950: every Bynk regex runs in Unicode mode, so it is validated and
    // analysed under `u` as well.
    let uflags = format!("{flags}u");
    if let Err(e) = regress::Regex::with_flags(&pat, uflags.as_str()) {
        return Err(CompileError::new(
            "bynk.types.invalid_regex",
            span,
            format!("invalid regular expression {label}"),
        )
        .with_note(format!(
            "regex parse error (JS `RegExp` semantics, Unicode mode): {e}"
        )));
    }
    if has_nested_unbounded_quantifier(&pat) && !proved_linear(&pat, &uflags) {
        return Err(CompileError::new(
            "bynk.types.catastrophic_regex",
            span,
            format!(
                "the pattern {label} nests unbounded quantifiers, which can cause \
                 catastrophic backtracking (ReDoS)"
            ),
        )
        .with_note(
            "a repeated group that itself contains `*`, `+`, or `{n,}` makes matching take \
             exponential time on crafted input; restructure the pattern so no unbounded \
             quantifier is nested inside another",
        ));
    }
    if let Some(e) = ambiguity_diagnostic(&pat, &uflags, span, &label, None) {
        return Err(e);
    }
    Ok((pat, flags))
}

/// #5735: a flag group inside a pattern (`(?i:…)`) is ES2025. The Workers
/// runtime and Node 24 build it; Node 22, which Bynk supports, throws. A leading
/// `(?i)` runs everywhere, because it becomes a `RegExp` flag. The pattern worked
/// in 1.x before this check, so the stability promise wants a warning for a minor
/// release before it is refused.
pub(crate) fn inline_flags_warning(literal: &str, span: Span) -> Option<CompileError> {
    let group = crate::regex_groups::inline_flag_group(literal)?;
    Some(
        CompileError::new(
            "bynk.types.regex_needs_newer_node",
            span,
            format!("the flag group `{group}…)` inside this pattern fails on Node 22"),
        )
        .with_note(
            "Node 22 throws when it builds the pattern; the Workers runtime and Node 24 accept \
             it. Put the flags at the start, as in `(?i)issue`, which works everywhere and \
             applies to the whole pattern; to ignore case in one part only, write both cases, \
             as in `[Ii]ssue`",
        )
        .with_note("a later 1.x release will refuse a flag group inside a pattern"),
    )
}

/// #5735: a group name repeated across alternatives (`(?<y>a)|(?<y>b)`) is
/// ES2025 too, and Node 22 throws on it. `findRegexNamed` refuses one outright,
/// because its result is keyed by the name.
pub(crate) fn repeated_group_name_warning(literal: &str, span: Span) -> Option<CompileError> {
    let name = crate::regex_groups::duplicate_group_name(literal)?;
    Some(
        CompileError::new(
            "bynk.types.regex_needs_newer_node",
            span,
            format!("this pattern names the group `{name}` more than once, which fails on Node 22"),
        )
        .with_note(
            "Node 22 throws when it builds the pattern; the Workers runtime and Node 24 accept \
             it. Give each group its own name, which works everywhere",
        )
        .with_note("a later 1.x release will refuse a repeated group name"),
    )
}

/// A leading `(?flags)` group of letters, split off: the rest of the pattern
/// and the letters. `None` when the literal opens with no such group (a
/// lookaround `(?=`, `(?!`, `(?<` or a non-capturing `(?:` is not one).
fn leading_flag_group(literal: &str) -> Option<(&str, &str)> {
    bynk_syntax::ast::leading_regex_flag_group(literal)
}

/// K6c (#2600): a checked regex literal as the emitter writes it, the pattern
/// and its `RegExp` flags. The checker has already refused a malformed flag
/// group, so this only splits.
pub fn split_regex_flags(literal: &str) -> (String, String) {
    match leading_flag_group(literal) {
        Some((pat, flags)) => (pat.to_string(), flags.to_string()),
        None => (literal.to_string(), String::new()),
    }
}

/// #1651: how many steps a polynomially ambiguous pattern may take on its
/// longest admitted input and still only warn. At `10⁷` V8 matches in tens of
/// milliseconds: `\d*\d*\d*` takes about 23 ms at 256 characters.
const POLYNOMIAL_STEP_CAP: u128 = 10_000_000;

/// The largest length bound `n` with `n^degree` within [`POLYNOMIAL_STEP_CAP`]:
/// 3162 at degree 2, 215 at degree 3, 56 at degree 4.
fn largest_safe_bound(degree: u32) -> i64 {
    let mut n: i64 = 1;
    while (n as u128 + 1)
        .checked_pow(degree)
        .is_some_and(|s| s <= POLYNOMIAL_STEP_CAP)
    {
        n += 1;
    }
    n
}

/// #724 — detect one catastrophic-backtracking (ReDoS) signature: an unbounded
/// quantifier applied to a group that itself contains an unbounded quantifier
/// ("star height ≥ 2", e.g. `(a+)+`, `(a*)*b`, `((ab)+)+`). Under the JS
/// backtracking `RegExp` the emitted boundary check runs, this class takes
/// exponential time on a crafted near-miss input; the conservative structural
/// rule rejects it at compile time.
///
/// "Unbounded" means `*`, `+`, or `{n,}` (open upper bound). A bounded
/// quantifier is not flagged here, though one inside a loop can explode too
/// (`(a{2,3})+`); that is the ambiguity analysis's case. The scan is purely structural — the pattern is
/// already known valid (`regress` accepted it) — so it need not model match
/// semantics, only quantifier nesting through groups. Inner unbounded
/// quantifiers propagate up through *bounded* quantifiers too, so `((a+)?)+`
/// is still caught. The check is conservative in the safe direction: it can
/// reject a star-height-2 pattern whose sub-expressions provably never overlap,
/// but every *nested-quantifier* blowup is flagged.
///
/// This is a cheap first pass, not the whole exponential class. Ambiguous
/// alternation under a single quantifier (`(a|a)+`, `(\d|\d\d)+`), a bounded
/// quantifier inside a loop (`(a{2,3})+`) and the polynomial class
/// (`\d*\d*`) are star height 1 and pass here. `regex_ambiguity` (#1651)
/// decides them on the pattern's automaton, and runs only on patterns this
/// pass accepts, so this pass's clearer message wins where both apply.
fn has_nested_unbounded_quantifier(pat: &str) -> bool {
    // Precondition: `pat` is a valid regex (`regress` accepted it), so its
    // parentheses are balanced. The `stack.last_mut().unwrap()` arms below rely
    // on that — a `)` never pops the root frame — which the sole caller ensures
    // by running this only after the validity check. The `)` arm keeps a
    // defensive `unwrap_or` regardless.
    let chars: Vec<char> = pat.chars().collect();
    // One boolean per open group (index 0 = top level): does this group contain
    // an unbounded quantifier anywhere within it?
    let mut stack: Vec<bool> = vec![false];
    // The atom a following quantifier would apply to: `None` if none is pending,
    // else `Some(inner_unbounded)` where `inner_unbounded` is true when that atom
    // is a group carrying an unbounded quantifier inside it.
    let mut pending: Option<bool> = None;
    let mut i = 0;

    // Fold a pending atom that turned out to be unquantified into the current
    // frame: if it was a group with inner unbounded content, that content still
    // lives in the enclosing group.
    fn fold(pending: &mut Option<bool>, stack: &mut [bool]) {
        if pending.take() == Some(true) {
            *stack.last_mut().unwrap() = true;
        }
    }

    while i < chars.len() {
        match chars[i] {
            // An escape is a single atom; skip the escaped char.
            '\\' => {
                fold(&mut pending, &mut stack);
                i += 2;
                pending = Some(false);
            }
            // A character class is one atom; `*`/`+`/`{` inside it are literal.
            '[' => {
                fold(&mut pending, &mut stack);
                i += 1;
                if i < chars.len() && chars[i] == '^' {
                    i += 1;
                }
                // A leading `]` is a literal member, not the class terminator.
                if i < chars.len() && chars[i] == ']' {
                    i += 1;
                }
                while i < chars.len() && chars[i] != ']' {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1; // consume the closing `]`
                pending = Some(false);
            }
            '(' => {
                fold(&mut pending, &mut stack);
                stack.push(false);
                i += 1;
                // Skip a group-type prefix so its punctuation is not mistaken for
                // an atom: `(?:`, `(?=`, `(?!`, `(?<=`, `(?<!`, `(?<name>`.
                if i < chars.len() && chars[i] == '?' {
                    i += 1;
                    if i < chars.len() && matches!(chars[i], ':' | '=' | '!') {
                        i += 1;
                    } else if i < chars.len() && chars[i] == '<' {
                        i += 1;
                        if i < chars.len() && matches!(chars[i], '=' | '!') {
                            i += 1;
                        } else {
                            while i < chars.len() && chars[i] != '>' {
                                i += 1;
                            }
                            if i < chars.len() {
                                i += 1; // consume `>`
                            }
                        }
                    }
                }
            }
            ')' => {
                fold(&mut pending, &mut stack);
                let closed = stack.pop().unwrap_or(false);
                i += 1;
                // The whole group is now an atom in its parent frame.
                pending = Some(closed);
            }
            // Alternation ends the current atom; an unbounded one folds in.
            '|' => {
                fold(&mut pending, &mut stack);
                i += 1;
            }
            // Unbounded quantifier.
            '*' | '+' => {
                let atom_unbounded = pending.take().unwrap_or(false);
                if atom_unbounded {
                    return true; // unbounded nested inside unbounded
                }
                *stack.last_mut().unwrap() = true;
                i += 1;
                if i < chars.len() && chars[i] == '?' {
                    i += 1; // lazy marker
                }
            }
            // Optional: bounded, but inner unbounded content still propagates.
            '?' => {
                if let Some(atom_unbounded) = pending.take() {
                    if atom_unbounded {
                        *stack.last_mut().unwrap() = true;
                    }
                    i += 1;
                    if i < chars.len() && chars[i] == '?' {
                        i += 1; // lazy marker
                    }
                } else {
                    // Stray `?` (unreachable for a valid pattern) — treat as atom.
                    i += 1;
                    pending = Some(false);
                }
            }
            '{' => {
                if let Some((unbounded_q, next)) = parse_brace_quantifier(&chars, i) {
                    let atom_unbounded = pending.take().unwrap_or(false);
                    if unbounded_q && atom_unbounded {
                        return true;
                    }
                    if unbounded_q || atom_unbounded {
                        *stack.last_mut().unwrap() = true;
                    }
                    i = next;
                    if i < chars.len() && chars[i] == '?' {
                        i += 1; // lazy marker
                    }
                } else {
                    // A `{` that is not a quantifier is a literal atom.
                    fold(&mut pending, &mut stack);
                    i += 1;
                    pending = Some(false);
                }
            }
            // Any other char (`.`, literal, `^`, `$`) is an ordinary atom.
            _ => {
                fold(&mut pending, &mut stack);
                i += 1;
                pending = Some(false);
            }
        }
    }
    false
}

/// Parse a `{m}`, `{m,}`, or `{m,n}` quantifier starting at `chars[start] == '{'`.
/// Returns `(is_unbounded, index_after_close)` when it is a well-formed
/// quantifier — `is_unbounded` is true only for `{m,}` (open upper bound) — or
/// `None` when the braces are not a quantifier (then they are literal text, as
/// JS `RegExp` treats them).
fn parse_brace_quantifier(chars: &[char], start: usize) -> Option<(bool, usize)> {
    let mut i = start + 1;
    let lo_start = i;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    if i == lo_start {
        return None; // `{m` requires at least one digit
    }
    let mut unbounded = false;
    if i < chars.len() && chars[i] == ',' {
        i += 1;
        let hi_start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i == hi_start {
            unbounded = true; // `{m,}` — no upper bound
        }
    }
    if i < chars.len() && chars[i] == '}' {
        Some((unbounded, i + 1))
    } else {
        None
    }
}

#[cfg(test)]
mod redos_tests {
    use super::has_nested_unbounded_quantifier as redos;

    #[test]
    fn flags_nested_unbounded_quantifiers() {
        // The classic exponential shapes: an unbounded quantifier over a group
        // that itself repeats unboundedly.
        assert!(redos("(a+)+"));
        assert!(redos("(a+)+$"));
        assert!(redos("(a*)*"));
        assert!(redos("(a+)*"));
        assert!(redos("(a*)+"));
        assert!(redos("((ab)+)+"));
        assert!(redos("(a{1,})+")); // `{1,}` is unbounded
        assert!(redos("(a+){2,}")); // outer open bound over inner `+`
        assert!(redos("x(y(z+)+w)+")); // nested a level deep
        assert!(redos("(\\d+)+"));
        assert!(redos("(?:a+)+")); // non-capturing group
        assert!(redos("([a-z]+)*")); // class inside the repeated group
        assert!(redos("((a+)?)+")); // inner unbounded propagates through `?`
        assert!(redos("(a+|b)+")); // alternation does not launder the nesting
    }

    #[test]
    fn nested_quantifiers_are_refused_unless_proved_linear() {
        // #2895: the first pass flags every pattern below; `proved_linear`
        // separates the unambiguous separator shapes from the dangerous ones.
        for pat in [
            "[a-z]+(-[a-z]+)*",
            "[a-z0-9]+(\\.[a-z0-9]+)*",
            "[a-z]+(?:_[a-z]+)*",
            "[A-Z]+(-[A-Z]+)+",
        ] {
            assert!(redos(pat), "first pass should flag `{pat}`");
            assert!(super::proved_linear(pat, ""), "`{pat}` is unambiguous");
        }
        // Bounded inner repeat: not flagged by the first pass, but linear.
        assert!(!redos("\\d+(,\\d{3})*") && super::proved_linear("\\d+(,\\d{3})*", ""));
        for pat in [
            "(a+)+",
            "(a|a)*",
            "([a-z]+)*",
            "[a-z]+(-?[a-z]+)*",
            "[a-z]+([-a-z]+)*",
            "(\\w+\\s?)*",
            "[a-z]+(-?[a-z])*",
            "[a-z]*(-[a-z]+)*[a-z]*",
            "[a-z]+(-[a-z]+|[a-z])*",
        ] {
            assert!(!super::proved_linear(pat, ""), "`{pat}` must stay refused");
        }
    }

    #[test]
    fn allows_safe_patterns() {
        // A single quantifier level is fine, however placed.
        assert!(!redos("a+"));
        assert!(!redos("(a+)")); // repeated once, not nested
        assert!(!redos("(a+)(b+)")); // siblings, not nested
        assert!(!redos("(ab)+")); // repeated group with no inner quantifier
        assert!(!redos("(a+)?")); // bounded outer quantifier
        assert!(!redos("(a+){2,3}")); // finite outer bound
        // Not flagged *here*, though exponential: a bounded quantifier inside a
        // loop is the ambiguity analysis's case (#1651), pinned below.
        assert!(!redos("(a{2,3})+"));
        assert!(!redos("[a-z]+")); // `+` binds the class, not a group
        assert!(!redos("a{2,}b{2,}")); // two unbounded, neither nested
    }

    #[test]
    fn the_ambiguity_analysis_covers_what_the_first_pass_does_not() {
        // #1651: star-height-1 shapes the first pass passes, and the ambiguity
        // analysis decides. `(foo|foobar)+` is unambiguous ({foo, foobar} is
        // uniquely decodable), so it is linear and accepted.
        use super::super::regex_ambiguity::{Verdict, analyse};
        for pat in [
            "(a|a)+",
            "(\\d|\\d\\d)+",
            "(a|aa)*",
            "(a{1,2})+",
            "(a{2,3})+",
        ] {
            assert!(!redos(pat), "the first pass is not meant to flag `{pat}`");
            assert!(
                matches!(analyse(pat), Verdict::Exponential(..)),
                "`{pat}` is exponential"
            );
        }
        assert!(matches!(analyse("\\d*\\d*"), Verdict::Polynomial(..)));
        assert_eq!(analyse("(foo|foobar)+"), Verdict::Linear);
    }

    #[test]
    fn allows_every_pattern_used_in_the_repo() {
        // Guard against a false positive on the `Matches` patterns the fixtures,
        // docs, and examples ship — none nests unbounded quantifiers.
        for pat in [
            "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
            "[a-z][a-z0-9-]*",
            "[A-Z]{3}-[0-9]{4}",
            "[A-Z]{3}",
            "[a-z]+",
            "[A-Z]+",
            "[a-z]+(?<=ing)",
            "[a-z0-9_]+",
            "[a-z0-9]{1,16}",
            "[a-z0-9]{1,8}",
            "[A-Z0-9]{3,16}",
            "[a-z0-9]{3,8}",
            "[a-zA-Z0-9]{6,8}",
            "ab|cd",
            "AUTH-[0-9]{8}",
            "AUTH-[0-9]+",
            "CUST-[0-9]+",
            "https?://.+",
            "ORD-[0-9]{6}",
            "ORD-[0-9]+",
            "SHP-[0-9]{8}",
            "T-[0-9]+",
            "[A-Z0-9]{8}",
            "[A-Z]{2}[0-9]{2}",
            "^[a-z]+$",
            "\\d{4}",
            "\\d+",
        ] {
            assert!(!redos(pat), "false positive on safe pattern `{pat}`");
            assert_eq!(
                super::super::regex_ambiguity::analyse(pat),
                super::super::regex_ambiguity::Verdict::Linear,
                "the ambiguity analysis rejects safe pattern `{pat}`"
            );
        }
        // `LocaleTag`'s pattern is read from the firstparty source rather than
        // duplicated here (its own single-source-of-truth rule, ADR 0279), so
        // fetch it live instead of hand-copying the string.
        let locale_pat = super::locale_tag_pattern().expect("LocaleTag has a Matches predicate");
        assert!(
            !redos(locale_pat),
            "false positive on safe pattern `{locale_pat}`"
        );
        assert_eq!(
            super::super::regex_ambiguity::analyse(locale_pat),
            super::super::regex_ambiguity::Verdict::Linear,
            "the ambiguity analysis rejects `LocaleTag`"
        );
    }
}

#[cfg(test)]
mod locale_tag_tests {
    use super::locale_tag_accepts;

    #[test]
    fn admits_the_pre_existing_shapes() {
        for tag in ["en", "pt-BR", "zh-Hans-CN", "es-419"] {
            assert!(locale_tag_accepts(tag), "expected `{tag}` to be admitted");
        }
    }

    #[test]
    fn admits_variants_extensions_private_use_and_extlang() {
        for tag in [
            "de-CH-1996",          // variant (digit-led)
            "ca-valencia",         // variant (alpha)
            "sl-rozaj",            // variant, shortest admitted length
            "en-scotland-fonipa",  // two variants
            "en-US-u-ca-buddhist", // extension
            "de-CH-x-phonebk",     // attached private-use
            "x-custom",            // standalone private-use
            "zh-yue",              // extlang
        ] {
            assert!(locale_tag_accepts(tag), "expected `{tag}` to be admitted");
        }
    }

    #[test]
    fn rejects_grandfathered_and_malformed_tags() {
        for tag in [
            "i-klingon",      // grandfathered irregular
            "en-GB-oed",      // grandfathered irregular
            "Klingon",        // not a tag at all
            "pt-br",          // region must be uppercase
            "en-SCOTLAND",    // variant must be lowercase
            "en-x-abcdefghi", // private-use subtag over 8 chars
            "x",              // private-use with no subtag
            "",
        ] {
            assert!(!locale_tag_accepts(tag), "expected `{tag}` to be rejected");
        }
    }
}

/// #3806 (the collection length refinements track, slice 1): the surface of a length refinement on
/// a `List`, `Map` or `Set`, behind the gate that refuses it until the enforcement, the contract
/// and the stored-state slices have all landed.
#[cfg(test)]
mod collection_refinement_tests {
    use crate::testkit::analyse;

    fn source(body: &str) -> String {
        format!(
            "context t.c\n\ntype Line = {{ sku: String }}\n\nconst MaxLines: Int = 3\n\n{body}\n"
        )
    }

    /// The categories `body` draws.
    fn categories(body: &str) -> Vec<&'static str> {
        analyse(&[("t/c.bynk", &source(body))]).categories()
    }

    fn assert_clean(body: &str) {
        analyse(&[("t/c.bynk", &source(body))]).assert_clean();
    }

    #[test]
    fn every_well_formed_collection_refinement_is_accepted() {
        for decl in [
            "type Lines = List[Line] where MaxLength(3)",
            "type Tags = Set[String] where MinLength(1)",
            "type Attrs = Map[String, String] where Length(2)",
            "type Order = { lines: List[Line] where MaxLength(3) }",
            "type Order = { tags: Set[String] where NonEmpty }",
            "type Order = { attrs: Map[String, String] where MaxLength(5) }",
            "type Lines = List[Line] where MaxLength(3)\ntype Order = { lines: Lines where MinLength(1) }",
        ] {
            assert_clean(decl);
        }
    }

    #[test]
    fn a_where_through_an_option_is_still_not_a_base() {
        let body = "type Order = { lines: Option[List[Line]] where MaxLength(3) }";
        let found = categories(body);
        assert!(
            found.contains(&"bynk.types.field_refinement_not_base"),
            "{found:?}"
        );
    }

    #[test]
    fn bytes_takes_the_length_predicates_and_no_others() {
        // #3806, slice 5: the four length predicates count octets.
        for decl in [
            "type Avatar = Bytes where MaxLength(1048576)",
            "type Digest = Bytes where Length(32)",
            "type Nonce = Bytes where NonEmpty && MaxLength(16)",
            "type Order = { blob: Bytes where MinLength(1) && MaxLength(3) }",
            "type Avatar = Bytes where MaxLength(8)\ntype Order = { pic: Avatar where MinLength(1) }",
        ] {
            assert_clean(decl);
        }
        // Nothing else applies to a `Bytes`.
        for body in [
            "type Order = { blob: Bytes where Positive }",
            "type Order = { blob: Bytes where Matches(\"a\") }",
            "type Order = { blob: Bytes where AtLeast(1) }",
        ] {
            let found = categories(body);
            assert!(
                found.contains(&"bynk.types.predicate_base_mismatch"),
                "{body}: {found:?}"
            );
        }
        // The range rules are a string's: a bound no length satisfies, and a negative one.
        let empty = categories("type Order = { blob: Bytes where MinLength(5) && MaxLength(2) }");
        assert!(empty.contains(&"bynk.types.empty_refinement"), "{empty:?}");
        let negative = categories("type Order = { blob: Bytes where MaxLength(-1) }");
        assert!(
            negative.contains(&"bynk.types.negative_length"),
            "{negative:?}"
        );
    }

    #[test]
    fn a_collection_type_without_a_predicate_is_an_error() {
        for body in [
            "type Lines = List[Line]",
            "type Tags = Set[String]",
            "type Attrs = Map[String, String]",
        ] {
            let found = categories(body);
            assert!(
                found.contains(&"bynk.types.collection_type_needs_refinement"),
                "{body}: {found:?}"
            );
        }
    }

    #[test]
    fn the_collection_forms_check() {
        assert_clean("type Lines = List[Line] where MaxLength(3)");
        assert_clean("type Lines = List[Line] where NonEmpty && MaxLength(100)");
        assert_clean("type Tags = Set[String] where MinLength(1) && MaxLength(10)");
        assert_clean("type Attrs = Map[String, String] where Length(2)");
        assert_clean("type Grid = List[List[Int]] where MaxLength(4)");
        assert_clean("type Order = { lines: List[Line] where MinLength(1) && MaxLength(100) }");
        assert_clean("type Order = { tags: Set[String] where NonEmpty }");
        assert_clean("type Order = { attrs: Map[String, Line] where MaxLength(5) }");
        // A bound is a constant under ADR 0826's rule, as a string's is.
        assert_clean("type Lines = List[Line] where MaxLength(MaxLines)");
        assert_clean("type Order = { lines: List[Line] where MaxLength(MaxLines) }");
        // A named collection, with a further inline bound on the field holding it.
        assert_clean(
            "type Lines = List[Line] where MaxLength(10)\ntype Order = { lines: Lines where MinLength(1) }",
        );
    }

    #[test]
    fn only_the_length_predicates_apply() {
        for body in [
            "type L = List[Int] where Positive",
            "type L = List[Int] where NonNegative",
            "type L = List[String] where Matches(\"a\")",
            "type L = List[Int] where InRange(0, 5)",
            "type O = { xs: List[Int] where Positive }",
        ] {
            let found = categories(body);
            assert!(
                found.contains(&"bynk.types.predicate_base_mismatch"),
                "{body}: {found:?}"
            );
        }
    }

    #[test]
    fn a_negative_or_empty_range_is_refused() {
        assert!(
            categories("type L = List[Int] where MaxLength(-1)")
                .contains(&"bynk.types.negative_length")
        );
        assert!(
            categories("type L = Set[Int] where MinLength(-2)")
                .contains(&"bynk.types.negative_length")
        );
        assert!(
            categories("type L = List[Int] where MinLength(5) && MaxLength(3)")
                .contains(&"bynk.types.empty_refinement")
        );
        assert!(
            categories("type L = List[Int] where Length(2) && Length(3)")
                .contains(&"bynk.types.empty_refinement")
        );
        assert!(
            categories("type O = { xs: Map[String, Int] where NonEmpty && MaxLength(0) }")
                .contains(&"bynk.types.empty_refinement")
        );
    }

    #[test]
    fn a_collection_refinement_takes_no_annotation() {
        let found = categories("type L = List[Int] where MaxLength(3) @example([1])");
        assert!(
            found.contains(&"bynk.types.unknown_annotation"),
            "{found:?}"
        );
    }

    #[test]
    fn a_collection_type_cannot_be_generic_and_its_elements_must_resolve() {
        let found = categories("type L[T] = List[T] where MaxLength(2)");
        assert!(
            found.contains(&"bynk.generics.generic_non_record"),
            "{found:?}"
        );
        let found = categories("type L = List[Missing] where MaxLength(2)");
        assert!(found.contains(&"bynk.resolve.unknown_type"), "{found:?}");
    }

    #[test]
    fn a_collection_type_that_names_itself_terminates() {
        // A list may be empty, so it is not a direct containment cycle; the walks that follow a
        // type's references must still stop.
        let _ = categories("type Tree = List[Tree] where MaxLength(2)");
        let _ =
            categories("type A = List[B] where MaxLength(2)\ntype B = Set[A] where MaxLength(2)");
    }

    // ---- slice 2a: the type-level semantics of a refined collection ----

    /// The shared declarations the type-level tests read.
    const DECLS: &str = "type Lines = List[Line] where MaxLength(3)\ntype Tags = Set[String] where MaxLength(3)\ntype Attrs = Map[String, Int] where MaxLength(3)\n";

    fn with_decls(fns: &str) -> String {
        format!("{DECLS}\n{fns}")
    }

    #[test]
    fn of_builds_a_result_of_the_refined_collection() {
        let body = with_decls(
            "fn mk(xs: List[Line]) -> Result[Lines, ValidationError] {\n  Lines.of(xs)\n}\n\
             fn mkTags(xs: Set[String]) -> Result[Tags, ValidationError] {\n  Tags.of(xs)\n}\n\
             fn mkAttrs(m: Map[String, Int]) -> Result[Attrs, ValidationError] {\n  Attrs.of(m)\n}\n",
        );
        assert_clean(&body);
    }

    #[test]
    fn of_takes_the_collection_it_names_and_one_argument() {
        let wrong = categories(&with_decls(
            "fn f() -> Result[Lines, ValidationError] {\n  Lines.of(5)\n}\n",
        ));
        assert!(
            wrong.contains(&"bynk.types.constructor_base_mismatch"),
            "{wrong:?}"
        );
        let other = categories(&with_decls(
            "fn f(xs: List[Int]) -> Result[Lines, ValidationError] {\n  Lines.of(xs)\n}\n",
        ));
        assert!(
            other.contains(&"bynk.types.constructor_base_mismatch"),
            "{other:?}"
        );
        let arity = categories(&with_decls(
            "fn f() -> Result[Lines, ValidationError] {\n  Lines.of()\n}\n",
        ));
        assert!(arity.contains(&"bynk.types.constructor_arity"), "{arity:?}");
    }

    #[test]
    fn a_refined_collection_reads_as_the_collection_it_names() {
        // Widening to the collection, and its kernel methods, whose results are the collection's own.
        let body = with_decls(
            "fn plain(l: Lines) -> List[Line] {\n  l\n}\n\
             fn count(l: Lines) -> Int {\n  l.length()\n}\n\
             fn skus(l: Lines) -> List[String] {\n  l.map((x) => x.sku)\n}\n\
             fn tagCount(t: Tags) -> Int {\n  t.length()\n}\n\
             fn attrCount(a: Attrs) -> Int {\n  a.length()\n}\n",
        );
        assert_clean(&body);
    }

    #[test]
    fn a_plain_collection_is_not_a_refined_one_without_of() {
        // The brand: no implicit conversion in, only `of` (or an `is` narrowing).
        let found = categories(&with_decls("fn f(xs: List[Line]) -> Lines {\n  xs\n}\n"));
        assert!(
            found.contains(&"bynk.types.return_mismatch"),
            "expected a return mismatch, got {found:?}"
        );
        // And a read that leaves the type yields the plain collection, so appending is not a `Lines`.
        let appended = categories(&with_decls(
            "fn f(l: Lines, x: Line) -> Lines {\n  l.append(x)\n}\n",
        ));
        assert!(
            appended.contains(&"bynk.types.return_mismatch"),
            "{appended:?}"
        );
    }

    #[test]
    fn two_refined_collections_over_one_collection_stay_distinct() {
        let body = "type A = List[Line] where MaxLength(3)\ntype B = List[Line] where MaxLength(3)\n\nfn f(a: A) -> B {\n  a\n}\n";
        let found = categories(body);
        assert!(found.contains(&"bynk.types.return_mismatch"), "{found:?}");
    }

    #[test]
    fn a_refined_collection_binds_a_generic_collection_parameter() {
        // `unify` widens as `compatible` does, so `T` is bound from the collection it names.
        let body = with_decls(
            "fn count[T](xs: List[T]) -> Int {\n  xs.length()\n}\n\
             fn countSet[T: Key](xs: Set[T]) -> Int {\n  xs.length()\n}\n\
             fn countMap[V](m: Map[String, V]) -> Int {\n  m.length()\n}\n\
             fn viaList(l: Lines) -> Int {\n  count(l)\n}\n\
             fn viaSet(t: Tags) -> Int {\n  countSet(t)\n}\n\
             fn viaMap(a: Attrs) -> Int {\n  countMap(a)\n}\n",
        );
        assert_clean(&body);
    }

    #[test]
    fn a_method_the_refined_collection_declares_wins_over_the_kernel() {
        // `length` here answers a `String`, which the kernel's `length` (an `Int`) never would.
        let body = with_decls(
            "fn Lines.length(self) -> String {\n  \"declared\"\n}\n\
             fn declared(l: Lines) -> String {\n  l.length()\n}\n\
             fn kernel(xs: List[Line]) -> Int {\n  xs.length()\n}\n",
        );
        assert_clean(&body);
        // And without a declared method the kernel's answers, an `Int`.
        let kernel = categories(&with_decls(
            "fn viaKernel(l: Lines) -> String {\n  l.length()\n}\n",
        ));
        assert!(kernel.contains(&"bynk.types.return_mismatch"), "{kernel:?}");
    }

    #[test]
    fn is_narrows_a_set_and_a_map_to_their_refined_collections() {
        let body = with_decls(
            "fn tagCount(t: Tags) -> Int {\n  t.length()\n}\n\
             fn attrCount(a: Attrs) -> Int {\n  a.length()\n}\n\
             fn viaSet(xs: Set[String]) -> Int {\n  if xs is Tags {\n    tagCount(xs)\n  } else {\n    0\n  }\n}\n\
             fn viaMap(m: Map[String, Int]) -> Int {\n  if m is Attrs {\n    attrCount(m)\n  } else {\n    0\n  }\n}\n",
        );
        assert_clean(&body);
        // A `Set` of another element is not the collection `Tags` names.
        let wrong = categories(&with_decls(
            "fn f(xs: Set[Int]) -> Bool {\n  xs is Tags\n}\n",
        ));
        assert!(wrong.contains(&"bynk.types.is_base_mismatch"), "{wrong:?}");
    }

    #[test]
    fn is_narrows_a_collection_to_the_refined_one() {
        let body = with_decls(
            "fn count(l: Lines) -> Int {\n  l.length()\n}\n\
             fn viaIs(xs: List[Line]) -> Int {\n  if xs is Lines {\n    count(xs)\n  } else {\n    0\n  }\n}\n",
        );
        assert_clean(&body);
        // `is` checks a value of the collection it names: another type is `is_base_mismatch`.
        let wrong = categories(&with_decls("fn f(n: Int) -> Bool {\n  n is Lines\n}\n"));
        assert!(wrong.contains(&"bynk.types.is_base_mismatch"), "{wrong:?}");
    }

    #[test]
    fn a_refined_collection_that_names_itself_resolves() {
        // The placeholder in the collection-base table stops the resolution looping.
        let body = "type Tree = List[Tree] where MaxLength(2)\n\nfn f(t: Tree) -> Int {\n  t.length()\n}\n";
        assert_clean(body);
    }
}

/// #4879: an `event` field's refinement is validated as a `type` record field's is. An event body
/// is a record body, but only a `type`'s reached `check_type_decl`, so `event E = { s: String where
/// Positive }` compiled clean.
#[cfg(test)]
mod event_refinement_tests {
    use crate::testkit::analyse;

    fn event_source(decl: &str) -> String {
        format!("context t.c\n\ntype Line = {{ sku: String }}\n\n{decl}\n")
    }

    fn found(decl: &str) -> Vec<&'static str> {
        analyse(&[("t/c.bynk", &event_source(decl))]).categories()
    }

    #[test]
    fn a_predicate_that_does_not_fit_its_event_field_is_refused() {
        for decl in [
            "event E = { s: String where Positive }",
            "event E = { n: Int where MaxLength(2) }",
            "event E = { ok: Int where Positive, s: String where Positive }",
        ] {
            let got = found(decl);
            assert!(
                got.contains(&"bynk.types.predicate_base_mismatch"),
                "{decl}: {got:?}"
            );
        }
    }

    #[test]
    fn an_event_field_is_refused_where_the_same_type_field_is() {
        for body in [
            "{ s: String where MinLength(5) where MaxLength(2) }",
            "{ n: Int where AtLeast(5) where AtMost(2) }",
        ] {
            let as_type = found(&format!("type R = {body}"));
            let as_event = found(&format!("event E = {body}"));
            assert!(!as_type.is_empty(), "{body}: a `type` should refuse it");
            assert_eq!(as_type, as_event, "{body}");
        }
    }

    #[test]
    fn a_valid_scalar_bound_on_an_event_stays_clean() {
        analyse(&[(
            "t/c.bynk",
            &event_source("event E = { n: Int where Positive, s: String where MaxLength(20) }"),
        )])
        .assert_clean();
    }

    /// A collection field's length bound is accepted on an event as on a `type` (#3806), and one
    /// that does not fit its collection is refused as a `type`'s is.
    #[test]
    fn an_event_collection_bound_is_validated_as_a_types_is() {
        let decl = "event E = { lines: List[Line] where MaxLength(10) }";
        analyse(&[("t/c.bynk", &event_source(decl))]).assert_clean();
        for body in [
            "{ lines: List[Line] where MaxLength(-1) }",
            "{ lines: List[Line] where Positive }",
        ] {
            let as_type = found(&format!("type R = {body}"));
            // An event's unbounded-payload warning is its own, apart from the refinement rules.
            let as_event: Vec<_> = found(&format!("event E = {body}"))
                .into_iter()
                .filter(|c| *c != "bynk.event.unbounded_payload")
                .collect();
            assert!(!as_type.is_empty(), "{body}: a `type` should refuse it");
            assert_eq!(as_type, as_event, "{body}");
        }
    }

    #[test]
    fn a_scalar_next_to_a_collection_bound_is_still_checked() {
        let got =
            found("event E = { lines: List[Line] where MaxLength(10), s: String where Positive }");
        assert_eq!(got, ["bynk.types.predicate_base_mismatch"], "{got:?}");
    }
}

/// #4921: a record literal holds its inline field refinements. A literal written into a bounded
/// field is checked now, with the code a literal in a refined position draws; anything else is
/// checked as the record is built (the emitter), which `field_bound` tells apart.
#[cfg(test)]
mod record_literal_bound_tests {
    use crate::testkit::analyse;

    const CODE: &str = "bynk.refine.literal_violates";

    fn found(body: &str) -> Vec<&'static str> {
        let src = format!("context t.c\n\n{body}\n");
        analyse(&[("t/c.bynk", &src)]).categories()
    }

    fn clean(body: &str) {
        let src = format!("context t.c\n\n{body}\n");
        analyse(&[("t/c.bynk", &src)]).assert_clean();
    }

    fn found_with(decls: &str, body: &str) -> Vec<&'static str> {
        found(&format!("{decls}{body}"))
    }

    #[test]
    fn a_literal_outside_an_inline_bound_is_refused_for_each_base() {
        for body in [
            "type R = { q: Int where Positive }\nfn f() -> R { R { q: 0 } }",
            "type R = { q: Int where InRange(1, 10) }\nfn f() -> R { R { q: 11 } }",
            "type R = { s: String where MaxLength(2) }\nfn f() -> R { R { s: \"abc\" } }",
            "type R = { s: String where NonEmpty }\nfn f() -> R { R { s: \"\" } }",
            "type R = { x: Float where Positive }\nfn f() -> R { R { x: 0.0 } }",
            "type R = { d: Decimal where Positive }\nfn f() -> R { R { d: -1.00d } }",
        ] {
            let got = found(body);
            assert_eq!(got, [CODE], "{body}: {got:?}");
        }
    }

    #[test]
    fn a_literal_inside_the_bound_is_accepted() {
        clean(
            "type R = { q: Int where Positive, s: String where MaxLength(2) }\nfn f() -> R { R { q: 1, s: \"ab\" } }",
        );
    }

    #[test]
    fn a_value_that_is_not_a_literal_is_left_to_the_run_time_check() {
        clean("type R = { q: Int where Positive }\nfn f(n: Int) -> R { R { q: n } }");
        clean("type R = { q: Int where Positive }\nfn f(q: Int) -> R { R { q } }");
        clean("type R = { q: Int where Positive }\nfn f() -> R { R { q: 2 - 1 } }");
    }

    #[test]
    fn a_spread_override_is_checked_and_the_base_is_not() {
        let found = found(
            "type R = { q: Int where Positive, n: Int }\nfn f(r: R) -> R { R { ...r, q: 0 } }",
        );
        assert_eq!(found, [CODE], "{found:?}");
        clean("type R = { q: Int where Positive, n: Int }\nfn f(r: R) -> R { R { ...r, n: 0 } }");
    }

    #[test]
    fn a_named_refined_field_with_an_inline_bound_on_top_is_checked_for_the_inline_one() {
        let found = found(
            "type Sku = String where MinLength(2)\ntype R = { sku: Sku where MaxLength(4) }\nfn f() -> R { R { sku: \"abcde\" } }",
        );
        assert!(found.contains(&CODE), "{found:?}");
    }

    #[test]
    fn a_record_nested_in_an_event_is_checked_where_it_is_built() {
        let found = found(
            "type R = { q: Int where Positive }\nevent E = { r: R }\nfn f() -> E { E { r: R { q: 0 } } }",
        );
        assert_eq!(found, [CODE], "{found:?}");
    }

    #[test]
    fn a_generic_record_s_scalar_bound_is_checked_like_any_other() {
        let generic = "type Page[T] = { items: List[T], n: Int where Positive }\n";
        let found = found(&format!(
            "{generic}fn f() -> Page[Int] {{ Page {{ items: [], n: 0 }} }}"
        ));
        assert_eq!(found, [CODE], "{found:?}");
        let found = found_with(
            generic,
            "fn f(r: Page[Int]) -> Page[Int] { Page { ...r, n: 0 } }",
        );
        assert_eq!(found, [CODE], "{found:?}");
        clean(&format!(
            "{generic}fn f(k: Int) -> Page[Int] {{ Page {{ items: [], n: k }} }}\nfn g() -> Page[Int] {{ Page {{ items: [], n: 1 }} }}"
        ));
    }

    #[test]
    fn a_collection_bound_and_a_record_without_a_bound_are_untouched() {
        clean("type L = { xs: List[Int] }\nfn f() -> L { L { xs: [] } }");
        clean("type P = { a: Int, b: String }\nfn f() -> P { P { a: 0, b: \"\" } }");
    }
}
