//! #4120: generators for `List`, `Set`, `Map` and `Option`, and the types containing them.
//!
//! A collection is drawn from its element generators (`rng.list` draws up to eight elements,
//! sharing a size budget with any nested collection); an `Option` is `None` or `Some` of an
//! element. The boundary values are the empty collection, `None`, and a one-element collection of
//! the element's canonical value. A collection shrinks by dropping elements and then by shrinking
//! the remaining ones; an `Option` shrinks to `None` and then shrinks its payload.

use super::*;
use crate::emitter::internal_fault::FaultSite;
use bynk_check::checker::Types;
use bynk_syntax::ast::{BaseType, Refinement, TypeBody, TypeDecl};
use bynk_ts::{TsArrowBody, TsExpr, TsParam};
use std::sync::Arc;

/// How many levels of a type an element of a collection is drawn through.
const COLLECTION_ELEM_DEPTH: u32 = 3;

/// `(<params>) => <body>`.
fn arrow(params: &[&str], body: TsExpr) -> TsExpr {
    TsExpr::Arrow {
        params: params
            .iter()
            .map(|p| TsParam::new((*p).to_string(), None))
            .collect(),
        is_async: false,
        generics: Vec::new(),
        return_type: None,
        body: Box::new(TsArrowBody::Expr(Box::new(body))),
    }
}

/// `{ key: <k>, value: <v> }`, the entry shape `__bynkMapOf` reads.
fn entry(k: TsExpr, v: TsExpr) -> TsExpr {
    TsExpr::Paren(Box::new(TsExpr::object(vec![
        ("key".to_string(), k),
        ("value".to_string(), v),
    ])))
}

/// The element of a resolved list, set or option, or the key and value of a map.
enum Shape {
    List(checker::TyId),
    Set(checker::TyId),
    Option(checker::TyId),
    Map(checker::TyId, checker::TyId),
}

fn shape(ty: checker::TyId, tys: &Arc<Types>) -> Option<Shape> {
    match &*tys.get(ty) {
        checker::Ty::List(t) => Some(Shape::List(*t)),
        checker::Ty::Set(t) => Some(Shape::Set(*t)),
        checker::Ty::Option(t) => Some(Shape::Option(*t)),
        checker::Ty::Map(k, v) => Some(Shape::Map(*k, *v)),
        checker::Ty::Base(_)
        | checker::Ty::Named { .. }
        | checker::Ty::Error
        | checker::Ty::Never
        | checker::Ty::Result(..)
        | checker::Ty::Effect(_)
        | checker::Ty::HttpResult(_, _)
        | checker::Ty::QueueResult
        | checker::Ty::HttpOutcome(_)
        | checker::Ty::BoundaryRejection
        | checker::Ty::Asset
        | checker::Ty::RequestHeaders
        | checker::Ty::RequestQuery
        | checker::Ty::RequestCookies
        | checker::Ty::TokenClaims
        | checker::Ty::Query(_)
        | checker::Ty::Stream(_)
        | checker::Ty::Connection(_)
        | checker::Ty::TestConnection(_)
        | checker::Ty::ValidationError
        | checker::Ty::DecodeError
        | checker::Ty::Unit
        | checker::Ty::Actor(_)
        | checker::Ty::ActorSum(_)
        | checker::Ty::Fn { .. }
        | checker::Ty::Var(_) => None,
    }
}

/// The draw of a `List`, `Set`, `Map` or `Option`, or `None` for any other type.
pub(super) fn collection_gen_ts(
    ty: checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    depth: u32,
    tys: &Arc<Types>,
    site: FaultSite<'_>,
) -> Option<TsExpr> {
    let sh = shape(ty, tys)?;
    // A collection's elements are drawn a few levels deep at most: the empty collection ends a
    // type that recurses through one, and a generator inlined at every level of such a type
    // would otherwise grow with the branching to the power of the depth.
    let elem_depth = depth.saturating_sub(1).min(COLLECTION_ELEM_DEPTH);
    let elem = |t: checker::TyId| {
        coerce_int_field(
            t,
            types,
            tys,
            gen_ts_for_ty(t, types, elem_depth, tys, site),
        )
    };
    let list = |body: TsExpr| method_call(ident("rng"), "list", vec![arrow(&[], body)]);
    Some(match sh {
        Shape::List(t) => list(elem(t)),
        Shape::Set(t) => call(ident("__bynkSetOf"), vec![list(elem(t))]),
        Shape::Option(t) => method_call(
            ident("rng"),
            "pick",
            vec![TsExpr::array(vec![
                arrow(&[], ident("None")),
                arrow(&[], call(ident("Some"), vec![elem(t)])),
            ])],
        ),
        Shape::Map(k, v) => call(ident("__bynkMapOf"), vec![list(entry(elem(k), elem(v)))]),
    })
}

