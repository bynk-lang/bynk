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
//! `[]`, `?`, `{}`, `|Ok`/`|Err`; a store field with several type arguments numbers them,
//! `lines#0`, `lines#1`, as the lock does; a map type's key, which the lock does not record, is
//! `{key}`). Names resolve through the same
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

/// What a walk matches names against, for one boundary entry's context.
struct Matcher<'a> {
    /// The declared type asked about, as its model id.
    target: &'a str,
    /// Its declaration's span, which carries its file.
    target_span: bynk_syntax::span::Span,
    /// The context's contract table, the one the shape was expanded from.
    info: &'a ContextBoundaryInfo,
    type_info: &'a HashMap<String, UnitTypeInfo>,
    /// Which unit declared each type, by declaration span.
    owner_of: &'a HashMap<bynk_syntax::span::Span, String>,
}

impl Matcher<'_> {
    /// Whether `name`, read in unit `cur`, is the target: the context's table gives its
    /// declaration, or `cur`'s own scope resolves it to the target.
    fn hit(&self, cur: &str, name: &str) -> bool {
        self.info
            .types
            .get(name)
            .is_some_and(|d| d.span == self.target_span)
            || resolve(cur, name, &[], self.type_info).as_deref() == Some(self.target)
    }

    /// The unit whose scope the names inside the declaration `name` are written in: where the
    /// shape expanded a type from another unit (a commons the context uses, or one that commons
    /// uses), its fields' names are that unit's, not the context's.
    fn enter<'b>(&'b self, cur: &'b str, name: &str) -> &'b str {
        self.info
            .types
            .get(name)
            .and_then(|d| self.owner_of.get(&d.span))
            .map_or(cur, String::as_str)
    }

    /// Every position in `shape` (read in unit `cur`) where the target sits. `path` is the
    /// position so far.
    fn walk(&self, shape: &Shape, path: &str, cur: &str, out: &mut Vec<String>) {
        let hit = |name: &str, out: &mut Vec<String>| {
            if self.hit(cur, name) && !out.iter().any(|p| p == path) {
                out.push(path.to_string());
            }
        };
        match shape {
            Shape::Base(_) | Shape::Unit | Shape::Ref(_) => {}
            Shape::List(a) | Shape::Set(a) => self.walk(a, &format!("{path}[]"), cur, out),
            Shape::Option(a) => self.walk(a, &format!("{path}?"), cur, out),
            Shape::Result(ok, err) => {
                self.walk(ok, &format!("{path}|Ok"), cur, out);
                self.walk(err, &format!("{path}|Err"), cur, out);
            }
            Shape::Map(k, v) => {
                self.walk(k, &format!("{path}{{key}}"), cur, out);
                self.walk(v, &format!("{path}{{}}"), cur, out);
            }
            Shape::HttpResult(a) => self.walk(a, path, cur, out),
            Shape::Named(name) | Shape::Refined { name, .. } | Shape::Opaque { name, .. } => {
                hit(name, out)
            }
            // #3806: a named collection is a use of the type, and of what its elements name.
            Shape::Bounded { name, inner, .. } => {
                hit(name, out);
                self.walk(inner, path, cur, out);
            }
            Shape::Record { name, fields } => {
                hit(name, out);
                let inner = self.enter(cur, name);
                for f in fields {
                    self.walk(&f.ty, &format!("{path}.{}", f.name), inner, out);
                }
            }
            Shape::Sum { name, variants, .. } => {
                hit(name, out);
                let inner = self.enter(cur, name);
                for v in variants {
                    for f in &v.payload {
                        let at = format!("{path}|{}.{}", v.name, f.name);
                        self.walk(&f.ty, &at, inner, out);
                    }
                }
            }
            Shape::App { head, .. } => self.walk(head, path, cur, out),
        }
    }

    /// The positions the target sits at under each field of a record-shaped value, rooted at the
    /// field.
    fn field_paths(&self, shape: &Shape, unit: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Shape::Record { name, fields } = shape {
            let inner = self.enter(unit, name);
            for f in fields {
                self.walk(&f.ty, &f.name, inner, &mut out);
            }
        }
        out
    }
}

