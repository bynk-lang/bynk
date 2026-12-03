//! Durable event delivery §8.1 (#3898): `bynk.event.unbounded_payload`, a warning on an
//! `event` whose payload is plainly unbounded in size.
//!
//! An event will travel as one Cloudflare Queue message, which holds at most 128 KB (about
//! 127,000 bytes of it the event's own), so a large event will fault its handler. The size is
//! only known at run time, so this is a hint, not a check: it fires where large events come
//! from, a `Bytes`, or a `List`, `Map` or `Set` of a non-scalar type that no upper bound
//! (`MaxLength(n)` or `Length(n)`) bounds; a lower bound alone does not. A `Bytes` is bounded by
//! an upper bound on its octets, as a collection is by one on its count, but the bound is itself a
//! size: its base64 (`4 * ceil(n / 3)` characters) must fit one message, or it warns that the bound is
//! too large. A payload of scalars and `String`s does not warn, since nearly every event would.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bynk_syntax::ast::{BaseType, EventDecl, PredKind, Refinement, TypeBody, TypeDecl, TypeRef};
use bynk_syntax::error::CompileError;

use crate::context_checks::ts_type_ref_display;

/// The byte budget the warning names (track D3).
const EVENT_BUDGET_BYTES: u32 = 127_000;

/// Warn on each event of `events` whose payload reaches an unbounded `Bytes` or collection.
pub(crate) fn check_event_payload_sizes<'a>(
    events: impl Iterator<Item = &'a EventDecl>,
    types: &HashMap<String, Arc<TypeDecl>>,
    errors: &mut Vec<CompileError>,
) {
    let mut events: Vec<&EventDecl> = events.collect();
    events.sort_by_key(|e| e.span);
    for event in events {
        let found = event.body.fields.iter().find_map(|field| {
            let mut seen = HashSet::new();
            unbounded(&field.type_ref, field.refinement.as_ref(), types, &mut seen)
                .map(|what| (field, what))
        });
        let Some((field, found)) = found else {
            continue;
        };
        let Unbounded { what, too_large } = found;
        let (tail, advice) = if too_large {
            (
                "which is more than one queue message can carry",
                format!(
                    "on Workers an event must fit one queue message, about {EVENT_BUDGET_BYTES} bytes, \
                     and a `Bytes` travels as base64, a third larger than its octets; lower the bound \
                     or store the value (R2, D1) and send a reference to it"
                ),
            )
        } else {
            (
                "which has no size bound",
                format!(
                    "on Workers an event must fit one queue message, about {EVENT_BUDGET_BYTES} bytes; \
                     store a large value (R2, D1) and send a reference to it, or bound a collection \
                     with a refinement such as `MaxLength(n)`"
                ),
            )
        };
        errors.push(
            CompileError::new(
                "bynk.event.unbounded_payload",
                field.name.span,
                format!(
                    "event `{}`'s field `{}` reaches {what}, {tail}",
                    event.name.name, field.name.name
                ),
            )
            .with_note(advice),
        );
    }
}

/// What an event's payload reaches that nothing bounds well enough: the part (`what`), and whether it
/// is bounded but by more than one queue message holds (`too_large`, a `Bytes` only).
struct Unbounded {
    what: String,
    too_large: bool,
}

impl Unbounded {
    fn none(what: String) -> Self {
        Self {
            what,
            too_large: false,
        }
    }
}

/// #3806, slice 5: what a `Bytes` named `what`, carrying `refinements`, reaches: nothing when an upper
/// bound keeps its base64 inside one queue message, a warning that it is unbounded when no upper bound
/// is written, and one that the bound is too large when it is written but cannot fit.
fn bytes_unbounded(what: String, refinements: &[Option<&Refinement>]) -> Option<Unbounded> {
    match bytes_upper_bound(refinements) {
        None => Some(Unbounded::none(what)),
        Some(n) if bytes_fit_a_message(n) => None,
        Some(n) => Some(Unbounded {
            what: format!("{what} bounded at {n} octets"),
            too_large: true,
        }),
    }
}