/// #3806: whether `name` is a refined collection, and its declaration.
pub(super) fn named_collection<'a>(
    name: &str,
    types: &'a HashMap<String, Arc<TypeDecl>>,
) -> Option<&'a TypeDecl> {
    types
        .get(name)
        .map(|d| d.as_ref())
        .filter(|d| matches!(d.body, TypeBody::RefinedCollection { .. }))
}

/// #3806: the collection a named refined collection stands for, and its predicates with the
/// `field` bound written on a field of that type: the draw must satisfy both.
pub(super) fn merged_named_bound(
    name: &str,
    field: &Refinement,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Arc<Types>,
) -> Option<(checker::TyId, Refinement)> {
    let TypeBody::RefinedCollection {
        shape, refinement, ..
    } = &named_collection(name, types)?.body
    else {
        return None;
    };
    let collection = checker::resolve_type_ref(shape, types, tys)?;
    let mut merged = refinement.clone()?;
    merged.predicates.extend(field.predicates.iter().cloned());
    Some((collection, merged))
}

/// #3806: the element counts `(lo, hi)` a refined collection's length predicates allow. A bound
/// with no upper end draws up to eight more than its lower end, as an unbounded list draws up to
/// eight.
pub(super) fn count_bounds(refinement: Option<&Refinement>) -> (i64, i64) {
    use bynk_syntax::ast::PredKind;
    let (mut lo, mut hi) = (0_i64, None::<i64>);
    let cap = |h: &mut Option<i64>, n: i64| *h = Some(h.map_or(n, |c| c.min(n)));
    for p in refinement.into_iter().flat_map(|r| &r.predicates) {
        match &p.kind {
            PredKind::NonEmpty => lo = lo.max(1),
            PredKind::MinLength(n) => lo = lo.max(*n),
            PredKind::MaxLength(n) => cap(&mut hi, *n),
            PredKind::Length(n) => {
                lo = lo.max(*n);
                cap(&mut hi, *n);
            }
            // No other predicate is a length predicate on a collection.
            PredKind::Matches(_)
            | PredKind::InRange(..)
            | PredKind::InRangeF(..)
            | PredKind::InRangeD(..)
            | PredKind::InRangeDur(..)
            | PredKind::AtLeast(_)
            | PredKind::AtMost(_)
            | PredKind::NonNegative
            | PredKind::Positive
            | PredKind::IsoDate
            | PredKind::Cron => {}
        }
    }
    (lo, hi.unwrap_or(lo.max(8)).max(lo))
}

/// How many elements a boundary value is written out as a literal array of. A larger one is built
/// when the test runs (`Array.from`), so a bound a user declares large cannot make the emitter
/// print that many nodes.
const LITERAL_BOUNDARY_ELEMS: i64 = 16;

/// The largest count a boundary value is built for at all: a bound above it is a size no test
/// wants to allocate, and the draws and the smallest boundary still cover the bound.
const LARGEST_BOUNDARY_ELEMS: i64 = 1024;

/// `n` copies of `elem`: a literal array when `n` is small, `Array.from({ length: n }, () => elem)`
/// when it is not.
fn repeated(elem: TsExpr, n: i64) -> TsExpr {
    if n <= LITERAL_BOUNDARY_ELEMS {
        return TsExpr::array(vec![elem; n as usize]);
    }
    call(
        ident("globalThis.Array.from"),
        vec![
            TsExpr::object(vec![("length".to_string(), num_lit(n.to_string()))]),
            arrow(&[], elem),
        ],
    )
}