/// The roots a `store` field's type arguments are walked from, as the lock roots them
/// (`agent_snapshot`): one argument (`Cell[T]`, `List[T]`, `Set[T]`, `Log[T]`) roots at the field's
/// name, several (`Map[K, V]`, `Cache[K, V]`) number them, `name#0`, `name#1`.
fn store_roots(args: &[TypeRef]) -> Vec<(String, TypeRef)> {
    args.iter()
        .enumerate()
        .map(|(i, t)| {
            let suffix = if args.len() == 1 {
                String::new()
            } else {
                format!("#{i}")
            };
            (suffix, t.clone())
        })
        .collect()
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
    // The declaration asked about, by its span (which carries its file): a name in a boundary
    // shape is this type when its context's table gives that declaration, whichever unit it was
    // declared in and however the context spells it.
    let target_span = type_info.iter().find_map(|(unit, info)| {
        info.types
            .iter()
            .find(|(name, _)| format!("{unit}.{name}") == target)
            .map(|(_, decl)| decl.span)
    })?;
    let owner_of: HashMap<bynk_syntax::span::Span, String> = type_info
        .iter()
        .flat_map(|(unit, info)| info.types.values().map(move |d| (d.span, unit.clone())))
        .collect();
    let mut out = BoundaryUses {
        ty: target.to_string(),
        ..BoundaryUses::default()
    };
    let mut units: Vec<&String> = boundary_info.keys().collect();
    units.sort();
    for unit in units {
        let info = &boundary_info[unit];
        let m = Matcher {
            target,
            target_span,
            info,
            type_info,
            owner_of: &owner_of,
        };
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
            let paths = m.field_paths(&shape, unit);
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
                for (suffix, t) in store_roots(&field.kind.args) {
                    let root = format!("{}{suffix}", field.name.name);
                    m.walk(&shape_of_type(&t, &info.types), &root, unit, &mut paths);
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
                m.walk(
                    &shape_of_type(t, &info.types),
                    &format!("param:{pname}"),
                    unit,
                    &mut positions,
                );
            }
            m.walk(
                &shape_of_type(&svc.return_type, &info.types),
                "return",
                unit,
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

/// #4981: a locked entry (event or agent class) that carries a record type, at one lock path to one
/// of the record's fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldCarrier {
    pub kind: ChangeKind,
    pub unit: String,
    pub name: String,
    /// The lock path to the field: the position the record sits at in the entry (`items[]`,
    /// `payer`, `lines#1{}`), then `.field`, in the lock's own syntax.
    pub path: String,
    /// Where the entry stands against the lock, `None` with no readable lock.
    pub standing: Option<LockStanding>,
}

impl FieldCarrier {
    /// The entry's qualified name, as the lock keys it.
    pub fn entry(&self) -> String {
        format!("{}.{}", self.unit, self.name)
    }

    /// Whether a `replaces` clause on the record field could be recorded at this carrier. The lock
    /// records no position beneath a map's key, so a record there can never be matched.
    pub fn replaceable(&self) -> bool {
        !self.path.contains("{key}")
    }
}

/// Every event and agent class that carries the declared record `target` (`unit.Name`), with the
/// lock path to its field `field` at each position the record sits at; sorted by entry, then path,
/// so a client can diff the answer. `None` when the project declares no such type. The walk is
/// [`boundary_uses`]'s, so generics, containers, sums and recursion are as the checker sees them.
pub fn record_field_carriers(
    (target, field): (&str, &str),
    type_info: &HashMap<String, UnitTypeInfo>,
    boundary_info: &HashMap<String, ContextBoundaryInfo>,
    diff: &ContractDiff,
) -> Option<Vec<FieldCarrier>> {
    let uses = boundary_uses(target, type_info, boundary_info, diff)?;
    // The lock names a field by its wire name (an `@name`), as the contract shape the walk made the
    // earlier segments from does.
    let (unit, ty) = target.rsplit_once('.')?;
    let field = match &type_info.get(unit)?.types.get(ty)?.body {
        bynk_syntax::ast::TypeBody::Record(r) => {
            r.fields.iter().find(|f| f.name.name == field).map_or_else(
                || field.to_string(),
                |f| f.wire_name().unwrap_or_else(|| f.name.name.clone()),
            )
        }
        _ => field.to_string(),
    };
    let mut out: Vec<FieldCarrier> = Vec::new();
    for (kind, entries) in [
        (ChangeKind::Event, &uses.events),
        (ChangeKind::Agent, &uses.agents),
    ] {
        for entry in entries {
            for position in &entry.paths {
                out.push(FieldCarrier {
                    kind,
                    unit: entry.unit.clone(),
                    name: entry.name.clone(),
                    path: format!("{position}.{field}"),
                    standing: entry.standing,
                });
            }
        }
    }
    out.sort_by(|a, b| (a.entry(), &a.path).cmp(&(b.entry(), &b.path)));
    Some(out)
}
