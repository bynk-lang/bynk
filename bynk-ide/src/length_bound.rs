//! #3806, slice 6: a record field's inline length bound on its hover.
//!
//! `lines: List[Line] where MaxLength(100)` and `blob: Bytes where MaxLength(65536)` carry a bound the
//! field's Bynk type does not show, so the hover of such a field gains one more section: each predicate
//! in words, over the unit it counts (`elements` for a `List` or `Set`, `entries` for a `Map`, `octets`
//! for a `Bytes`). A field with no bound, and one whose bound is a scalar's, gains nothing: those hovers
//! are as they were.
//!
//! The field's type is resolved in the type table of the contexts the project checked (the table the
//! wire peek reads), so a named collection or a named `Bytes` type declared in another file of the
//! context counts the same as one written in place.

use std::collections::HashMap;
use std::sync::Arc;

use bynk_syntax::ast::{BaseType, CommonsItem, PredKind, SourceUnit, TypeBody, TypeDecl, TypeRef};

use crate::ContextBoundaryInfo;

/// A length predicate in words, over the `unit` it counts; `None` for a predicate that is no length
/// predicate. The one wording the field hover and the refined-type hover share.
pub fn describe_length_predicate(kind: &PredKind, unit: &str) -> Option<String> {
    // `1 element`, `2 elements`.
    let counted = |n: i64| {
        if n == 1 {
            let one = unit
                .strip_suffix("ies")
                .map(|stem| format!("{stem}y"))
                .or_else(|| unit.strip_suffix('s').map(str::to_string))
                .unwrap_or_else(|| unit.to_string());
            format!("{n} {one}")
        } else {
            format!("{n} {unit}")
        }
    };
    Some(match kind {
        PredKind::NonEmpty => format!("at least {}", counted(1)),
        PredKind::MinLength(n) => format!("at least {}", counted(*n)),
        PredKind::MaxLength(n) => format!("at most {}", counted(*n)),
        PredKind::Length(n) => format!("exactly {}", counted(*n)),
        _ => return None,
    })
}

/// The predicate as it is written, for the length predicates.
fn source_of(kind: &PredKind) -> Option<String> {
    Some(match kind {
        PredKind::NonEmpty => "NonEmpty".to_string(),
        PredKind::MinLength(n) => format!("MinLength({n})"),
        PredKind::MaxLength(n) => format!("MaxLength({n})"),
        PredKind::Length(n) => format!("Length({n})"),
        _ => return None,
    })
}

/// What a field of type `t` counts under a length predicate: `Some` for a `List`, `Set`, `Map` or
/// `Bytes`, written or through a named type, and `None` for anything else.
fn unit_of(t: &TypeRef, types: &HashMap<String, Arc<TypeDecl>>) -> Option<&'static str> {
    match t {
        TypeRef::List(..) | TypeRef::Set(..) => Some("elements"),
        TypeRef::Map(..) => Some("entries"),
        TypeRef::Base(BaseType::Bytes, _) => Some("octets"),
        TypeRef::Named(id) => match &types.get(&id.name)?.body {
            TypeBody::RefinedCollection { shape, .. } => unit_of(shape, types),
            TypeBody::Refined {
                base: BaseType::Bytes,
                ..
            }
            | TypeBody::Opaque {
                base: BaseType::Bytes,
                ..
            } => Some("octets"),
            _ => None,
        },
        _ => None,
    }
}

/// The types declared in `source`, then the types of every checked context the file's own do not
/// name: a record in a commons is in no context's boundary table, and a named type may be declared
/// in another file of the context.
fn type_table(
    source: &str,
    infos: &HashMap<String, ContextBoundaryInfo>,
) -> HashMap<String, Arc<TypeDecl>> {
    let mut types: HashMap<String, Arc<TypeDecl>> = HashMap::new();
    if let Ok(tokens) = bynk_syntax::lexer::tokenize(source)
        && let Some(unit) = bynk_syntax::parser::parse_unit_with_recovery(&tokens, source).0
    {
        let items: &[CommonsItem] = match &unit {
            SourceUnit::Commons(c) => &c.items,
            SourceUnit::Context(c) => &c.items,
            SourceUnit::Adapter(a) => &a.items,
            SourceUnit::Suite(_) => &[],
        };
        for item in items {
            if let CommonsItem::Type(t) = item {
                types.insert(t.name.name.clone(), Arc::new(t.clone()));
            }
        }
    }
    // The file's own context first, so a named type declared in another file of it is that one; the
    // others in name order, so a name two contexts both declare resolves the same way every time.
    let own = crate::symbols::own_declaration_name(source).map(|(unit, _)| unit);
    let mut others: Vec<&String> = infos.keys().filter(|k| Some(*k) != own.as_ref()).collect();
    others.sort();
    for key in own.iter().chain(others.into_iter()) {
        let Some(info) = infos.get(key) else {
            continue;
        };
        for (name, decl) in &info.types {
            types.entry(name.clone()).or_insert_with(|| decl.clone());
        }
    }
    types
}