/// #3806: the draw of a refined collection: its elements as an unbounded collection's, in a count
/// within the bound. A `List` is drawn at a count in range; a `Set` or `Map` is drawn the same way
/// and again if duplicates took it below the lower bound (`rng.bounded`). `ty` is the collection
/// the type is a refinement of.
pub(super) fn bounded_gen_ts(
    ty: checker::TyId,
    refinement: Option<&Refinement>,
    types: &HashMap<String, Arc<TypeDecl>>,
    depth: u32,
    tys: &Arc<Types>,
    site: FaultSite<'_>,
) -> Option<TsExpr> {
    let sh = shape(ty, tys)?;
    let (lo, hi) = count_bounds(refinement);
    let elem_depth = depth.saturating_sub(1).min(COLLECTION_ELEM_DEPTH);
    let elem = |t: checker::TyId| {
        coerce_int_field(
            t,
            types,
            tys,
            gen_ts_for_ty(t, types, elem_depth, tys, site),
        )
    };
    let between = |body: TsExpr| {
        method_call(
            ident("rng"),
            "listBetween",
            vec![
                num_lit(lo.to_string()),
                num_lit(hi.to_string()),
                arrow(&[], body),
            ],
        )
    };
    let bounded = |draw: TsExpr| {
        method_call(
            ident("rng"),
            "bounded",
            vec![
                num_lit(lo.to_string()),
                num_lit(hi.to_string()),
                arrow(&[], draw),
            ],
        )
    };
    Some(match sh {
        Shape::List(t) => between(elem(t)),
        Shape::Set(t) => bounded(call(ident("__bynkSetOf"), vec![between(elem(t))])),
        Shape::Map(k, v) => bounded(call(
            ident("__bynkMapOf"),
            vec![between(entry(elem(k), elem(v)))],
        )),
        Shape::Option(_) => return None,
    })
}

/// #3806: the canonical value of a refined collection: the fewest elements its bound allows, each
/// canonical. A `Set` or `Map` cannot repeat one canonical element, so with a lower bound above
/// nothing it is the generator's draw at a fixed seed.
pub(super) fn bounded_canon_ts(
    ty: checker::TyId,
    refinement: Option<&Refinement>,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Arc<Types>,
    site: FaultSite<'_>,
) -> Option<TsExpr> {
    let (lo, _) = count_bounds(refinement);
    let sh = shape(ty, tys)?;
    match sh {
        Shape::List(t) => {
            let canon = coerce_int_field(
                t,
                types,
                tys,
                canon_ts_for_ty(t, types, test_suites::PROP_GEN_DEPTH, tys, site),
            );
            Some(repeated(canon, lo))
        }
        Shape::Set(_) | Shape::Map(..) if lo == 0 => collection_canon_ts(ty, tys),
        Shape::Set(_) | Shape::Map(..) => {
            let draw = bounded_gen_ts(
                ty,
                refinement,
                types,
                test_suites::PROP_GEN_DEPTH,
                tys,
                site,
            )?;
            Some(call(
                arrow(&["rng"], draw),
                vec![call(ident("__bynkRng"), vec![num_lit("0")])],
            ))
        }
        Shape::Option(_) => None,
    }
}

/// #3806: the boundary values and shrinker of a refined collection: the smallest and the largest
/// count its bound allows (a `Set` or `Map`, which cannot repeat an element, has its canonical
/// value), and the unbounded collection's shrinker kept inside the bound.
pub(super) fn bounded_boundaries_shrink(
    ty: checker::TyId,
    refinement: Option<&Refinement>,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Arc<Types>,
    site: FaultSite<'_>,
) -> Option<(Vec<TsExpr>, TsExpr)> {
    let (lo, hi) = count_bounds(refinement);
    let (_, shrink) = collection_boundaries_shrink(ty, types, tys, site)?;
    let smallest = bounded_canon_ts(ty, refinement, types, tys, site)?;
    let mut boundaries = vec![smallest];
    if let Shape::List(t) = shape(ty, tys)?
        && hi > lo
        && hi <= LARGEST_BOUNDARY_ELEMS
    {
        let canon = coerce_int_field(
            t,
            types,
            tys,
            canon_ts_for_ty(t, types, test_suites::PROP_GEN_DEPTH, tys, site),
        );
        boundaries.push(repeated(canon, hi));
    }
    let within = call(
        ident("__bynkWithinCount"),
        vec![shrink, num_lit(lo.to_string()), num_lit(hi.to_string())],
    );
    Some((boundaries, within))
}

