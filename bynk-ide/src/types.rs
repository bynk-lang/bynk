//! Project-wide declared-type model for tooling.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use bynk_syntax::ast::{CommonsItem, SourceUnit, TypeBody, TypeRef};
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
    pub event: bool,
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

/// The id of the type `name` means where `unit` writes it, or `None` for one of the declaration's
/// own type parameters. Resolved through the checker's own scope for the unit (`UnitTypeInfo::scope`:
/// its types and what `uses` and `consumes` bring in, under the alias or rename they are read by),
/// then the unit's own table; a name the project does not declare (a built-in or a package type)
/// stays as written.
pub(crate) fn resolve(
    unit: &str,
    name: &str,
    params: &[String],
    type_info: &HashMap<String, UnitTypeInfo>,
) -> Option<String> {
    if params.iter().any(|p| p == name) {
        return None;
    }
    let info = type_info.get(unit);
    if let Some(id) = info.and_then(|i| i.scope.get(name)) {
        return Some(id.clone());
    }
    if info.is_some_and(|i| i.types.contains_key(name)) {
        return Some(format!("{unit}.{name}"));
    }
    Some(name.to_string())
}

fn first_doc(doc: Option<&bynk_syntax::ast::Doc>) -> Option<String> {
    let text = doc?.as_str().trim();
    text.lines()
        .find(|line| !line.trim().is_empty())
        .map(str::trim)
        .map(str::to_string)
        .or_else(|| (!text.is_empty()).then(|| text.to_string()))
}

/// Where each type and event of `unit` is declared, by name: the name's span and the whole
/// declaration's. Each file of the unit is parsed once, however many types it declares.
fn unit_declarations(
    unit: &str,
    unit_sources: &HashMap<String, Vec<PathBuf>>,
    snapshots: &HashMap<PathBuf, String>,
) -> HashMap<String, (Located, Located)> {
    let mut found = HashMap::new();
    for file in unit_sources.get(unit).into_iter().flatten() {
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
        let located = |name: Span, extent: Span| {
            (
                Located {
                    file: snapshot_file.clone(),
                    span: name,
                },
                Located {
                    file: snapshot_file.clone(),
                    span: extent,
                },
            )
        };
        for item in &items {
            match item {
                CommonsItem::Type(decl) => {
                    found
                        .entry(decl.name.name.clone())
                        .or_insert_with(|| located(decl.name.span, decl.span));
                }
                CommonsItem::Event(event) => {
                    found
                        .entry(event.name.name.clone())
                        .or_insert_with(|| located(event.name.span, event.span));
                }
                _ => {}
            }
        }
    }
    found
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

/// The ids a closure over `graph` reaches from `roots`, the roots included.
fn closure(roots: &[String], graph: &HashMap<String, Vec<String>>) -> HashSet<String> {
    let mut seen = HashSet::new();
    let mut stack: Vec<String> = roots.to_vec();
    while let Some(id) = stack.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        if let Some(next) = graph.get(&id) {
            stack.extend(next.iter().cloned());
        }
    }
    seen
}

/// The ids of the types a context's service handlers and events put on the wire: the roots of
/// `bynk/wireContract`'s own walk (`bynk_check::wire::collect_boundary_types`, over the context's
/// own table) plus each event the context declares, an event being a queue message.
fn wire_roots(
    type_info: &HashMap<String, UnitTypeInfo>,
    boundary_info: &HashMap<String, ContextBoundaryInfo>,
) -> Vec<String> {
    let mut roots = Vec::new();
    for (unit, info) in boundary_info {
        let own = type_info.get(unit);
        let events: Vec<TypeRef> = own
            .map(|o| o.events.keys())
            .into_iter()
            .flatten()
            .map(|name| {
                TypeRef::Named(bynk_syntax::ast::Ident {
                    name: name.clone(),
                    span: Span::new(0, 0),
                })
            })
            .collect();
        let names = bynk_check::wire::collect_boundary_types(
            &info.types,
            &info.services,
            &HashMap::new(),
            &events,
        );
        roots.extend(
            names
                .iter()
                .filter_map(|name| resolve(unit, name, &[], type_info)),
        );
    }
    roots
}

/// The ids a unit's agents store, by agent and field: each store field's element types, resolved
/// in the declaring unit.
fn store_roots(type_info: &HashMap<String, UnitTypeInfo>) -> Vec<(String, String, Vec<String>)> {
    let mut out = Vec::new();
    for (unit, info) in type_info {
        for agent in info.agents.values() {
            for field in &agent.store_fields {
                let ids = field
                    .kind
                    .args
                    .iter()
                    .flat_map(rendered_refs)
                    .filter_map(|name| resolve(unit, &name, &[], type_info))
                    .collect();
                out.push((
                    format!("{unit}.{}", agent.name.name),
                    format!("{unit}.{}.{}", agent.name.name, field.name.name),
                    ids,
                ));
            }
        }
    }
    out
}

