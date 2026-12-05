//! Project-wide declared-type model for tooling.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use bynk_syntax::ast::{CommonsItem, SourceUnit, TypeBody, TypeDecl, TypeRef};
use bynk_syntax::span::Span;

use crate::ContextBoundaryInfo;
use bynk_check::analysis::{ContractDiff, UnitOrigin, UnitTypeInfo};
use bynk_project::UnitKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub file: PathBuf,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeTarget {
    pub id: String,
    pub multiplicity: &'static str,
    pub arg_of: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeParamInfo {
    pub name: String,
    pub bounds: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExternalRef {
    pub name: String,
    pub package: Option<String>,
    pub unit: Option<String>,
    pub unresolved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmittedType {
    pub id: String,
    pub reason: &'static str,
}

#[derive(Debug, Clone)]
pub struct TypeField {
    pub name: String,
    pub type_text: String,
    pub default: bool,
    pub loc: Span,
    pub targets: Vec<TypeTarget>,
    pub predicates: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TypeVariant {
    pub name: String,
    pub loc: Span,
    pub fields: Vec<TypeField>,
}

#[derive(Debug, Clone)]
pub struct RefinedInfo {
    pub base: String,
    pub predicates: Vec<String>,
    pub targets: Vec<TypeTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireRoot {
    Handler {
        context: String,
        service: String,
        handler: String,
        loc: Option<Located>,
    },
    Event {
        event: String,
    },
}

impl WireRoot {
    fn sort_key(&self) -> (u8, &str, &str, &str) {
        match self {
            WireRoot::Event { event } => (0, event.as_str(), "", ""),
            WireRoot::Handler {
                context,
                service,
                handler,
                ..
            } => (1, context.as_str(), service.as_str(), handler.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum LockedRoot {
    Event { id: String },
    Agent { id: String },
}

#[derive(Debug, Clone, Default)]
pub struct TypeBoundary {
    pub wire: bool,
    pub locked: Option<&'static str>,
    pub store: Vec<String>,
    pub wire_roots: Vec<WireRoot>,
    pub locked_by: Vec<LockedRoot>,
}

#[derive(Debug, Clone)]
pub struct DeclaredType {
    pub id: String,
    pub unit: String,
    pub name: String,
    pub kind: &'static str,
    pub event: bool,
    pub type_params: Vec<TypeParamInfo>,
    pub fields: Vec<TypeField>,
    pub variants: Vec<TypeVariant>,
    pub refines: Option<RefinedInfo>,
    pub references: Vec<String>,
    pub external: Vec<ExternalRef>,
    pub boundary: TypeBoundary,
    pub doc: Option<String>,
    pub loc: Located,
    pub extent: Located,
}

#[derive(Debug, Clone, Default)]
pub struct TypeModel {
    pub types: Vec<DeclaredType>,
    pub units: Vec<String>,
    pub unit_kinds: BTreeMap<String, &'static str>,
    pub omitted: Vec<OmittedType>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ResolvedRef {
    Project(String),
    External(ExternalRef),
}

fn base_name(base: bynk_syntax::ast::BaseType) -> &'static str {
    base.name()
}

fn unit_kind_str(kind: UnitKind) -> Option<&'static str> {
    match kind {
        UnitKind::Commons => Some("commons"),
        UnitKind::Context => Some("context"),
        UnitKind::Adapter => Some("adapter"),
        UnitKind::Test | UnitKind::Integration => None,
    }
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

fn classify_scoped_id(id: &str, type_info: &HashMap<String, UnitTypeInfo>) -> ResolvedRef {
    let Some((owner, own_name)) = id.rsplit_once('.') else {
        return ResolvedRef::Project(id.to_string());
    };
    let origin = type_info.get(owner).map(|i| &i.origin);
    match origin {
        Some(UnitOrigin::Package(pkg)) => {
            let pkg_unit = bynk_project::split_canonical(owner)
                .map(|(_, u)| u.to_string())
                .unwrap_or_else(|| owner.to_string());
            ResolvedRef::External(ExternalRef {
                name: own_name.to_string(),
                package: Some(pkg.clone()),
                unit: Some(pkg_unit),
                unresolved: false,
            })
        }
        Some(UnitOrigin::Std) => ResolvedRef::External(ExternalRef {
            name: own_name.to_string(),
            package: Some("bynk".to_string()),
            unit: Some(owner.to_string()),
            unresolved: false,
        }),
        Some(UnitOrigin::Project) => ResolvedRef::Project(id.to_string()),
        None => match bynk_project::split_canonical(owner) {
            Some((pkg, pkg_unit)) => ResolvedRef::External(ExternalRef {
                name: own_name.to_string(),
                package: Some(pkg.name()),
                unit: Some(pkg_unit.to_string()),
                unresolved: false,
            }),
            None => ResolvedRef::Project(id.to_string()),
        },
    }
}

fn resolve_ref(
    unit: &str,
    name: &str,
    params: &[String],
    type_info: &HashMap<String, UnitTypeInfo>,
) -> Option<ResolvedRef> {
    if params.iter().any(|p| p == name) {
        return None;
    }
    let info = type_info.get(unit);
    if let Some(id) = info.and_then(|i| i.scope.get(name)) {
        return Some(classify_scoped_id(id, type_info));
    }
    if info.is_some_and(|i| i.types.contains_key(name)) {
        return Some(classify_scoped_id(&format!("{unit}.{name}"), type_info));
    }
    Some(ResolvedRef::External(ExternalRef {
        name: name.to_string(),
        package: None,
        unit: None,
        unresolved: true,
    }))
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

fn push_unique_target(out: &mut Vec<TypeTarget>, target: TypeTarget) {
    if !out.contains(&target) {
        out.push(target);
    }
}

fn collect_targets_inner(
    t: &TypeRef,
    unit: &str,
    params: &[String],
    type_info: &HashMap<String, UnitTypeInfo>,
    multiplicity: &'static str,
    arg_of: Option<&str>,
    out: &mut Vec<TypeTarget>,
) {
    match t {
        TypeRef::Named(id) => {
            if let Some(ResolvedRef::Project(resolved)) =
                resolve_ref(unit, &id.name, params, type_info)
            {
                push_unique_target(
                    out,
                    TypeTarget {
                        id: resolved,
                        multiplicity,
                        arg_of: arg_of.map(str::to_string),
                    },
                );
            }
        }
        TypeRef::App { name, args, .. } => {
            let app_id = match resolve_ref(unit, &name.name, params, type_info) {
                Some(ResolvedRef::Project(resolved)) => {
                    push_unique_target(
                        out,
                        TypeTarget {
                            id: resolved.clone(),
                            multiplicity,
                            arg_of: arg_of.map(str::to_string),
                        },
                    );
                    Some(resolved)
                }
                _ => None,
            };
            for arg in args {
                collect_targets_inner(arg, unit, params, type_info, "one", app_id.as_deref(), out);
            }
        }
        TypeRef::Option(inner, _) => {
            let next = if multiplicity == "one" {
                "option"
            } else {
                multiplicity
            };
            collect_targets_inner(inner, unit, params, type_info, next, arg_of, out);
        }
        TypeRef::List(inner, _) => {
            let next = if matches!(multiplicity, "one" | "option") {
                "many"
            } else {
                multiplicity
            };
            collect_targets_inner(inner, unit, params, type_info, next, arg_of, out);
        }
        TypeRef::Set(inner, _) => {
            let next = if matches!(multiplicity, "one" | "option") {
                "set"
            } else {
                multiplicity
            };
            collect_targets_inner(inner, unit, params, type_info, next, arg_of, out);
        }
        TypeRef::Map(k, v, _) => {
            let k_mult = if matches!(multiplicity, "one" | "option") {
                "mapKey"
            } else {
                multiplicity
            };
            let v_mult = if matches!(multiplicity, "one" | "option") {
                "mapValue"
            } else {
                multiplicity
            };
            collect_targets_inner(k, unit, params, type_info, k_mult, arg_of, out);
            collect_targets_inner(v, unit, params, type_info, v_mult, arg_of, out);
        }
        TypeRef::Result(a, b, _) => {
            collect_targets_inner(a, unit, params, type_info, multiplicity, arg_of, out);
            collect_targets_inner(b, unit, params, type_info, multiplicity, arg_of, out);
        }
        TypeRef::Effect(t, _)
        | TypeRef::Query(t, _)
        | TypeRef::Stream(t, _)
        | TypeRef::Connection(t, _)
        | TypeRef::History(t, _)
        | TypeRef::HttpResult(t, None, _) => {
            collect_targets_inner(t, unit, params, type_info, multiplicity, arg_of, out);
        }
        TypeRef::HttpResult(t, Some(e), _) => {
            collect_targets_inner(t, unit, params, type_info, multiplicity, arg_of, out);
            collect_targets_inner(e, unit, params, type_info, multiplicity, arg_of, out);
        }
        TypeRef::Fn(fn_params, ret, _) => {
            for param in fn_params {
                collect_targets_inner(param, unit, params, type_info, multiplicity, arg_of, out);
            }
            collect_targets_inner(ret, unit, params, type_info, multiplicity, arg_of, out);
        }
        _ => {}
    }
}

fn field_targets(
    t: &TypeRef,
    unit: &str,
    params: &[String],
    type_info: &HashMap<String, UnitTypeInfo>,
) -> Vec<TypeTarget> {
    let mut out = Vec::new();
    collect_targets_inner(t, unit, params, type_info, "one", None, &mut out);
    out
}

fn first_doc(doc: Option<&bynk_syntax::ast::Doc>) -> Option<String> {
    let text = doc?.as_str().trim();
    text.lines()
        .find(|line| !line.trim().is_empty())
        .map(str::trim)
        .map(str::to_string)
        .or_else(|| (!text.is_empty()).then(|| text.to_string()))
}

type HandlerLocKey = (String, String, usize, usize);

#[derive(Default)]
struct UnitDeclarations {
    types: HashMap<String, (Located, Located)>,
    handlers: HashMap<HandlerLocKey, Located>,
    kind: Option<&'static str>,
}

/// Where each type, event and service handler of `unit` is declared, by name: the name's span and
/// the whole declaration's. Each file of the unit is parsed once, however many types it declares.
fn unit_declarations(
    unit: &str,
    unit_sources: &HashMap<String, Vec<PathBuf>>,
    snapshots: &HashMap<PathBuf, String>,
) -> UnitDeclarations {
    let mut found = UnitDeclarations::default();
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
        let (kind, items): (&'static str, Vec<CommonsItem>) = match parsed {
            Some(SourceUnit::Commons(c)) => ("commons", c.items),
            Some(SourceUnit::Context(c)) => ("context", c.items),
            Some(SourceUnit::Adapter(a)) => ("adapter", a.items),
            _ => continue,
        };
        found.kind.get_or_insert(kind);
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
                        .types
                        .entry(decl.name.name.clone())
                        .or_insert_with(|| located(decl.name.span, decl.span));
                }
                CommonsItem::Event(event) => {
                    found
                        .types
                        .entry(event.name.name.clone())
                        .or_insert_with(|| located(event.name.span, event.span));
                }
                CommonsItem::Service(svc) => {
                    for h in &svc.handlers {
                        let key = (
                            svc.name.name.clone(),
                            bynk_check::architecture_facts::handler_label(h),
                            h.span.start,
                            h.span.end,
                        );
                        found.handlers.entry(key).or_insert_with(|| Located {
                            file: snapshot_file.clone(),
                            span: h.span,
                        });
                    }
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
    refinement
        .predicates
        .iter()
        .map(bynk_fmt::pred_to_string)
        .collect()
}

fn fields_from_record(
    record: &bynk_syntax::ast::RecordBody,
    unit: &str,
    params: &[String],
    type_info: &HashMap<String, UnitTypeInfo>,
) -> Vec<TypeField> {
    record
        .fields
        .iter()
        .map(|field| TypeField {
            name: field.name.name.clone(),
            type_text: type_ref_text(&field.type_ref),
            default: field.init.is_some(),
            loc: field.name.span,
            targets: field_targets(&field.type_ref, unit, params, type_info),
            predicates: field
                .refinement
                .as_ref()
                .map(predicate_strings)
                .unwrap_or_default(),
        })
        .collect()
}

fn variants_from_sum(
    sum: &bynk_syntax::ast::SumBody,
    unit: &str,
    params: &[String],
    type_info: &HashMap<String, UnitTypeInfo>,
) -> Vec<TypeVariant> {
    sum.variants
        .iter()
        .map(|variant| TypeVariant {
            name: variant.name.name.clone(),
            loc: variant.name.span,
            fields: variant
                .payload
                .iter()
                .map(|field| TypeField {
                    name: field.name.name.clone(),
                    type_text: type_ref_text(&field.type_ref),
                    default: false,
                    loc: field.name.span,
                    targets: field_targets(&field.type_ref, unit, params, type_info),
                    predicates: Vec::new(),
                })
                .collect(),
        })
        .collect()
}

fn build_decl_body(
    decl: &TypeDecl,
    unit: &str,
    params: &[String],
    type_info: &HashMap<String, UnitTypeInfo>,
) -> (
    &'static str,
    Vec<TypeField>,
    Vec<TypeVariant>,
    Option<RefinedInfo>,
) {
    match &decl.body {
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
                        targets: Vec::new(),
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
                        targets: Vec::new(),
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
                targets: field_targets(shape, unit, params, type_info),
            }),
        ),
        TypeBody::Record(record) => (
            "record",
            fields_from_record(record, unit, params, type_info),
            Vec::new(),
            None,
        ),
        TypeBody::Sum(sum) => (
            "sum",
            Vec::new(),
            variants_from_sum(sum, unit, params, type_info),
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
                targets: Vec::new(),
            }),
        ),
    }
}

fn collect_decl_refs(
    decl: &TypeDecl,
    unit: &str,
    params: &[String],
    type_info: &HashMap<String, UnitTypeInfo>,
) -> (Vec<String>, Vec<ExternalRef>) {
    let mut references = Vec::new();
    let mut external = Vec::new();
    let mut note = |t: &TypeRef| {
        for name in rendered_refs(t) {
            match resolve_ref(unit, &name, params, type_info) {
                Some(ResolvedRef::Project(id)) => references.push(id),
                Some(ResolvedRef::External(ext)) => external.push(ext),
                None => {}
            }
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
        TypeBody::RefinedCollection { shape, .. } => {
            note(shape);
        }
        TypeBody::Refined { .. } | TypeBody::Opaque { .. } => {}
    }
    references.sort();
    references.dedup();
    external.sort();
    external.dedup();
    (references, external)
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

fn resolve_project_id(
    unit: &str,
    name: &str,
    type_info: &HashMap<String, UnitTypeInfo>,
) -> Option<String> {
    match resolve_ref(unit, name, &[], type_info) {
        Some(ResolvedRef::Project(id)) => Some(id),
        _ => None,
    }
}

/// Each wire root (service handler or context event) paired with the project type ids it directly
/// reaches in its context's boundary walk.
fn wire_root_entries(
    type_info: &HashMap<String, UnitTypeInfo>,
    boundary_info: &HashMap<String, ContextBoundaryInfo>,
    handler_locs: &HashMap<String, HashMap<HandlerLocKey, Located>>,
) -> Vec<(WireRoot, Vec<String>)> {
    let mut entries = Vec::new();
    let mut units: Vec<&String> = boundary_info.keys().collect();
    units.sort();
    for unit in units {
        let info = &boundary_info[unit];
        let unit_handler_locs = handler_locs.get(unit);

        let mut svc_names: Vec<&String> = info.services.keys().collect();
        svc_names.sort();
        for svc_name in svc_names {
            let service = &info.services[svc_name];
            for h in &service.handlers {
                let names = bynk_check::wire::collect_handler_boundary_types(&info.types, h);
                let ids: Vec<String> = names
                    .iter()
                    .filter_map(|name| resolve_project_id(unit, name, type_info))
                    .collect();
                if ids.is_empty() {
                    continue;
                }
                let label = bynk_check::architecture_facts::handler_label(h);
                let key = (svc_name.clone(), label.clone(), h.span.start, h.span.end);
                let loc = unit_handler_locs.and_then(|locs| locs.get(&key)).cloned();
                entries.push((
                    WireRoot::Handler {
                        context: unit.clone(),
                        service: svc_name.clone(),
                        handler: label,
                        loc,
                    },
                    ids,
                ));
            }
        }

        if let Some(own) = type_info.get(unit) {
            let mut event_names: Vec<&String> = own.events.keys().collect();
            event_names.sort();
            for event_name in event_names {
                let event_ref = TypeRef::Named(bynk_syntax::ast::Ident {
                    name: event_name.clone(),
                    span: Span::new(0, 0),
                });
                let names = bynk_check::wire::collect_boundary_types(
                    &info.types,
                    &HashMap::new(),
                    &HashMap::new(),
                    &[event_ref],
                );
                let mut ids: Vec<String> = names
                    .iter()
                    .filter_map(|name| resolve_project_id(unit, name, type_info))
                    .collect();
                let event_id = format!("{unit}.{event_name}");
                if !ids.contains(&event_id) {
                    ids.push(event_id.clone());
                }
                entries.push((WireRoot::Event { event: event_id }, ids));
            }
        }
    }
    entries
}

/// The ids a unit's agents store, by agent and field: each store field's element types, resolved
/// in the declaring unit.
fn store_roots(type_info: &HashMap<String, UnitTypeInfo>) -> Vec<(String, String, Vec<String>)> {
    let mut out = Vec::new();
    for (unit, info) in type_info {
        if info.origin != UnitOrigin::Project {
            continue;
        }
        for agent in info.agents.values() {
            for field in &agent.store_fields {
                let ids = field
                    .kind
                    .args
                    .iter()
                    .flat_map(rendered_refs)
                    .filter_map(|name| resolve_project_id(unit, &name, type_info))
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
    handler_locs: &HashMap<String, HashMap<HandlerLocKey, Located>>,
    contract_diff: &ContractDiff,
) {
    let graph: HashMap<String, Vec<String>> = types
        .iter()
        .map(|ty| (ty.id.clone(), ty.references.clone()))
        .collect();

    let mut wire_by_type: HashMap<String, Vec<WireRoot>> = HashMap::new();
    for (root, seed_ids) in wire_root_entries(type_info, boundary_info, handler_locs) {
        for id in closure(&seed_ids, &graph) {
            wire_by_type.entry(id).or_default().push(root.clone());
        }
    }

    let mut locked_events: HashSet<String> = HashSet::new();
    let mut locked_agents: HashSet<String> = HashSet::new();
    let mut locked_by_type: HashMap<String, Vec<LockedRoot>> = HashMap::new();

    for event_id in &contract_diff.locked_events {
        for id in closure(std::slice::from_ref(event_id), &graph) {
            locked_events.insert(id.clone());
            locked_by_type
                .entry(id)
                .or_default()
                .push(LockedRoot::Event {
                    id: event_id.clone(),
                });
        }
    }

    let mut stores: HashMap<String, Vec<String>> = HashMap::new();
    for (agent, field, roots) in store_roots(type_info) {
        let reached = closure(&roots, &graph);
        let agent_locked = contract_diff.locked_agents.contains(&agent);
        for id in reached {
            if agent_locked {
                locked_agents.insert(id.clone());
                locked_by_type
                    .entry(id.clone())
                    .or_default()
                    .push(LockedRoot::Agent { id: agent.clone() });
            }
            stores.entry(id).or_default().push(field.clone());
        }
    }

    for ty in types {
        let mut wire_roots = wire_by_type.remove(&ty.id).unwrap_or_default();
        wire_roots.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        wire_roots.dedup();

        let mut locked_by = locked_by_type.remove(&ty.id).unwrap_or_default();
        locked_by.sort();
        locked_by.dedup();

        let mut store = stores.remove(&ty.id).unwrap_or_default();
        store.sort();
        store.dedup();

        ty.boundary = TypeBoundary {
            wire: !wire_roots.is_empty(),
            locked: if locked_events.contains(&ty.id) {
                Some("event")
            } else if locked_agents.contains(&ty.id) {
                Some("agent")
            } else {
                None
            },
            store,
            wire_roots,
            locked_by,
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
    let mut units: Vec<String> = type_info
        .iter()
        .filter(|(_, info)| info.origin == UnitOrigin::Project)
        .map(|(unit, _)| unit.clone())
        .collect();
    units.sort();

    let mut unit_kinds = BTreeMap::new();
    let mut types = Vec::new();
    let mut omitted = Vec::new();
    let mut handler_locs: HashMap<String, HashMap<HandlerLocKey, Located>> = HashMap::new();

    for unit in &units {
        let info = &type_info[unit];
        let declarations = unit_declarations(unit, unit_sources, snapshots);
        if let Some(kind) = info.kind.and_then(unit_kind_str).or(declarations.kind) {
            unit_kinds.insert(unit.clone(), kind);
        }
        if !declarations.handlers.is_empty() {
            handler_locs.insert(unit.clone(), declarations.handlers);
        }
        let mut names: Vec<String> = info.types.keys().cloned().collect();
        names.sort();
        for name in names {
            let Some(decl) = info.types.get(&name) else {
                continue;
            };
            let id = format!("{unit}.{name}");
            let event = info.events.contains_key(&name);
            let Some((loc, extent)) = declarations.types.get(&name).cloned() else {
                omitted.push(OmittedType {
                    id,
                    reason: "missing_location",
                });
                continue;
            };

            let type_params: Vec<TypeParamInfo> = decl
                .type_params
                .iter()
                .map(|param| TypeParamInfo {
                    name: param.name.name.clone(),
                    bounds: param.bounds.iter().map(|b| b.name.clone()).collect(),
                })
                .collect();
            let param_names: Vec<String> =
                type_params.iter().map(|param| param.name.clone()).collect();
            let (kind, fields, variants, refines) =
                build_decl_body(decl, unit, &param_names, type_info);
            let (references, external) = collect_decl_refs(decl, unit, &param_names, type_info);

            types.push(DeclaredType {
                id,
                unit: unit.clone(),
                name,
                kind,
                event,
                type_params,
                fields,
                variants,
                refines,
                references,
                external,
                boundary: TypeBoundary::default(),
                doc: first_doc(decl.documentation.as_ref()),
                loc,
                extent,
            });
        }
    }
    types.sort_by(|a, b| a.id.cmp(&b.id));
    omitted.sort_by(|a, b| a.id.cmp(&b.id));
    set_boundaries(
        &mut types,
        type_info,
        boundary_info,
        &handler_locs,
        contract_diff,
    );
    TypeModel {
        types,
        units,
        unit_kinds,
        omitted,
    }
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
            .types
            .remove("Line")
            .expect("the type is declared in real.bynk");
        assert_eq!(loc.file, real);
        assert_eq!(extent.file, real);
    }
}