/// The canonical value of a collection or option: empty, or `None`.
pub(super) fn collection_canon_ts(ty: checker::TyId, tys: &Arc<Types>) -> Option<TsExpr> {
    Some(match shape(ty, tys)? {
        Shape::List(_) => TsExpr::array(vec![]),
        Shape::Set(_) => new(member(ident("globalThis"), "Set"), Vec::new()),
        Shape::Map(..) => new(member(ident("globalThis"), "Map"), Vec::new()),
        Shape::Option(_) => ident("None"),
    })
}

/// The boundary values and the shrinker of a collection or option binding.
pub(super) fn collection_boundaries_shrink(
    ty: checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Arc<Types>,
    site: FaultSite<'_>,
) -> Option<(Vec<TsExpr>, TsExpr)> {
    let sh = shape(ty, tys)?;
    let canon = |t: checker::TyId| {
        coerce_int_field(
            t,
            types,
            tys,
            canon_ts_for_ty(t, types, test_suites::PROP_GEN_DEPTH, tys, site),
        )
    };
    let empty = collection_canon_ts(ty, tys)?;
    let one = match &sh {
        Shape::List(t) => TsExpr::array(vec![canon(*t)]),
        Shape::Set(t) => call(ident("__bynkSetOf"), vec![TsExpr::array(vec![canon(*t)])]),
        Shape::Option(t) => call(ident("Some"), vec![canon(*t)]),
        Shape::Map(k, v) => call(
            ident("__bynkMapOf"),
            vec![TsExpr::array(vec![entry(canon(*k), canon(*v))])],
        ),
    };
    let shrink = match &sh {
        Shape::List(t) => call(
            ident("__bynkShrinkList"),
            vec![ident("v"), elem_shrink_ts(*t, types, tys)],
        ),
        Shape::Option(t) => call(
            ident("__bynkShrinkOption"),
            vec![ident("v"), elem_shrink_ts(*t, types, tys)],
        ),
        Shape::Set(t) => method_call(
            call(
                ident("__bynkShrinkList"),
                vec![
                    TsExpr::array(vec![TsExpr::Spread(Box::new(ident("v")))]),
                    elem_shrink_ts(*t, types, tys),
                ],
            ),
            "map",
            vec![arrow(
                &["__l"],
                call(ident("__bynkSetOf"), vec![ident("__l")]),
            )],
        ),
        Shape::Map(_, v) => method_call(
            call(
                ident("__bynkShrinkList"),
                vec![
                    method_call(
                        TsExpr::array(vec![TsExpr::Spread(Box::new(ident("v")))]),
                        "map",
                        vec![arrow(
                            &["__e"],
                            entry(
                                crate::ts_build::index(ident("__e"), num_lit("0")),
                                crate::ts_build::index(ident("__e"), num_lit("1")),
                            ),
                        )],
                    ),
                    arrow(
                        &["__e"],
                        method_call(
                            call(
                                elem_shrink_ts(*v, types, tys),
                                vec![member(ident("__e"), "value")],
                            ),
                            "map",
                            vec![arrow(
                                &["__x"],
                                entry(member(ident("__e"), "key"), ident("__x")),
                            )],
                        ),
                    ),
                ],
            ),
            "map",
            vec![arrow(
                &["__l"],
                call(ident("__bynkMapOf"), vec![ident("__l")]),
            )],
        ),
    };
    Some((vec![empty, one], shrink))
}

