//! Project-wide declared-type model for tooling.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use bynk_syntax::ast::{CommonsItem, SourceUnit, StoreKind, TypeBody, TypeRef};
use bynk_syntax::span::Span;

use crate::ContextBoundaryInfo;
use bynk_check::analysis::{ContractDiff, UnitTypeInfo};

#[derive(Debug, Clone)]
pub struct Located {
    pub file: PathBuf,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypeField {
    pub name: String,
    pub type_text: String,
    pub default: bool,
}

#[derive(Debug, Clone)]
pub struct TypeVariant {
    pub name: String,
    pub fields: Vec<TypeField>,
}

#[derive(Debug, Clone)]
pub struct RefinedInfo {
    pub base: String,
    pub predicates: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TypeBoundary {
    pub wire: bool,
    pub locked: Option<&'static str>,
    pub store: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct DeclaredType {
    pub id: String,
    pub unit: String,
    pub name: String,
    pub kind: &'static str,
    pub fields: Vec<TypeField>,
    pub variants: Vec<TypeVariant>,
    pub refines: Option<RefinedInfo>,
    pub references: Vec<String>,
    pub boundary: TypeBoundary,
    pub doc: Option<String>,
    pub loc: Located,
    pub extent: Located,
}

#[derive(Debug, Clone, Default)]
pub struct TypeModel {
    pub types: Vec<DeclaredType>,
    pub units: Vec<String>,
}

fn base_name(base: bynk_syntax::ast::BaseType) -> &'static str {
    base.name()
}

fn collect_type_refs(t: &TypeRef, out: &mut Vec<String>) {
    match t {
        TypeRef::Named(id) => out.push(id.name.clone()),
        TypeRef::App { name, args, .. } => {
            out.push(name.name.clone());
            for arg in args {
                collect_type_refs(arg, out);
            }
        }
        TypeRef::Result(a, b, _) => {
            collect_type_refs(a, out);
            collect_type_refs(b, out);
        }
        TypeRef::Option(t, _)
        | TypeRef::Effect(t, _)
        | TypeRef::List(t, _)
        | TypeRef::Set(t, _)
        | TypeRef::Query(t, _)
        | TypeRef::Stream(t, _)
        | TypeRef::Connection(t, _)
        | TypeRef::History(t, _)
        | TypeRef::HttpResult(t, None, _) => {
            collect_type_refs(t, out);
        }
        TypeRef::HttpResult(t, Some(e), _) => {
            collect_type_refs(t, out);
            collect_type_refs(e, out);
        }
        TypeRef::Map(k, v, _) => {
            collect_type_refs(k, out);
            collect_type_refs(v, out);
        }
        TypeRef::Fn(params, ret, _) => {
            for param in params {
                collect_type_refs(param, out);
            }
            collect_type_refs(ret, out);
        }
        _ => {}
    }
}

fn rendered_refs(t: &TypeRef) -> Vec<String> {
    let mut refs = Vec::new();
    collect_type_refs(t, &mut refs);
    refs
}

fn qualify(owner: &str, name: &str, type_info: &HashMap<String, UnitTypeInfo>) -> String {
    if type_info
        .get(owner)
        .is_some_and(|info| info.types.contains_key(name))
    {
        return format!("{owner}.{name}");
    }
    let mut matches = Vec::new();
    for (unit, info) in type_info {
        if info.types.contains_key(name) {
            matches.push(format!("{unit}.{name}"));
        }
    }
    if matches.len() == 1 {
        matches.remove(0)
    } else {
        name.to_string()
    }
}

fn first_doc(doc: Option<&bynk_syntax::ast::Doc>) -> Option<String> {
    let text = doc?.as_str().trim();
    text.lines()
        .find(|line| !line.trim().is_empty())
        .map(str::trim)
        .map(str::to_string)
        .or_else(|| (!text.is_empty()).then(|| text.to_string()))
}

fn declaration_location(
    unit: &str,
    unit_sources: &HashMap<String, Vec<PathBuf>>,
    snapshots: &HashMap<PathBuf, String>,
    name: &str,
) -> Option<(Located, Located)> {
    for file in unit_sources.get(unit)?.iter() {
        let (snapshot_file, text) = if let Some(text) = snapshots.get(file) {
            (file.clone(), text)
        } else {
            // A file of the unit with no snapshot is skipped, not the whole unit: the type may
            // be declared in another file of it.
            let Some((snapshot, text)) = snapshots.iter().find(|(snapshot, _)| {
                snapshot.ends_with(file) || file.ends_with(snapshot.as_path())
            }) else {
                continue;
            };
            (snapshot.clone(), text)
        };
        let Ok(tokens) = bynk_syntax::lexer::tokenize(text) else {
            continue;
        };
        let (parsed, _) = bynk_syntax::parser::parse_unit_with_recovery(&tokens, text);
        let items: Vec<CommonsItem> = match parsed {
            Some(SourceUnit::Commons(c)) => c.items,
            Some(SourceUnit::Context(c)) => c.items,
            Some(SourceUnit::Adapter(a)) => a.items,
            _ => continue,
        };
        for item in items {
            if let CommonsItem::Type(decl) = &item
                && decl.name.name == name
            {
                return Some((
                    Located {
                        file: snapshot_file.clone(),
                        span: decl.name.span,
                    },
                    Located {
                        file: snapshot_file.clone(),
                        span: decl.span,
                    },
                ));
            }
            if let CommonsItem::Event(event) = &item
                && event.name.name == name
            {
                return Some((
                    Located {
                        file: snapshot_file.clone(),
                        span: event.name.span,
                    },
                    Located {
                        file: snapshot_file.clone(),
                        span: event.span,
                    },
                ));
            }
        }
    }
    None
}

fn type_ref_text(t: &TypeRef) -> String {
    crate::symbols::type_ref_str(t)
}

fn predicate_strings(refinement: &bynk_syntax::ast::Refinement) -> Vec<String> {
    vec![bynk_fmt::refinement_to_string(refinement)]
}

fn fields_from_record(record: &bynk_syntax::ast::RecordBody) -> Vec<TypeField> {
    record
        .fields
        .iter()
        .map(|field| TypeField {
            name: field.name.name.clone(),
            type_text: type_ref_text(&field.type_ref),
            default: field.init.is_some(),
        })
        .collect()
}

fn wire_names(
    unit_type_info: &HashMap<String, UnitTypeInfo>,
    boundary_info: &HashMap<String, ContextBoundaryInfo>,
) -> HashSet<String> {
    let mut wire = HashSet::new();
    for (unit, info) in boundary_info {
        for name in info.types.keys() {
            let id = if unit_type_info
                .get(unit)
                .is_some_and(|own| own.types.contains_key(name))
            {
                format!("{unit}.{name}")
            } else {
                qualify(unit, name, unit_type_info)
            };
            wire.insert(id);
        }
        for service in info.services.values() {
            for handler in &service.handlers {
                for param in &handler.params {
                    for name in rendered_refs(&param.type_ref) {
                        wire.insert(qualify(unit, &name, unit_type_info));
                    }
                }
                for name in rendered_refs(&handler.return_type) {
                    wire.insert(qualify(unit, &name, unit_type_info));
                }
            }
        }
    }
    wire
}

fn store_names(unit_type_info: &HashMap<String, UnitTypeInfo>) -> HashMap<String, Vec<String>> {
    let mut stores: HashMap<String, Vec<String>> = HashMap::new();
    for (unit, info) in unit_type_info {
        for agent in info.agents.values() {
            for field in &agent.store_fields {
                for name in store_kind_refs(&field.kind) {
                    let id = qualify(unit, &name, unit_type_info);
                    stores
                        .entry(id)
                        .or_default()
                        .push(format!("{unit}.{}.{}", agent.name.name, field.name.name));
                }
            }
        }
    }
    stores
}

fn store_kind_refs(kind: &StoreKind) -> Vec<String> {
    let mut refs = Vec::new();
    for arg in &kind.args {
        for name in rendered_refs(arg) {
            refs.push(name);
        }
    }
    refs
}

/// Build the project-wide IDE type model from retained checker tables.
pub fn type_model(
    unit_sources: &HashMap<String, Vec<PathBuf>>,
    snapshots: &HashMap<PathBuf, String>,
    type_info: &HashMap<String, UnitTypeInfo>,
    boundary_info: &HashMap<String, ContextBoundaryInfo>,
    contract_diff: &ContractDiff,
) -> TypeModel {
    let mut units: Vec<String> = type_info.keys().cloned().collect();
    units.sort();
    let wire = wire_names(type_info, boundary_info);
    let stores = store_names(type_info);

    let mut types = Vec::new();
    for unit in &units {
        let info = &type_info[unit];
        let mut names: Vec<String> = info.types.keys().cloned().collect();
        names.sort();
        for name in names {
            let Some(decl) = info.types.get(&name) else {
                continue;
            };
            let id = format!("{unit}.{name}");
            let Some((loc, extent)) = declaration_location(unit, unit_sources, snapshots, &name)
            else {
                continue;
            };

            let (kind, fields, variants, refines) = match &decl.body {
                TypeBody::Refined {
                    base, refinement, ..
                } => {
                    if let Some(refinement) = refinement {
                        (
                            "refined",
                            Vec::new(),
                            Vec::new(),
                            Some(RefinedInfo {
                                base: base_name(*base).to_string(),
                                predicates: predicate_strings(refinement),
                            }),
                        )
                    } else {
                        (
                            "alias",
                            Vec::new(),
                            Vec::new(),
                            Some(RefinedInfo {
                                base: base_name(*base).to_string(),
                                predicates: Vec::new(),
                            }),
                        )
                    }
                }
                TypeBody::Record(record) => {
                    ("record", fields_from_record(record), Vec::new(), None)
                }
                TypeBody::Sum(sum) => (
                    "sum",
                    Vec::new(),
                    sum.variants
                        .iter()
                        .map(|variant| TypeVariant {
                            name: variant.name.name.clone(),
                            fields: variant
                                .payload
                                .iter()
                                .map(|field| TypeField {
                                    name: field.name.name.clone(),
                                    type_text: type_ref_text(&field.type_ref),
                                    default: false,
                                })
                                .collect(),
                        })
                        .collect(),
                    None,
                ),
                TypeBody::Opaque {
                    base, refinement, ..
                } => (
                    "opaque",
                    Vec::new(),
                    Vec::new(),
                    Some(RefinedInfo {
                        base: base_name(*base).to_string(),
                        predicates: refinement
                            .as_ref()
                            .map(predicate_strings)
                            .unwrap_or_default(),
                    }),
                ),
            };

            let mut references = Vec::new();
            match &decl.body {
                TypeBody::Record(record) => {
                    for field in &record.fields {
                        for name in rendered_refs(&field.type_ref) {
                            references.push(qualify(unit, &name, type_info));
                        }
                    }
                }
                TypeBody::Sum(sum) => {
                    for variant in &sum.variants {
                        for field in &variant.payload {
                            for name in rendered_refs(&field.type_ref) {
                                references.push(qualify(unit, &name, type_info));
                            }
                        }
                    }
                }
                _ => {}
            }
            references.sort();
            references.dedup();

            let locked = if contract_diff.locked_events.contains(&id) {
                Some("event")
            } else if stores.get(&id).is_some_and(|paths| {
                paths.iter().any(|path| {
                    path.rsplit_once('.')
                        .and_then(|(prefix, _)| {
                            contract_diff.locked_agents.contains(prefix).then_some(true)
                        })
                        .unwrap_or(false)
                })
            }) {
                Some("agent")
            } else {
                None
            };

            types.push(DeclaredType {
                id: id.clone(),
                unit: unit.clone(),
                name,
                kind,
                fields,
                variants,
                refines,
                references,
                boundary: TypeBoundary {
                    wire: wire.contains(&id) || info.events.contains_key(&decl.name.name),
                    locked,
                    store: stores.get(&id).cloned().unwrap_or_default(),
                },
                doc: first_doc(decl.documentation.as_ref()),
                loc,
                extent,
            });
        }
    }
    types.sort_by(|a, b| a.id.cmp(&b.id));
    TypeModel { types, units }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of a unit with no snapshot is skipped: a type declared in another file of the unit is
    /// still located (it was dropped from the model when the lookup returned at the first gap).
    #[test]
    fn a_unit_file_without_a_snapshot_does_not_hide_a_type_of_its_other_files() {
        let (gap, real) = (PathBuf::from("gap.bynk"), PathBuf::from("real.bynk"));
        let text = "commons shop.catalog\n\ntype Line = { sku: String }\n";
        let sources = HashMap::from([("shop.catalog".to_string(), vec![gap, real.clone()])]);
        let snapshots = HashMap::from([(real.clone(), text.to_string())]);
        let (loc, extent) = declaration_location("shop.catalog", &sources, &snapshots, "Line")
            .expect("the type is declared in real.bynk");
        assert_eq!(loc.file, real);
        assert_eq!(extent.file, real);
    }
}