/// Where each type stands at the boundary, each flag computed over the types reached from its
/// roots, so a type nested in a wire-reached, locked or stored type has it too (`Line` inside a
/// wire `Order` is `wire`). `wire`: reached from a service handler or an event. `locked`: reached
/// from a locked event (`"event"`) or a locked agent's store (`"agent"`); a type reached both
/// ways reports `"event"`, the stronger, as an event's lock also pins what it carries over the
/// wire. `store`: the agent store fields it is reached from.
fn set_boundaries(
    types: &mut [DeclaredType],
    type_info: &HashMap<String, UnitTypeInfo>,
    boundary_info: &HashMap<String, ContextBoundaryInfo>,
    contract_diff: &ContractDiff,
) {
    let graph: HashMap<String, Vec<String>> = types
        .iter()
        .map(|ty| (ty.id.clone(), ty.references.clone()))
        .collect();
    let wire = closure(&wire_roots(type_info, boundary_info), &graph);
    let event_roots: Vec<String> = contract_diff.locked_events.iter().cloned().collect();
    let locked_events = closure(&event_roots, &graph);
    let mut locked_agents = HashSet::new();
    let mut stores: HashMap<String, Vec<String>> = HashMap::new();
    for (agent, field, roots) in store_roots(type_info) {
        let reached = closure(&roots, &graph);
        if contract_diff.locked_agents.contains(&agent) {
            locked_agents.extend(reached.iter().cloned());
        }
        for id in reached {
            stores.entry(id).or_default().push(field.clone());
        }
    }
    for ty in types {
        ty.boundary = TypeBoundary {
            wire: wire.contains(&ty.id),
            locked: if locked_events.contains(&ty.id) {
                Some("event")
            } else if locked_agents.contains(&ty.id) {
                Some("agent")
            } else {
                None
            },
            store: stores
                .remove(&ty.id)
                .map(|mut fields| {
                    fields.sort();
                    fields.dedup();
                    fields
                })
                .unwrap_or_default(),
        };
    }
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

    let mut types = Vec::new();
    for unit in &units {
        let info = &type_info[unit];
        let declarations = unit_declarations(unit, unit_sources, snapshots);
        let mut names: Vec<String> = info.types.keys().cloned().collect();
        names.sort();
        for name in names {
            let Some(decl) = info.types.get(&name) else {
                continue;
            };
            let id = format!("{unit}.{name}");
            let event = info.events.contains_key(&name);
            let Some((loc, extent)) = declarations.get(&name).cloned() else {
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
                // #3806: a refined collection shows its collection as the base.
                TypeBody::RefinedCollection {
                    shape, refinement, ..
                } => (
                    "refined",
                    Vec::new(),
                    Vec::new(),
                    Some(RefinedInfo {
                        base: type_ref_text(shape),
                        predicates: refinement
                            .as_ref()
                            .map(predicate_strings)
                            .unwrap_or_default(),
                    }),
                ),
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

            let params: Vec<String> = decl
                .type_params
                .iter()
                .map(|param| param.name.name.clone())
                .collect();
            let mut references = Vec::new();
            let mut note = |t: &TypeRef| {
                for name in rendered_refs(t) {
                    references.extend(resolve(unit, &name, &params, type_info));
                }
            };
            match &decl.body {
                TypeBody::Record(record) => {
                    for field in &record.fields {
                        note(&field.type_ref);
                    }
                }
                TypeBody::Sum(sum) => {
                    for variant in &sum.variants {
                        for field in &variant.payload {
                            note(&field.type_ref);
                        }
                    }
                }
                _ => {}
            }
            references.sort();
            references.dedup();

            types.push(DeclaredType {
                id: id.clone(),
                unit: unit.clone(),
                name,
                kind,
                event,
                fields,
                variants,
                refines,
                references,
                boundary: TypeBoundary {
                    wire: false,
                    locked: None,
                    store: Vec::new(),
                },
                doc: first_doc(decl.documentation.as_ref()),
                loc,
                extent,
            });
        }
    }
    types.sort_by(|a, b| a.id.cmp(&b.id));
    set_boundaries(&mut types, type_info, boundary_info, contract_diff);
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
        let (loc, extent) = unit_declarations("shop.catalog", &sources, &snapshots)
            .remove("Line")
            .expect("the type is declared in real.bynk");
        assert_eq!(loc.file, real);
        assert_eq!(extent.file, real);
    }
}