/// A shrinker for one element: `(x) => <candidates>`. Plain scalars and nested collections shrink;
/// a record or a sum keeps its value (its collection shrinks by dropping it instead).
fn elem_shrink_ts(
    ty: checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Arc<Types>,
) -> TsExpr {
    let none = || arrow(&["__x"], TsExpr::array(vec![]));
    let via = |f: &str, extra: Vec<TsExpr>| {
        let mut args = vec![ident("__x")];
        args.extend(extra);
        arrow(&["__x"], call(ident(f), args))
    };
    // A nested `Int` is a `number`; its shrinker works on `bigint`.
    let int_via = |floor: i64| {
        arrow(
            &["__x"],
            method_call(
                call(
                    ident("__bynkShrinkInt"),
                    vec![
                        call(ident("globalThis.BigInt"), vec![ident("__x")]),
                        TsExpr::bigint(floor),
                    ],
                ),
                "map",
                vec![ident("globalThis.Number")],
            ),
        )
    };
    match &*tys.get(ty) {
        checker::Ty::Base(BaseType::Int) => int_via(0),
        checker::Ty::Base(BaseType::String) => via("__bynkShrinkString", vec![num_lit("0")]),
        checker::Ty::Base(BaseType::Float) => via("__bynkShrinkNum", vec![num_lit("0")]),
        checker::Ty::Base(BaseType::Duration | BaseType::Instant) => {
            via("__bynkShrinkMillis", vec![])
        }
        checker::Ty::Base(BaseType::Decimal) => via("__bynkShrinkDecimal", vec![]),
        checker::Ty::Base(BaseType::Bytes) => via("__bynkShrinkBytes", vec![]),
        checker::Ty::Base(BaseType::Bool) => arrow(
            &["__x"],
            cond_expr(
                ident("__x"),
                TsExpr::array(vec![TsExpr::Lit(bynk_ts::TsLit::Bool(false))]),
                TsExpr::array(vec![]),
            ),
        ),
        checker::Ty::Named { name, .. } => match types.get(name).map(|d| &d.body) {
            // #3806: a nested refined collection keeps its value, as a nested set or map does.
            Some(TypeBody::RefinedCollection { .. }) => none(),
            Some(TypeBody::Refined {
                base, refinement, ..
            })
            | Some(TypeBody::Opaque {
                base, refinement, ..
            }) => match base {
                BaseType::Int => int_via(int_bounds(refinement.as_ref()).2),
                BaseType::String => match string_gen_spec(refinement.as_ref()) {
                    Some(spec) => arrow(
                        &["__x"],
                        call(
                            ident("__bynkShrinkMatch"),
                            vec![ident("__x"), str_lit(spec)],
                        ),
                    ),
                    None => via(
                        "__bynkShrinkString",
                        vec![num_lit(str_min(refinement.as_ref()).to_string())],
                    ),
                },
                BaseType::Float
                | BaseType::Bool
                | BaseType::Duration
                | BaseType::Instant
                | BaseType::Bytes
                | BaseType::Decimal => none(),
            },
            Some(TypeBody::Record(_) | TypeBody::Sum(_)) | None => none(),
        },
        checker::Ty::List(t) => arrow(
            &["__x"],
            call(
                ident("__bynkShrinkList"),
                vec![ident("__x"), elem_shrink_ts(*t, types, tys)],
            ),
        ),
        checker::Ty::Option(t) => arrow(
            &["__x"],
            call(
                ident("__bynkShrinkOption"),
                vec![ident("__x"), elem_shrink_ts(*t, types, tys)],
            ),
        ),
        // A nested set or map keeps its value: the outer collection shrinks around it.
        checker::Ty::Set(_) | checker::Ty::Map(..) => none(),
        checker::Ty::Error
        | checker::Ty::Never
        | checker::Ty::Result(..)
        | checker::Ty::Effect(_)
        | checker::Ty::HttpResult(_, _)
        | checker::Ty::QueueResult
        | checker::Ty::HttpOutcome(_)
        | checker::Ty::BoundaryRejection
        | checker::Ty::Asset
        | checker::Ty::RequestHeaders
        | checker::Ty::RequestQuery
        | checker::Ty::RequestCookies
        | checker::Ty::TokenClaims
        | checker::Ty::Query(_)
        | checker::Ty::Stream(_)
        | checker::Ty::Connection(_)
        | checker::Ty::TestConnection(_)
        | checker::Ty::ValidationError
        | checker::Ty::DecodeError
        | checker::Ty::Unit
        | checker::Ty::Actor(_)
        | checker::Ty::ActorSum(_)
        | checker::Ty::Fn { .. }
        | checker::Ty::Var(_) => none(),
    }
}
