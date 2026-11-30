//! #3688: which boundary entries reach a declared type, changed or not.
//!
//! `bynk/contractDiff` reports what differs from the lock and the deploy record; this answers the
//! other question, "what at the boundary depends on this type?", for entries that have not
//! changed. It walks the project's *current source* (the lock stores shapes without type names,
//! so it cannot be searched by one): each event's fields, each agent's `store` fields and each
//! `on call` service's parameters and return type, through the checker's own contract walk
//! (`bynk_check::contract_compat::shape_of_type`, the walk a contract's hash is made from, so
//! refinements, generics, recursion and the callee's namespace are as the checker sees them), and
//! reports each position the type sits at in the lock's own path syntax (`.field`, `|Variant`,
//! `[]`, `?`, `{}`, `|Ok`/`|Err`; a map's key is `{key}`). Names resolve through the same
//! per-unit scope [`crate::types`] uses, so a name means the type the checker resolved it to.
//!
//! Standing against the lock is computed here from the round's [`ContractDiff`]; a service's
//! standing against the deploy record needs the ledger, which the caller reads (the language
//! server, above the driver boundary), so a service carries the hash this source provides.

use std::collections::HashMap;

use bynk_check::analysis::{ContractDiff, LockState, UnitTypeInfo};
use bynk_check::contract_compat::{Shape, shape_of_type};
use bynk_check::schema_registry::ChangeKind;
use bynk_syntax::ast::TypeRef;

use crate::ContextBoundaryInfo;
use crate::types::resolve;

/// Where an event or agent class stands against `bynk.schema.lock`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockStanding {
    /// In the lock, and its shape agrees with this source.
    Unchanged,
    /// In the lock, and this source's shape differs (a `bynk/contractDiff` row).
    Changed,
    /// Not in the lock yet.
    NotLocked,
}

impl LockStanding {
    pub fn name(self) -> &'static str {
        match self {
            LockStanding::Unchanged => "unchanged",
            LockStanding::Changed => "changed",
            LockStanding::NotLocked => "notLocked",
        }
    }
}

/// An event or agent class whose shape reaches the type.
#[derive(Debug, Clone)]
pub struct EntryUse {
    pub unit: String,
    pub name: String,
    /// Each position the type sits at, in the lock's path syntax, rooted at the field's name.
    pub paths: Vec<String>,
    /// `None` when there is no readable lock to stand against.
    pub standing: Option<LockStanding>,
    /// The version the lock records for it, when it does.
    pub locked_version: Option<i64>,
}