/// The section to append to the hover of the record field `type_name.field` declared in `source`,
/// or `None` when the field carries no length bound on a collection or a `Bytes`.
pub(crate) fn field_section(
    type_name: &str,
    field: &str,
    source: &str,
    infos: &HashMap<String, ContextBoundaryInfo>,
) -> Option<String> {
    let types = type_table(source, infos);
    let TypeBody::Record(record) = &types.get(type_name)?.body else {
        return None;
    };
    let f = record.fields.iter().find(|f| f.name.name == field)?;
    let refinement = f.refinement.as_ref()?;
    let unit = unit_of(&f.type_ref, &types)?;
    let lines: Vec<String> = bynk_syntax::ast::in_check_order(&refinement.predicates, |p| &p.kind)
        .into_iter()
        .filter_map(|p| {
            let words = describe_length_predicate(&p.kind, unit)?;
            Some(format!("- `{}` — {words}", source_of(&p.kind)?))
        })
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "\n\n---\n\n**Length bound** on this field, counted in {unit}:\n\n{}",
            lines.join("\n")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The type table the section resolves a named type in is the file's own, then its own context's,
    /// then the others' in name order: a name two contexts both declare never depends on a hash order.
    #[test]
    fn a_name_two_contexts_declare_resolves_in_the_files_own_first() {
        let decl = |src: &str| {
            let tokens = bynk_syntax::lexer::tokenize(src).unwrap();
            let unit = bynk_syntax::parser::parse_unit_with_recovery(&tokens, src)
                .0
                .unwrap();
            let SourceUnit::Commons(c) = unit else {
                panic!("a commons")
            };
            c.items
                .into_iter()
                .filter_map(|i| match i {
                    CommonsItem::Type(t) => Some((t.name.name.clone(), Arc::new(t))),
                    _ => None,
                })
                .collect::<HashMap<_, _>>()
        };
        let info = |src: &str| ContextBoundaryInfo {
            types: decl(src),
            ..Default::default()
        };
        // `Names` is a collection in `m.own` and a string in `a.first`, which sorts before it.
        let infos: HashMap<String, ContextBoundaryInfo> = [
            (
                "m.own".to_string(),
                info("commons x\n\ntype Names = List[String] where MaxLength(2)\n"),
            ),
            (
                "a.first".to_string(),
                info("commons x\n\ntype Names = String where MaxLength(2)\n"),
            ),
        ]
        .into();
        let source = "context m.own\n\ntype Order = { xs: Names where MaxLength(3) }\n";
        for _ in 0..20 {
            let section = field_section("Order", "xs", source, &infos).expect("the own one");
            assert!(section.contains("counted in elements"), "{section}");
        }
        // From a file of no checked context, the names sort: `a.first` declares a string, so no section.
        let elsewhere = "commons loose\n\ntype Order = { xs: Names where MaxLength(3) }\n";
        assert!(field_section("Order", "xs", elsewhere, &infos).is_none());
    }

    #[test]
    fn a_count_of_one_is_singular() {
        let say = |kind: PredKind, unit: &str| describe_length_predicate(&kind, unit).unwrap();
        assert_eq!(
            say(PredKind::MinLength(1), "elements"),
            "at least 1 element"
        );
        assert_eq!(say(PredKind::MaxLength(1), "entries"), "at most 1 entry");
        assert_eq!(say(PredKind::Length(1), "octets"), "exactly 1 octet");
        assert_eq!(say(PredKind::MaxLength(0), "octets"), "at most 0 octets");
        assert_eq!(say(PredKind::MaxLength(2), "entries"), "at most 2 entries");
        // `NonEmpty` is `MinLength(1)`: the same words.
        assert_eq!(say(PredKind::NonEmpty, "octets"), "at least 1 octet");
        assert_eq!(
            say(PredKind::NonEmpty, "elements"),
            say(PredKind::MinLength(1), "elements")
        );
        assert_eq!(
            describe_length_predicate(&PredKind::Positive, "octets"),
            None
        );
    }
}