/// #3806, slice 5: the least upper bound `refinements` put on a `Bytes`'s octets, if any.
fn bytes_upper_bound(refinements: &[Option<&Refinement>]) -> Option<i64> {
    refinements
        .iter()
        .flatten()
        .flat_map(|r| &r.predicates)
        .filter_map(|p| match p.kind {
            PredKind::MaxLength(n) | PredKind::Length(n) => Some(n),
            _ => None,
        })
        .min()
}

/// Whether the base64 of `octets` octets, `4 * ceil(octets / 3)` characters, fits one queue message.
/// Done in `i128`, since a bound is a user-written number.
fn bytes_fit_a_message(octets: i64) -> bool {
    let octets = i128::from(octets.max(0));
    4 * ((octets + 2) / 3) <= i128::from(EVENT_BUDGET_BYTES)
}

/// What unbounded part `t` reaches, if any. `refinement` is the refinement written on the
/// field or type that holds `t`; any refinement counts as a bound.
fn unbounded(
    t: &TypeRef,
    refinement: Option<&Refinement>,
    types: &HashMap<String, Arc<TypeDecl>>,
    seen: &mut HashSet<String>,
) -> Option<Unbounded> {
    match t {
        // #3806, slice 5: a `Bytes` is bounded by an upper bound on its octets, as a collection is,
        // but its bound is itself a size, so it must also fit one queue message once base64-encoded.
        // `Bytes where MinLength(1)` still warns.
        TypeRef::Base(BaseType::Bytes, _) => bytes_unbounded("`Bytes`".into(), &[refinement]),
        TypeRef::Base(..) => None,
        TypeRef::Option(inner, _) => unbounded(inner, refinement, types, seen),
        // #3806: only an upper bound (`MaxLength(n)` or `Length(n)`) bounds a collection; a lower
        // bound (`NonEmpty`, `MinLength(1)`) says nothing about how large it can grow.
        TypeRef::List(..) | TypeRef::Set(..) | TypeRef::Map(..)
            if refinement.is_some_and(has_upper_bound) =>
        {
            None
        }
        TypeRef::List(elem, _) | TypeRef::Set(elem, _) if !is_scalar(elem, types) => {
            Some(Unbounded::none(format!(
                "`{}`, a collection of a non-scalar type",
                ts_type_ref_display(t)
            )))
        }
        TypeRef::Map(_, value, _) if !is_scalar(value, types) => Some(Unbounded::none(format!(
            "`{}`, a collection of a non-scalar type",
            ts_type_ref_display(t)
        ))),
        TypeRef::List(elem, _) | TypeRef::Set(elem, _) => unbounded(elem, None, types, seen),
        TypeRef::Map(_, value, _) => unbounded(value, None, types, seen),
        TypeRef::Named(id) => {
            if !seen.insert(id.name.clone()) {
                return None;
            }
            let decl = types.get(&id.name)?;
            match &decl.body {
                TypeBody::Refined {
                    base: BaseType::Bytes,
                    refinement: r,
                    ..
                }
                | TypeBody::Opaque {
                    base: BaseType::Bytes,
                    refinement: r,
                    ..
                } => bytes_unbounded(
                    format!("`{}` (`Bytes`)", id.name),
                    &[r.as_ref(), refinement],
                ),
                TypeBody::Refined { .. } | TypeBody::Opaque { .. } => None,
                // #3806: a named collection is bounded by an upper bound, not by any predicate.
                // The type's own bound, or the one written on the field that holds it.
                TypeBody::RefinedCollection {
                    refinement: own, ..
                } => (!own.as_ref().is_some_and(has_upper_bound)
                    && !refinement.is_some_and(has_upper_bound))
                .then(|| {
                    Unbounded::none(format!("`{}`, a collection with no upper bound", id.name))
                }),
                TypeBody::Record(body) => body
                    .fields
                    .iter()
                    .find_map(|f| unbounded(&f.type_ref, f.refinement.as_ref(), types, seen)),
                TypeBody::Sum(body) => body
                    .variants
                    .iter()
                    .flat_map(|v| &v.payload)
                    .find_map(|f| unbounded(&f.type_ref, None, types, seen)),
            }
        }
        _ => None,
    }
}