/// An `on call` service whose parameters or return type reach the type.
#[derive(Debug, Clone)]
pub struct ServiceUse {
    pub context: String,
    pub service: String,
    /// Each position: `param:<name><path>` or `return<path>`.
    pub positions: Vec<String>,
    /// The Worker the context deploys as, as `bynk.deploy.lock` keys it (a group's key for a member).
    pub worker: String,
    /// The contract hash this source provides for the service.
    pub hash: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct BoundaryUses {
    /// The type asked about, as its model id (`unit.Name`).
    pub ty: String,
    pub events: Vec<EntryUse>,
    pub agents: Vec<EntryUse>,
    pub services: Vec<ServiceUse>,
}

/// Every position in `shape` where a type `is_target` names. `path` is the position so far.
fn walk(shape: &Shape, path: &str, is_target: &dyn Fn(&str) -> bool, out: &mut Vec<String>) {
    let hit = |name: &str, out: &mut Vec<String>| {
        if is_target(name) && !out.iter().any(|p| p == path) {
            out.push(path.to_string());
        }
    };
    match shape {
        Shape::Base(_) | Shape::Unit | Shape::Ref(_) => {}
        Shape::List(a) | Shape::Set(a) => walk(a, &format!("{path}[]"), is_target, out),
        Shape::Option(a) => walk(a, &format!("{path}?"), is_target, out),
        Shape::Result(ok, err) => {
            walk(ok, &format!("{path}|Ok"), is_target, out);
            walk(err, &format!("{path}|Err"), is_target, out);
        }
        Shape::Map(k, v) => {
            walk(k, &format!("{path}{{key}}"), is_target, out);
            walk(v, &format!("{path}{{}}"), is_target, out);
        }
        Shape::HttpResult(a) => walk(a, path, is_target, out),
        Shape::Named(name) | Shape::Refined { name, .. } | Shape::Opaque { name, .. } => {
            hit(name, out)
        }
        Shape::Record { name, fields } => {
            hit(name, out);
            for f in fields {
                walk(&f.ty, &format!("{path}.{}", f.name), is_target, out);
            }
        }
        Shape::Sum { name, variants, .. } => {
            hit(name, out);
            for v in variants {
                for f in &v.payload {
                    walk(
                        &f.ty,
                        &format!("{path}|{}.{}", v.name, f.name),
                        is_target,
                        out,
                    );
                }
            }
        }
        Shape::App { head, .. } => walk(head, path, is_target, out),
    }
}

/// The positions the type sits at under each field of a record-shaped value, rooted at the field.
fn field_paths(shape: &Shape, is_target: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    if let Shape::Record { fields, .. } = shape {
        for f in fields {
            walk(&f.ty, &f.name, is_target, &mut out);
        }
    }
    out
}

/// The suffix a `store` kind's element positions carry: a `Cell` holds the value itself, a
/// `List`, `Log` or `Set` its elements, a `Map` or `Cache` its keys and values.
fn store_roots(head: &str, args: &[TypeRef]) -> Vec<(String, TypeRef)> {
    match (head, args) {
        ("Map" | "Cache", [k, v, ..]) => vec![
            ("{key}".to_string(), k.clone()),
            ("{}".to_string(), v.clone()),
        ],
        ("List" | "Log" | "Set", [e, ..]) => vec![("[]".to_string(), e.clone())],
        (_, [t, ..]) => vec![(String::new(), t.clone())],
        _ => Vec::new(),
    }
}

/// Where `unit`'s event or agent class `key` stands, from the round's lock read and diff.
fn standing(
    diff: &ContractDiff,
    kind: ChangeKind,
    unit: &str,
    name: &str,
) -> (Option<LockStanding>, Option<i64>) {
    let key = format!("{unit}.{name}");
    let (locked, version) = match kind {
        ChangeKind::Event => (
            diff.locked_events.contains(&key),
            diff.event_versions.get(&key).copied(),
        ),
        ChangeKind::Agent => (
            diff.locked_agents.contains(&key),
            diff.agent_versions.get(&key).copied(),
        ),
    };
    if diff.lock != LockState::Read {
        return (None, None);
    }
    let changed = diff
        .changes
        .iter()
        .any(|c| c.kind == kind && c.unit == unit && c.name == name);
    let standing = if changed {
        LockStanding::Changed
    } else if locked {
        LockStanding::Unchanged
    } else {
        LockStanding::NotLocked
    };
    (Some(standing), version)
}

/// Every event, agent class and `on call` service whose shape reaches the declared type `target`
/// (`unit.Name`), or `None` when the project declares no such type.
pub fn boundary_uses(
    target: &str,
    type_info: &HashMap<String, UnitTypeInfo>,
    boundary_info: &HashMap<String, ContextBoundaryInfo>,
    diff: &ContractDiff,
) -> Option<BoundaryUses> {
    let declared = type_info.iter().any(|(unit, info)| {
        info.types
            .keys()
            .any(|name| format!("{unit}.{name}") == target)
    });
    if !declared {
        return None;
    }
    let mut out = BoundaryUses {
        ty: target.to_string(),
        ..BoundaryUses::default()
    };
    let mut units: Vec<&String> = boundary_info.keys().collect();
    units.sort();
    for unit in units {
        let info = &boundary_info[unit];
        let is_target = |name: &str| resolve(unit, name, &[], type_info).as_deref() == Some(target);
        let own = type_info.get(unit);

        let mut events: Vec<&String> = own.map(|o| o.events.keys().collect()).unwrap_or_default();
        events.sort();
        for name in events {
            if format!("{unit}.{name}") == target {
                continue;
            }
            let shape = shape_of_type(
                &TypeRef::Named(bynk_syntax::ast::Ident {
                    name: name.clone(),
                    span: bynk_syntax::span::Span::new(0, 0),
                }),
                &info.types,
            );
            let paths = field_paths(&shape, &is_target);
            if !paths.is_empty() {
                let (standing, locked_version) = standing(diff, ChangeKind::Event, unit, name);
                out.events.push(EntryUse {
                    unit: unit.clone(),
                    name: name.clone(),
                    paths,
                    standing,
                    locked_version,
                });
            }
        }

        let mut agents: Vec<&String> = own.map(|o| o.agents.keys().collect()).unwrap_or_default();
        agents.sort();
        for class in agents {
            let agent = &own.expect("an agent came from this unit's table").agents[class];
            let mut paths = Vec::new();
            for field in &agent.store_fields {
                for (suffix, t) in store_roots(&field.kind.head.name, &field.kind.args) {
                    let root = format!("{}{suffix}", field.name.name);
                    walk(
                        &shape_of_type(&t, &info.types),
                        &root,
                        &is_target,
                        &mut paths,
                    );
                }
            }
            if !paths.is_empty() {
                let (standing, locked_version) = standing(diff, ChangeKind::Agent, unit, class);
                out.agents.push(EntryUse {
                    unit: unit.clone(),
                    name: class.clone(),
                    paths,
                    standing,
                    locked_version,
                });
            }
        }

        let mut services: Vec<&String> = info.services.keys().collect();
        services.sort();
        for sname in services {
            let Some(svc) =
                bynk_check::resolver::cross_context_service_for(sname, &info.services[sname])
            else {
                continue;
            };
            let mut positions = Vec::new();
            for (pname, t) in &svc.params {
                walk(
                    &shape_of_type(t, &info.types),
                    &format!("param:{pname}"),
                    &is_target,
                    &mut positions,
                );
            }
            walk(
                &shape_of_type(&svc.return_type, &info.types),
                "return",
                &is_target,
                &mut positions,
            );
            if !positions.is_empty() {
                let provided = diff.services.get(unit);
                out.services.push(ServiceUse {
                    context: unit.clone(),
                    service: sname.clone(),
                    positions,
                    worker: provided.map(|p| p.worker.clone()).unwrap_or_default(),
                    hash: provided.and_then(|p| p.hashes.get(sname).cloned()),
                });
            }
        }
    }
    Some(out)
}