/// #3806: whether `r` bounds a count (a collection's, or a `Bytes`'s octets) from above: a
/// `MaxLength` or a `Length`. A lower bound alone
/// (`NonEmpty`, `MinLength(1)`) does not.
fn has_upper_bound(r: &Refinement) -> bool {
    r.predicates
        .iter()
        .any(|p| matches!(p.kind, PredKind::MaxLength(_) | PredKind::Length(_)))
}

/// A value as small as a scalar: a base type other than `Bytes`, a refined or opaque type over
/// one, a sum whose variants carry no payload (an enum), or an `Option` of any of these.
fn is_scalar(t: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    match t {
        TypeRef::Base(b, _) => *b != BaseType::Bytes,
        TypeRef::Option(inner, _) => is_scalar(inner, types),
        TypeRef::Named(id) => types.get(&id.name).is_some_and(|d| match &d.body {
            TypeBody::Refined { base, .. } | TypeBody::Opaque { base, .. } => {
                *base != BaseType::Bytes
            }
            TypeBody::Sum(body) => body.variants.iter().all(|v| v.payload.is_empty()),
            TypeBody::Record(_) | TypeBody::RefinedCollection { .. } => false,
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::testkit::analyse;

    /// How many `bynk.event.unbounded_payload` warnings a context holding `body` draws.
    fn warnings(body: &str) -> usize {
        let source = format!(
            "context t.e\n\ntype Line = {{ sku: String }}\n\ntype Status = enum {{ Open, Closed }}\n\n{body}\n"
        );
        analyse(&[("t/e.bynk", &source)])
            .categories()
            .into_iter()
            .filter(|c| *c == "bynk.event.unbounded_payload")
            .count()
    }

    #[test]
    fn scalars_strings_enums_and_options_of_scalars_do_not_warn() {
        // §8.1: such a payload would warn on nearly every event.
        assert_eq!(
            warnings("event E = { a: String, b: Int, c: Status, d: Option[Int] }"),
            0
        );
        assert_eq!(
            warnings(
                "event E = { a: List[String], b: Map[String, Int], c: Set[Int], d: List[Status], e: List[Option[Int]] }"
            ),
            0
        );
    }

    #[test]
    fn a_field_bound_on_a_named_collection_counts_with_the_types_own() {
        // The type has only a lower bound; the field holding it adds the upper one.
        assert_eq!(
            warnings(
                "type Lines = List[Line] where NonEmpty\nevent E = { lines: Lines where MaxLength(10) }"
            ),
            0
        );
        assert_eq!(
            warnings("type Lines = List[Line] where NonEmpty\nevent E = { lines: Lines }"),
            1
        );
        // And the other way round: the type bounds it, the field adds a lower bound.
        assert_eq!(
            warnings(
                "type Lines = List[Line] where MaxLength(10)\nevent E = { lines: Lines where MinLength(1) }"
            ),
            0
        );
    }

    #[test]
    fn only_an_upper_bound_bounds_a_collection() {
        // #3806: a lower bound says nothing about how large a collection can grow.
        for refinement in ["NonEmpty", "MinLength(1)", "NonEmpty && MinLength(3)"] {
            assert_eq!(
                warnings(&format!(
                    "event E = {{ lines: List[Line] where {refinement} }}"
                )),
                1,
                "{refinement}"
            );
            assert_eq!(
                warnings(&format!(
                    "type Lines = List[Line] where {refinement}\nevent E = {{ lines: Lines }}"
                )),
                1,
                "{refinement}"
            );
        }
        for refinement in [
            "MaxLength(10)",
            "Length(4)",
            "MinLength(1) && MaxLength(10)",
        ] {
            assert_eq!(
                warnings(&format!(
                    "event E = {{ lines: List[Line] where {refinement} }}"
                )),
                0,
                "{refinement}"
            );
            assert_eq!(
                warnings(&format!(
                    "type Lines = List[Line] where {refinement}\nevent E = {{ lines: Lines }}"
                )),
                0,
                "{refinement}"
            );
        }
    }

    #[test]
    fn a_refinement_on_a_collection_bounds_it() {
        assert_eq!(
            warnings("event E = { lines: List[Line] where MaxLength(10) }"),
            0
        );
        assert_eq!(warnings("event E = { lines: List[Line] }"), 1);
    }

    #[test]
    fn bytes_and_collections_of_records_warn_however_they_are_reached() {
        assert_eq!(warnings("event E = { data: Bytes }"), 1);
        // #3806, slice 5: only an upper bound on the octets bounds a `Bytes`.
        assert_eq!(
            warnings("event E = { data: Bytes where MaxLength(1024) }"),
            0
        );
        assert_eq!(warnings("event E = { data: Bytes where Length(16) }"), 0);
        // The bound is a size, so it must also fit one queue message once base64-encoded: 95250 octets
        // are 127000 characters, the budget, and one more is over it.
        assert_eq!(
            warnings("event E = { data: Bytes where MaxLength(95250) }"),
            0
        );
        assert_eq!(
            warnings("event E = { data: Bytes where MaxLength(95251) }"),
            1
        );
        assert_eq!(warnings("event E = { data: Bytes where Length(95251) }"), 1);
        assert_eq!(
            warnings("event E = { data: Bytes where MaxLength(1048576) }"),
            1
        );
        assert_eq!(
            warnings("type Avatar = Bytes where MaxLength(1048576)\n\nevent E = { pic: Avatar }"),
            1
        );
        // The least upper bound counts, whether it is written on the type or on the field.
        assert_eq!(
            warnings(
                "type Avatar = Bytes where MaxLength(1048576)\n\nevent E = { pic: Avatar where MaxLength(1024) }"
            ),
            0
        );
        assert_eq!(
            warnings("event E = { data: Bytes where MaxLength(1048576) && MaxLength(64) }"),
            0
        );
        // The largest bound an `Int` literal can write is still just a number too large to fit.
        assert_eq!(
            warnings("event E = { data: Bytes where MaxLength(9007199254740991) }"),
            1
        );
        assert_eq!(warnings("event E = { data: Bytes where MinLength(1) }"), 1);
        assert_eq!(warnings("event E = { data: Bytes where NonEmpty }"), 1);
        assert_eq!(
            warnings("type Blob = Bytes where MaxLength(1024)\n\nevent E = { blob: Blob }"),
            0
        );
        assert_eq!(
            warnings("type Blob = Bytes where MinLength(1)\n\nevent E = { blob: Blob }"),
            1
        );
        assert_eq!(
            warnings("type Blob = Bytes\n\nevent E = { blob: Blob where MaxLength(1024) }"),
            0
        );
        assert_eq!(warnings("event E = { data: Option[Bytes] }"), 1);
        assert_eq!(warnings("type Blob = Bytes\n\nevent E = { blob: Blob }"), 1);
        assert_eq!(
            warnings("type A = { name: String, body: Bytes }\n\nevent E = { a: A }"),
            1
        );
        assert_eq!(
            warnings(
                "type C =\n  | Text(body: String)\n  | Binary(data: Bytes)\n\nevent E = { c: C }"
            ),
            1
        );
        assert_eq!(warnings("event E = { m: Map[String, Line] }"), 1);
    }

    #[test]
    fn a_recursive_type_is_followed_once_and_warns_once() {
        assert_eq!(
            warnings(
                "type Node = { label: String, children: List[Node] }\n\nevent E = { root: Node }"
            ),
            1
        );
        // A recursion through scalars only stays silent.
        assert_eq!(
            warnings(
                "type Chain = { label: String, next: Option[Chain] }\n\nevent E = { root: Chain }"
            ),
            0
        );
    }

    #[test]
    fn each_event_warns_at_most_once() {
        assert_eq!(
            warnings("event E = { a: Bytes, b: Bytes, c: List[Line] }"),
            1
        );
    }
}
