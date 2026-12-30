//! Events track, slice 3c (#980): the cross-build schema registry's
//! reconciliation logic — verifying a project's live event shapes against a
//! committed `bynk.schema.lock`, keyed by qualified event name, storing each
//! event's field shape (name, type, whether the field has a default) and its
//! current schema version. Every build reconciles the live shape against the
//! stored one and either leaves the version alone, bumps it (a purely
//! additive change), or fails the build (a change that isn't safely
//! additive).
//!
//! P4.0 (#1113, [DECISION A]): the document shape itself — `SchemaRegistry`,
//! `EventEntry`, `FieldShape`, and their `parse`/`serialize` — moved to
//! `bynk_project::schema_registry`; `bynk-emit/src/project/schema_registry.rs`
//! re-exports it there, unchanged, for every existing `schema_registry::X`
//! call site in `project.rs`.
//!
//! P5.3 (`design/tracks/semantics-in-the-checker.md` §6): [`reconcile`] and
//! its helpers moved here from that same `bynk-emit` module — category 1 of
//! `bynk-check/src/analysis.rs`'s own seven-category residual-gap accounting
//! ("gap in name only" at the time: `reconcile` only ever ran under
//! `SchemaLock::On`, and the analyse path always passed `SchemaLock::Off`, so
//! relocating it changed nothing observable — see that module's doc for why
//! R3.5 still required the move; #2081 later gave the analyse path the
//! caller's lock). `bynk-emit`'s `run_checks` is now this function's caller, not its
//! owner, the same way P4.0/P4.1 turned `project.rs` into a caller of
//! `bynk-project`/`bynk-check` throughout.
//!
//! P5.5 (§6, §3.2's "eighth site"): [`parse_or_diagnose`] moved here too —
//! `bynk.project.schema_registry_corrupt`, a real `CompileError::new`
//! construction the seven-category accounting above didn't cover (it isn't a
//! whole-project *check*, it's the read step immediately before
//! [`reconcile`]), found and scoped by name in §3.2 rather than left for a
//! future sweep to rediscover. `bynk_project::schema_registry::parse` itself
//! — the document-shape parse — stays in `bynk-project` (P4.0); only the
//! diagnostic construction on its error path moves, the same split
//! `reconcile`'s own move drew between document shape and checking.

use std::collections::BTreeMap;

use bynk_syntax::ast::{
    AgentDecl, EventDecl, Expr, ExprKind, MigrateDecl, MigrateItem, TypeBody, TypeRef,
};
use bynk_syntax::error::CompileError;
use bynk_syntax::span::Span;

pub use bynk_project::schema_registry::{
    AgentEntry, AgentShape, EventEntry, FieldShape, PathShape, SchemaRegistry, StoreShape,
};

use crate::symbols::UnitTable;

/// #3794: the lock's types the editor's migration-step action reads, and its parser.
pub use bynk_project::schema_registry::parse as parse_lock;

/// Parse `bynk.schema.lock`'s content, diagnosing a corrupt file as
/// `bynk.project.schema_registry_corrupt` rather than handing the caller a
/// bare `String` to wrap itself. `existing`/`project_root` are exactly
/// `bynk_project::schema_registry::parse`'s own parameters — `None` (no lock
/// file yet) always succeeds with a fresh, empty registry.
pub fn parse_or_diagnose(
    existing: Option<&str>,
    project_root: &std::path::Path,
) -> Result<SchemaRegistry, CompileError> {
    bynk_project::schema_registry::parse(existing, project_root).map_err(|msg| {
        CompileError::new("bynk.project.schema_registry_corrupt", Span::default(), msg)
    })
}

/// A shallow, per-field snapshot of an event's current shape — deliberately
/// **not** `bynk-check/src/contract.rs`'s `canon_named_in`: that renders a
/// field as `name: type` with no signal for default-presence, so an additive
/// change (new field, has a default) and a breaking one (new field, no
/// default) perturb it identically. This snapshot exists to tell those two
/// apart, one field at a time.
fn snapshot(
    event: &EventDecl,
    types: &std::collections::HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
) -> Vec<FieldShape> {
    let mut fields: Vec<FieldShape> = event
        .body
        .fields
        .iter()
        .map(|f| {
            // #3975: an event field is recorded under its wire name, the key a payload carries.
            let name = f.wire_name().unwrap_or_else(|| f.name.name.clone());
            // #4523: a field whose type reaches a record or a sum is locked by path, as a stored
            // value is, so a change inside the record is seen.
            let paths = reached_paths(&f.type_ref, &name, types);
            FieldShape {
                name,
                ty: canon_type(&f.type_ref),
                default: f.init.is_some(),
                renamed_from: f.replaces.iter().map(|o| o.name.clone()).collect(),
                paths,
            }
        })
        .collect();
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    fields
}

/// The path shapes of a value of type `t` rooted at `root`, as a stored value's are (the walk
/// `storage_paths` does, with its recursion cut-off), when `t` reaches a record or a sum, and none
/// otherwise: a field of a base type, or of a container of one, is judged by its type alone, so its
/// lock is unchanged.
fn reached_paths(
    t: &TypeRef,
    root: &str,
    types: &std::collections::HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
) -> Vec<PathShape> {
    let paths = path_shapes(t, root, types);
    if paths
        .iter()
        .any(|p| p.ty == "{}" || p.ty == "|" || p.ty.starts_with('@'))
    {
        paths
    } else {
        Vec::new()
    }
}

/// [`crate::contract::storage_paths`] as the lock records it.
pub(crate) fn path_shapes(
    t: &TypeRef,
    root: &str,
    types: &std::collections::HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
) -> Vec<PathShape> {
    crate::contract::storage_paths(t, root, types)
        .into_iter()
        .map(|p| PathShape {
            refinement: if p.full == p.structure {
                String::new()
            } else {
                p.full
            },
            path: p.path,
            ty: p.structure,
            default: p.default,
            renamed_from: p.renamed_from,
        })
        .collect()
}

/// A stable surface-form rendering of a `TypeRef`, for the registry's own
/// stored shape only. Deliberately **not** `bynk-fmt`'s `type_ref_to_string`
/// (private to the printer, and neither `bynk-emit` nor `bynk-check` depends on `bynk-fmt`)
/// — and deliberately not required to match either the formatter's or the
/// checker's own rendering byte-for-byte: this string is compared only
/// against itself, across builds, never displayed to a user. Exhaustive, no
/// wildcard arm, so a new `TypeRef` variant is a compile error here rather
/// than a silent "no signal" gap in the registry's diffing.
fn canon_type(t: &TypeRef) -> String {
    match t {
        TypeRef::Base(b, _) => b.name().to_string(),
        TypeRef::Named(id) => id.name.clone(),
        TypeRef::Result(a, b, _) => format!("Result[{}, {}]", canon_type(a), canon_type(b)),
        TypeRef::Option(t, _) => format!("Option[{}]", canon_type(t)),
        TypeRef::Effect(t, _) => format!("Effect[{}]", canon_type(t)),
        TypeRef::HttpResult(t, _, _) => format!("HttpResult[{}]", canon_type(t)),
        TypeRef::QueueResult(_) => "QueueResult".to_string(),
        TypeRef::Asset(_) => "Asset".to_string(),
        TypeRef::RequestHeaders(_) => "RequestHeaders".to_string(),
        TypeRef::RequestQuery(_) => "RequestQuery".to_string(),
        TypeRef::RequestCookies(_) => "RequestCookies".to_string(),
        TypeRef::TokenClaims(_) => "TokenClaims".to_string(),
        TypeRef::BoundaryRejection(_) => "BoundaryRejection".to_string(),
        TypeRef::List(t, _) => format!("List[{}]", canon_type(t)),
        TypeRef::Set(t, _) => format!("Set[{}]", canon_type(t)),
        TypeRef::Map(k, v, _) => format!("Map[{}, {}]", canon_type(k), canon_type(v)),
        TypeRef::Query(t, _) => format!("Query[{}]", canon_type(t)),
        TypeRef::Stream(t, _) => format!("Stream[{}]", canon_type(t)),
        TypeRef::Connection(t, _) => format!("Connection[{}]", canon_type(t)),
        TypeRef::History(t, _) => format!("History[{}]", canon_type(t)),
        TypeRef::ValidationError(_) => "ValidationError".to_string(),
        TypeRef::DecodeError(_) => "DecodeError".to_string(),
        TypeRef::Unit(_) => "()".to_string(),
        TypeRef::Fn(params, ret, _) => format!(
            "({}) -> {}",
            params.iter().map(canon_type).collect::<Vec<_>>().join(", "),
            canon_type(ret)
        ),
        TypeRef::App { name, args, .. } => format!(
            "{}[{}]",
            name.name,
            args.iter().map(canon_type).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// The outcome of reconciling one event against its (possibly absent)
/// registry entry.
enum Reconciled {
    /// No prior entry: baseline silently at `declared` (the event's current
    /// `@schema(N)`, or `1`).
    Baseline { fields: Vec<FieldShape> },
    /// Shape unchanged since the stored entry.
    Unchanged {
        fields: Vec<FieldShape>,
        stored: i64,
    },
    /// Every added field carries a default; nothing removed or retyped.
    Additive {
        fields: Vec<FieldShape>,
        bumped: i64,
    },
    /// A field was removed, retyped, added without a default, or lost a
    /// default it previously had.
    NonAdditive {
        removed: Vec<String>,
        retyped: Vec<String>,
        added_without_default: Vec<String>,
        lost_default: Vec<String>,
    },
}

/// #4523, per field: a recorded field written before the lock recorded paths takes them from the
/// unchanged declaration, matched by name and type, so the next change inside its record is judged
/// path by path. Nothing is invented (the structure is the same, and defaults were never
/// recorded), and a field whose paths are already recorded is never touched, so a later change to
/// the walk cannot rewrite history. A field whose type changed keeps none, and is a retype as before.
fn backfill_event_paths(stored: &mut [FieldShape], current: &[FieldShape]) {
    for f in stored.iter_mut().filter(|f| f.paths.is_empty()) {
        if let Some(c) = current.iter().find(|c| c.name == f.name && c.ty == f.ty) {
            f.paths = c.paths.clone();
        }
    }
}

fn reconcile_one(current: &[FieldShape], stored: Option<&EventEntry>, renamed: bool) -> Reconciled {
    let Some(stored) = stored else {
        return Reconciled::Baseline {
            fields: current.to_vec(),
        };
    };
    if same_wire_shape(current, &stored.fields) {
        // #3793: a rename leaves every shape equal once the recorded field is renamed, but it
        // is a change: the new build reads the old key, and the lock records the step.
        if renamed {
            return Reconciled::Additive {
                fields: current.to_vec(),
                bumped: stored.schema + 1,
            };
        }
        return Reconciled::Unchanged {
            fields: current.to_vec(),
            stored: stored.schema,
        };
    }

    fn by_name(fields: &[FieldShape]) -> BTreeMap<&str, &FieldShape> {
        fields.iter().map(|f| (f.name.as_str(), f)).collect()
    }
    let old = by_name(&stored.fields);
    let new = by_name(current);

    let removed: Vec<String> = old
        .keys()
        .filter(|n| !new.contains_key(*n))
        .map(|n| n.to_string())
        .collect();
    // #4523: a field recorded with paths is judged by them (a removed or retyped nested field, a
    // nested field added without a default, a lost default, a renamed wire key without `replaces`
    // are each a problem), and a record type is not part of what a payload carries: the wire holds
    // its fields, not its name. A field with none is judged by its type, as before.
    let by_paths = |old_field: &FieldShape, new_field: &FieldShape| {
        // A field that once reached a record or a sum and no longer does has lost every
        // recorded position, which `compare_paths` reports as removed.
        (!old_field.paths.is_empty()).then(|| compare_paths(&old_field.paths, &new_field.paths))
    };
    let retyped: Vec<String> = old
        .iter()
        .filter_map(|(n, old_field)| {
            let new_field = new.get(n)?;
            match by_paths(old_field, new_field) {
                Some(change) if change.problems.is_empty() => None,
                Some(change) => Some(format!("{n} ({})", change.problems.join(", "))),
                None => (new_field.ty != old_field.ty).then(|| n.to_string()),
            }
        })
        .collect();
    let added_without_default: Vec<String> = new
        .iter()
        .filter(|(n, f)| !old.contains_key(*n) && !f.default)
        .map(|(n, _)| n.to_string())
        .collect();
    // A field present in both, same type, that had a default and no longer
    // does: an older wire event that omitted this key (relying on the
    // default) can no longer decode — the same forward-compatibility break
    // as a field added without one, just approached from the other side.
    let lost_default: Vec<String> = old
        .iter()
        .filter_map(|(n, old_field)| {
            new.get(n).filter(|new_field| {
                new_field.ty == old_field.ty && old_field.default && !new_field.default
            })
        })
        .map(|f| f.name.clone())
        .collect();

    if removed.is_empty()
        && retyped.is_empty()
        && added_without_default.is_empty()
        && lost_default.is_empty()
    {
        Reconciled::Additive {
            fields: current.to_vec(),
            bumped: stored.schema + 1,
        }
    } else {
        Reconciled::NonAdditive {
            removed,
            retyped,
            lost_default,
            added_without_default,
        }
    }
}

/// Whether `current` is `stored` as far as the wire is concerned: equal, except that a field
/// with recorded paths on both sides, and equal ones, may carry another type name (#4523: the wire
/// holds a record's fields, not its name).
fn same_wire_shape(current: &[FieldShape], stored: &[FieldShape]) -> bool {
    current.len() == stored.len()
        && current.iter().zip(stored).all(|(c, s)| {
            c == s
                || (!c.paths.is_empty()
                    && FieldShape {
                        ty: s.ty.clone(),
                        ..c.clone()
                    } == *s)
        })
}

/// #4523: the changes inside the records of fields both shapes have, in the diagnostic's words:
/// what a nested path added, a sum gained, or a `replaces` renamed. Empty when there are none.
fn nested_change_parts(stored: &[FieldShape], current: &[FieldShape]) -> Vec<String> {
    let mut parts = Vec::new();
    for old in stored.iter().filter(|f| !f.paths.is_empty()) {
        let Some(new) = current.iter().find(|f| f.name == old.name) else {
            continue;
        };
        let change = compare_paths(&old.paths, &new.paths);
        for (label, list) in [
            ("added with a default", &change.added),
            ("gained a default", &change.gained),
            ("variant(s) added", &change.variants),
        ] {
            if !list.is_empty() {
                parts.push(format!("`{}`: {label}: {}", old.name, list.join(", ")));
            }
        }
        if !change.renamed.is_empty() {
            parts.push(format!("`{}`: renamed in place", old.name));
        }
    }
    parts
}

/// Reconcile every event across every unit against the given registry.
/// Returns the updated registry document and the effective schema version
/// for each event, keyed the same way as the document itself
/// (`<unit>.<EventName>`). Diagnostics for a mismatched `@schema(N)` or a
/// non-additive change are pushed onto `errors`.
pub fn reconcile(
    existing: &SchemaRegistry,
    (unit_tables, unit_uses): (
        &std::collections::HashMap<String, UnitTable>,
        &std::collections::HashMap<String, Vec<String>>,
    ),
    errors: &mut Vec<CompileError>,
) -> (SchemaRegistry, std::collections::HashMap<String, i64>) {
    let mut updated = SchemaRegistry::new();
    let mut effective = std::collections::HashMap::new();

    let mut units: Vec<_> = unit_tables.iter().collect();
    units.sort_by_key(|(name, _)| *name);

    for (unit_name, table) in units {
        let mut events: Vec<_> = table.events.iter().collect();
        events.sort_by_key(|(name, _)| *name);
        // #4523: an event field of a record type is locked by path, and the record may come from a
        // unit this one uses.
        let types = crate::symbols::combined_types_for(unit_name, unit_tables, unit_uses);
        for (event_name, event) in events {
            let key = format!("{unit_name}.{event_name}");
            let mut fields = snapshot(event, &types);
            // #3793: a `replaces` clause renames the recorded field before the comparison, so a
            // rename on its own is additive and one beside another change is judged by that
            // change.
            let mut renamed = false;
            let stored_view = existing.get(&key).map(|entry| {
                let (mut view, plan) = crate::rename_plan::event_view(&mut fields, entry);
                backfill_event_paths(&mut view.fields, &fields);
                errors.extend(crate::rename_plan::event_errors(&plan, event, &key));
                renamed = !plan.applied.is_empty();
                view
            });
            let declared = event.schema_version();
            let annotation_span = event
                .annotations
                .iter()
                .find(|a| a.name.name == "schema")
                .map(|a| a.span);
            let has_annotation = annotation_span.is_some();

            let (effective_version, entry) =
                match reconcile_one(&fields, stored_view.as_ref(), renamed) {
                    Reconciled::Baseline { fields } => (
                        declared,
                        EventEntry {
                            schema: declared,
                            fields,
                        },
                    ),
                    Reconciled::Unchanged { fields, stored } => {
                        if has_annotation && declared != stored {
                            errors.push(mismatch_error(
                                event_name,
                                annotation_span.unwrap(),
                                declared,
                                stored,
                            ));
                        }
                        (
                            stored,
                            EventEntry {
                                schema: stored,
                                fields,
                            },
                        )
                    }
                    Reconciled::Additive { fields, bumped } => {
                        if has_annotation && declared != bumped {
                            errors.push(mismatch_error(
                                event_name,
                                annotation_span.unwrap(),
                                declared,
                                bumped,
                            ));
                        }
                        (
                            bumped,
                            EventEntry {
                                schema: bumped,
                                fields,
                            },
                        )
                    }
                    Reconciled::NonAdditive {
                        removed,
                        retyped,
                        added_without_default,
                        lost_default,
                    } => {
                        errors.push(non_additive_error(
                            event,
                            event_name,
                            &removed,
                            &retyped,
                            &added_without_default,
                            &lost_default,
                        ));
                        // Keep the old entry as-is: a build that fails here
                        // must not perturb the registry (`compile_project`
                        // skips the write on any error too — this just keeps
                        // the in-memory document consistent with that).
                        let old = existing
                            .get(&key)
                            .expect("a NonAdditive verdict only fires against a stored entry")
                            .clone();
                        (old.schema, old)
                    }
                };

            effective.insert(key.clone(), effective_version);
            updated.insert(key, entry);
        }
    }

    (updated, effective)
}

fn mismatch_error(
    event_name: &str,
    span: bynk_syntax::span::Span,
    declared: i64,
    computed: i64,
) -> CompileError {
    CompileError::new(
        "bynk.event.schema_version_mismatch",
        span,
        format!(
            "`{event_name}`'s `@schema({declared})` disagrees with the schema \
             registry, which computes version {computed} from the event's \
             build history"
        ),
    )
    .with_note(format!(
        "update the annotation to `@schema({computed})`, or remove it to let \
         the compiler track the version automatically"
    ))
}

/// The clauses of a non-additive event change, as the diagnostic and the
/// contract diff (#2467) both word them.
fn describe_non_additive_event(
    removed: &[String],
    retyped: &[String],
    added_without_default: &[String],
    lost_default: &[String],
) -> String {
    let mut parts = Vec::new();
    let (retyped, nested_added) = split_added_without_default(retyped);
    let added_without_default: Vec<String> = added_without_default
        .iter()
        .cloned()
        .chain(nested_added)
        .collect();
    if !removed.is_empty() {
        parts.push(format!("field(s) removed: {}", removed.join(", ")));
    }
    if !retyped.is_empty() {
        parts.push(format!("field(s) retyped: {}", retyped.join(", ")));
    }
    if !added_without_default.is_empty() {
        parts.push(format!(
            "field(s) added without a default: {}",
            added_without_default.join(", ")
        ));
    }
    if !lost_default.is_empty() {
        parts.push(format!(
            "field(s) lost their default: {}",
            lost_default.join(", ")
        ));
    }
    parts.join("; ")
}

fn non_additive_error(
    event: &EventDecl,
    event_name: &str,
    removed: &[String],
    retyped: &[String],
    added_without_default: &[String],
    lost_default: &[String],
) -> CompileError {
    let parts = describe_non_additive_event(removed, retyped, added_without_default, lost_default);
    CompileError::new(
        "bynk.event.non_additive_schema_change",
        event.span,
        format!(
            "`{event_name}` changed in a way the schema registry cannot \
             evolve additively — {parts}"
        ),
    )
    .with_note(
        "an additive change adds only fields that carry a default; give a \
         breaking change a new event type name instead",
    )
}

// ---------------------------------------------------------------------------
// State-migrations S0 (#2204; the retired track's summary in
// `design/archive/retired-tracks.md`, §3.1, §3.4): the agent-state half of the
// registry. Every agent class's stored shape is
// recorded per version under `[agents]`, and a change deployed data cannot be
// read through is refused here, before it can orphan anything.
// ---------------------------------------------------------------------------

/// The stored shape of one agent class: one [`StoreShape`] per `store` field,
/// sorted by name (stored state is a JSON object, so order is invisible).
/// Each type is rendered twice by `contract.rs`'s canonical walk (track
/// §3.1, #2204 Decision A): structurally, and with refinements.
/// The shapes the lock would record for `agent`'s `store` fields now, sorted by name (#3794: the
/// editor's migration-step action compares them with a locked version).
pub fn agent_snapshot(
    agent: &AgentDecl,
    types: &std::collections::HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
) -> Vec<StoreShape> {
    let mut fields: Vec<StoreShape> = agent
        .store_fields
        .iter()
        .map(|f| {
            let (structure, full): (Vec<String>, Vec<String>) = f
                .kind
                .args
                .iter()
                .map(|a| crate::contract::canon_storage_type(a, types))
                .unzip();
            // #2676 (Decision B): one argument roots its paths at the
            // field's name; a kind with several (`Map[K, V]`) numbers them.
            let args = &f.kind.args;
            let paths = args
                .iter()
                .enumerate()
                .flat_map(|(i, a)| {
                    let root = if args.len() == 1 {
                        f.name.name.clone()
                    } else {
                        format!("{}#{i}", f.name.name)
                    };
                    crate::contract::storage_paths(a, &root, types)
                })
                .map(|p| PathShape {
                    refinement: if p.full == p.structure {
                        String::new()
                    } else {
                        p.full
                    },
                    path: p.path,
                    ty: p.structure,
                    default: p.default,
                    renamed_from: p.renamed_from,
                })
                .collect();
            StoreShape {
                name: f.name.name.clone(),
                kind: f.kind.head.name.clone(),
                ty: structure.join(", "),
                refinement: full.join(", "),
                paths,
                renamed_from: f.replaces.iter().map(|o| o.name.clone()).collect(),
            }
        })
        .collect();
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    fields
}

/// #5157, #5192: stamp each unit's table with the schema history the lock records of its agent
/// classes, which a typed `seed` is checked against. `None` for a build that read no lock (so the seed is
/// not checked against an absent history); `Some` once a lock was consulted, empty for a unit with no
/// recorded class. A lock key is `<unit>.<Agent>`, and a unit's name has dots of its own, so the class is
/// the last segment. Shared by the build and the editor's analysis, so both report the same diagnostics.
pub fn stamp_agent_locks(
    unit_tables: &mut std::collections::HashMap<String, crate::symbols::UnitTable>,
    lock: Option<&bynk_project::schema_registry::SchemaRegistry>,
) {
    type Histories = std::collections::HashMap<String, bynk_project::schema_registry::AgentEntry>;
    let mut by_unit: std::collections::HashMap<String, Histories> =
        std::collections::HashMap::new();
    for (key, entry) in lock.into_iter().flat_map(|l| l.agents()) {
        if let Some((unit, class)) = key.rsplit_once('.') {
            by_unit
                .entry(unit.to_string())
                .or_default()
                .insert(class.to_string(), entry.clone());
        }
    }
    for (name, table) in unit_tables.iter_mut() {
        table.agent_locks = lock
            .is_some()
            .then(|| std::sync::Arc::new(by_unit.remove(name).unwrap_or_default()));
    }
}

/// The editor's analysis stamps the lock's agent histories before it checks the suites, as a build does
/// (#5192): `lock` is the reconciled registry the analysis read, `None` where it read none.
pub fn with_agent_locks(
    mut unit_tables: std::collections::HashMap<String, crate::symbols::UnitTable>,
    lock: Option<&(
        bynk_project::schema_registry::SchemaRegistry,
        bynk_project::schema_registry::SchemaRegistry,
    )>,
) -> std::collections::HashMap<String, crate::symbols::UnitTable> {
    stamp_agent_locks(&mut unit_tables, lock.map(|(_, updated)| updated));
    unit_tables
}

/// How one agent class's live shape relates to its recorded current shape.
#[derive(Debug, PartialEq, Eq)]
enum AgentChange {
    Unchanged,
    /// Fields added, record fields added with a default inside a stored value
    /// (#2676), and/or refinements changed with the structure intact.
    Additive {
        refined: Vec<String>,
        /// #2676: what changed inside a stored value, path by path
        /// ("prefs.size added with a default").
        nested: Vec<String>,
    },
    NonAdditive {
        removed: Vec<String>,
        added: Vec<String>,
        /// A retyped field, with the paths that broke when the lock recorded
        /// them (`prefs (prefs.size added without a default)`).
        retyped: Vec<String>,
        rekinded: Vec<String>,
        /// #2676 (Decision C): a field was retyped against a snapshot written
        /// before the lock recorded paths, so the change could not be judged
        /// path by path.
        unrecorded: bool,
    },
}

/// #2676 (Decision C), per field: a stored field written before the lock
/// recorded paths (`paths.is_empty()`) takes them from the unchanged
/// declaration, matched by name, so the next change can be judged path by
/// path. The structure is the same and defaults were never recorded, so
/// nothing is invented. A field whose paths are already recorded is never
/// touched, so a later classifier change cannot silently rewrite history.
fn backfill_paths(stored: &mut [StoreShape], current: &[StoreShape]) {
    for f in stored.iter_mut().filter(|f| f.paths.is_empty()) {
        if let Some(c) = current.iter().find(|c| c.name == f.name) {
            f.paths = c.paths.clone();
        }
    }
}

/// `agent New replaces Old`, applied by this build, is remembered on the entry.
fn remember_class_rename(entry: &mut AgentEntry, old: Option<String>) {
    if let Some(old) = old
        && !entry.renamed_from.contains(&old)
    {
        entry.renamed_from.push(old);
    }
}

fn classify_agent_change(current: &[StoreShape], stored: &[StoreShape]) -> AgentChange {
    if current == stored {
        return AgentChange::Unchanged;
    }
    let old: BTreeMap<&str, &StoreShape> = stored.iter().map(|f| (f.name.as_str(), f)).collect();
    let new: BTreeMap<&str, &StoreShape> = current.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut removed = Vec::new();
    let mut retyped = Vec::new();
    let mut rekinded = Vec::new();
    let mut refined = Vec::new();
    let mut nested = Vec::new();
    let mut unrecorded = false;
    for (name, o) in &old {
        let Some(n) = new.get(name) else {
            removed.push(name.to_string());
            continue;
        };
        if n.kind != o.kind {
            rekinded.push(name.to_string());
            continue;
        }
        if o.paths.is_empty() {
            // Decision C: no recorded paths, so only the strings can be
            // compared, as before #2676. An unchanged one is backfilled by the
            // reconcile.
            if n.ty != o.ty {
                retyped.push(name.to_string());
                unrecorded = true;
            } else if n.refinement != o.refinement {
                refined.push(name.to_string());
            }
            continue;
        }
        let paths = compare_paths(&o.paths, &n.paths);
        if !paths.problems.is_empty() {
            retyped.push(format!("{name} ({})", paths.problems.join(", ")));
            continue;
        }
        if n.ty != o.ty
            && paths.added.is_empty()
            && paths.variants.is_empty()
            && paths.renamed.is_empty()
        {
            // The strings differ but no path explains it: never guess.
            retyped.push(name.to_string());
            continue;
        }
        nested.extend(
            paths
                .added
                .iter()
                .map(|p| format!("{p} added with a default")),
        );
        nested.extend(paths.gained.iter().map(|p| format!("{p} gained a default")));
        nested.extend(paths.variants.iter().map(|p| format!("{p} variant added")));
        nested.extend(paths.renamed.iter().map(|r| format!("{r} renamed")));
        // The whole-value strings differ whenever a field is added, so a
        // refinement change is read position by position.
        if paths.refined {
            refined.push(name.to_string());
        }
    }
    let added: Vec<String> = new
        .keys()
        .filter(|n| !old.contains_key(*n))
        .map(|n| n.to_string())
        .collect();
    if !removed.is_empty() || !retyped.is_empty() || !rekinded.is_empty() {
        return AgentChange::NonAdditive {
            removed,
            added,
            retyped,
            rekinded,
            unrecorded,
        };
    }
    if added.is_empty() && refined.is_empty() && nested.is_empty() {
        // Equal but for paths a pre-#2676 snapshot never recorded.
        return AgentChange::Unchanged;
    }
    AgentChange::Additive { refined, nested }
}

/// #3793: [`classify_agent_change_keyed`] after the live fields' `replaces` clauses rename the
/// recorded ones, so a rename on its own is additive and one beside another change is judged by
/// that change. The rename is returned for what the caller still needs of it.
fn classify_renamed(
    agent: &AgentDecl,
    types: &std::collections::HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
    key: &str,
    current: &mut [StoreShape],
    recorded: &[StoreShape],
    errors: &mut Vec<CompileError>,
) -> (AgentChange, crate::rename_plan::StoreRename) {
    let rename = crate::rename_plan::store_rename(current, recorded, agent, key, errors);
    let change = classify_agent_change_keyed(current, &rename.view, &key_roots(agent, types));
    let change = match change {
        AgentChange::Unchanged if rename.renamed => AgentChange::Additive {
            refined: Vec::new(),
            nested: Vec::new(),
        },
        other => other,
    };
    (change, rename)
}

/// #4037: the path roots of an agent's store *key positions*: a `Map`'s or `Cache`'s key
/// (`field#0`), a `Set`'s element (`field`), and the subtree of an `@indexed(by:)` field whose type
/// is not a scalar (`field#1.by`). A composite key's canonical encoding is the stored key, so
/// anything added beneath one of these changes the encoding of every key already stored.
fn key_roots(
    agent: &AgentDecl,
    types: &std::collections::HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
) -> Vec<String> {
    let mut roots = Vec::new();
    for f in &agent.store_fields {
        let name = &f.name.name;
        match f.kind.head.name.as_str() {
            "Map" | "Cache" => roots.push(format!("{name}#0")),
            "Set" => roots.push(name.clone()),
            _ => continue,
        }
        let Some(bynk_syntax::ast::TypeRef::Named(value)) = f.kind.args.get(1) else {
            continue;
        };
        let Some(bynk_syntax::ast::TypeBody::Record(record)) =
            types.get(&value.name).map(|d| &d.body)
        else {
            continue;
        };
        for by in f
            .annotations
            .iter()
            .filter(|an| matches!(an.name.name.as_str(), "indexed" | "unique"))
            .flat_map(|an| &an.args)
            .filter_map(|arg| match &arg.value.kind {
                bynk_syntax::ast::ExprKind::Ident(id) => Some(&id.name),
                _ => None,
            })
        {
            if let Some(rf) = record.fields.iter().find(|rf| &rf.name.name == by)
                && !crate::context_checks::type_ref_is_scalar_store_key(&rf.type_ref, types)
            {
                roots.push(format!("{name}#1.{by}"));
            }
        }
    }
    roots
}

/// [`classify_agent_change`], with #4037's rule: a record field added with a default is additive
/// anywhere else, but beneath a key position (see [`key_roots`]) it changes the canonical encoding
/// of every stored key, so every existing entry would become unreachable. A new sum variant stays
/// additive: no stored key names it.
fn classify_agent_change_keyed(
    current: &[StoreShape],
    stored: &[StoreShape],
    roots: &[String],
) -> AgentChange {
    let change = classify_agent_change(current, stored);
    let AgentChange::Additive { nested, .. } = &change else {
        return change;
    };
    // A rename (#4483) beneath a key is the same hazard: the key's canonical encoding names the
    // field, so every stored key would change. `nested` records it as `old → new renamed`.
    let under_key: Vec<String> = nested
        .iter()
        .filter_map(|n| {
            n.strip_suffix(" added with a default")
                .map(|p| (p, "added"))
                .or_else(|| {
                    let renamed = n.strip_suffix(" renamed")?;
                    Some((
                        renamed.split_once(" → ").map_or(renamed, |(_, new)| new),
                        "renamed",
                    ))
                })
        })
        .filter(|(p, _)| roots.iter().any(|r| is_under(p, r)))
        .map(|(p, what)| {
            format!("{p} ({what} beneath a key: it would change every stored key's encoding)")
        })
        .collect();
    if under_key.is_empty() {
        return change;
    }
    AgentChange::NonAdditive {
        removed: Vec::new(),
        added: Vec::new(),
        retyped: under_key,
        rekinded: Vec::new(),
        unrecorded: false,
    }
}

/// #2676: how one stored field's recorded paths relate to its live ones.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PathChange {
    /// What makes the change non-additive, one clause per path.
    pub(crate) problems: Vec<String>,
    /// The topmost new paths, each a record field that declares a default.
    pub(crate) added: Vec<String>,
    /// Existing record fields that gained a default.
    gained: Vec<String>,
    /// #2691: the topmost new sum variants. No stored value names one, so each
    /// is additive, payload fields included.
    pub(crate) variants: Vec<String>,
    /// Whether a position both shapes have changed its predicates only.
    refined: bool,
    /// #4483: each recorded record field a `replaces` renamed, as `old → new`. The stored value
    /// is read under the new name, so it is additive, as a top-level rename is.
    pub(crate) renamed: Vec<String>,
}

/// #2676 (Decisions A and E). Every recorded path must still exist with the
/// same shallow structure, and must not lose its default (a record stored
/// before the field existed would no longer decode). Every new path must sit
/// under a new record field that declares a default: that field is absent from
/// every stored record and decodes to its default, and whatever lies beneath it
/// comes with it. Anything else (a removed or retyped position, a field added
/// without a default) is a problem. A new sum variant is additive (#2691): a
/// value stored before it cannot name it, and a newer record is stopped on
/// rollback by the `__v` marker.
pub(crate) fn compare_paths(stored: &[PathShape], live: &[PathShape]) -> PathChange {
    let (stored, renamed) = apply_field_renames(stored, live);
    let old: BTreeMap<&str, &PathShape> = stored.iter().map(|p| (p.path.as_str(), p)).collect();
    let new: BTreeMap<&str, &PathShape> = live.iter().map(|p| (p.path.as_str(), p)).collect();
    let mut change = PathChange {
        renamed,
        ..PathChange::default()
    };
    for (path, o) in &old {
        match new.get(path) {
            None => change.problems.push(format!("{path} removed")),
            Some(n) if n.ty != o.ty => change.problems.push(format!("{path} retyped")),
            Some(n) if o.default && !n.default => {
                change.problems.push(format!("{path} lost its default"));
            }
            Some(n) => {
                if !o.default && n.default {
                    change.gained.push(path.to_string());
                }
                if path_refinement(n) != path_refinement(o) {
                    change.refined = true;
                }
            }
        }
    }
    let fresh: Vec<&str> = new
        .keys()
        .copied()
        .filter(|p| !old.contains_key(p))
        .collect();
    for path in &fresh {
        // Only the topmost new position is judged; what lies under it comes
        // with it.
        if fresh.iter().any(|q| q != path && is_under(path, q)) {
            continue;
        }
        let node = new[path];
        if node.default {
            change.added.push(path.to_string());
        } else if node.ty == "variant" {
            change.variants.push(path.to_string());
        } else {
            change
                .problems
                .push(format!("{path} added without a default"));
        }
    }
    change
}

/// #4483: the recorded paths with each live record field's `replaces` applied, so a rename inside
/// a stored record is compared like a top-level one. A live field that declares `replaces old`
/// takes the recorded position `old` beside it, and everything beneath, when the recorded paths
/// hold `old` and not the new name, and the live ones no longer hold `old` (a field kept beside
/// the one that replaces it is two fields, and is judged as such). Shallower renames apply
/// first, so a field renamed inside a renamed record is found under its new parent. Returns the
/// renames made, as `old → new`.
fn apply_field_renames(stored: &[PathShape], live: &[PathShape]) -> (Vec<PathShape>, Vec<String>) {
    let mut paths = stored.to_vec();
    let mut made = Vec::new();
    let mut renames: Vec<(&str, &str)> = live
        .iter()
        .filter_map(|p| Some((p.path.as_str(), p.renamed_from.as_deref()?)))
        .collect();
    renames.sort_by_key(|(path, _)| path.len());
    for (new, old_name) in renames {
        let Some((parent, _)) = new.rsplit_once('.') else {
            continue;
        };
        let old = format!("{parent}.{old_name}");
        let holds = |paths: &[PathShape], p: &str| paths.iter().any(|s| s.path == p);
        if !holds(&paths, &old) || holds(&paths, new) || holds(live, &old) {
            continue;
        }
        for p in &mut paths {
            if p.path == old || is_under(&p.path, &old) {
                p.path = format!("{new}{}", &p.path[old.len()..]);
            }
        }
        made.push(format!("{old} → {new}"));
    }
    (paths, made)
}

/// A path's rendering with predicates kept (recorded only where it differs from
/// its structure).
fn path_refinement(p: &PathShape) -> &str {
    if p.refinement.is_empty() {
        &p.ty
    } else {
        &p.refinement
    }
}

/// Whether `path` lies strictly beneath `ancestor`: it extends it at a segment
/// boundary (`prefs.size` is under `prefs`, `prefs.sizes` is not under
/// `prefs.size`).
fn is_under(path: &str, ancestor: &str) -> bool {
    path.strip_prefix(ancestor)
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| matches!(c, '.' | '[' | '?' | '{' | '|' | '#'))
}

/// The rename the author most likely made, when it is unambiguous: exactly
/// one removed field and exactly one added field share a storage kind and a
/// structure, and neither matches any other candidate. Never applied — only
/// named in the diagnostic's help (track §3.4: a pairing is never guessed).
fn unambiguous_rename<'a>(
    removed: &'a [String],
    added: &'a [String],
    stored: &[StoreShape],
    current: &[StoreShape],
) -> RenameHint<'a> {
    let shape_of = |fields: &[StoreShape], name: &str| {
        fields
            .iter()
            .find(|f| f.name == name)
            .map(|f| (f.kind.clone(), f.ty.clone()))
    };
    let mut pairs = Vec::new();
    let mut ambiguous = false;
    for r in removed {
        let r_shape = shape_of(stored, r);
        let candidates: Vec<&String> = added
            .iter()
            .filter(|a| shape_of(current, a) == r_shape)
            .collect();
        match candidates.as_slice() {
            [] => {}
            [a] => {
                let rivals = removed
                    .iter()
                    .filter(|other| shape_of(stored, other) == r_shape)
                    .count();
                if rivals == 1 {
                    pairs.push((r.as_str(), a.as_str()));
                } else {
                    ambiguous = true;
                }
            }
            _ => ambiguous = true,
        }
    }
    match (ambiguous, pairs.as_slice()) {
        (true, _) => RenameHint::Ambiguous,
        (false, [one]) => RenameHint::One(one.0, one.1),
        _ => RenameHint::None,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RenameHint<'a> {
    None,
    One(&'a str, &'a str),
    Ambiguous,
}

/// The way past a refusal until the migration slices land (#2204 Decision C).
/// The toolchain cannot know whether a class was ever deployed — the deploy
/// ledger records no Durable Object classes (ADR 0194 D1, ADR 0443) — so the
/// note asks the author.
fn never_deployed_note(key: &str) -> String {
    format!(
        "if this class was never deployed, delete its `[agents.\"{key}\"]` entry from \
         `bynk.schema.lock` to record the new shape as a fresh baseline; if it was deployed, \
         widen rather than narrow, or stage the change through a new field (ADR 0124 D3), or \
         declare a `migrate from N` step that carries the old data forward"
    )
}

/// The two facts the emitter needs to stamp and check an agent's stored
/// state (state-migrations S1, #2211 Decision B): the class's lock `version`,
/// and the oldest stored version it reads forward without a migration step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentVersions {
    pub version: i64,
    pub oldest_readable: i64,
    /// State-migrations S2 (#2224 Decision C): each valid `migrate from N`
    /// step, sorted by `N`.
    pub steps: Vec<MigrationStep>,
    /// #3793: each `(old, new)` pair a `store` field's `replaces` asks loading to read: a record
    /// stored under `old` is read as `new`. Only the names a retained stored version still uses.
    pub renames: Vec<(String, String)>,
    /// #5733: the timers the agent used to declare. An instance may still have one pending, which is
    /// dropped when it falls due.
    pub removed_timers: Vec<String>,
}

/// What the emitter needs to run one `migrate from N` step (#2224 Decision D).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationStep {
    /// The stored versions the step covers: `from` and every older version,
    /// down to `lo`, whose path to `from` is entirely additive (Decision C).
    pub lo: i64,
    pub from: i64,
    /// Version `from`'s fields the current shape keeps with the same
    /// structure: carried over as they are.
    pub carried: Vec<String>,
    /// Every field version `from` recorded: a stored key outside this set
    /// (and `__v`) is an unknown key, kept rather than dropped.
    pub known: Vec<String>,
    /// The old type's `Map[K, V]` fields that read a store `Map` (persisted as
    /// a `Record`), rather than a `Cell` holding a map value.
    pub store_maps: Vec<String>,
    /// #5732: each `(old, new)` pair a `replaces` renamed in a version up to `from`. The step
    /// reads version `from`'s names, so a record from an older covered version has these applied
    /// before the step runs.
    pub renames: Vec<(String, String)>,
}

/// The renames a record from a version before `shape` needs before it reads as `shape`'s: every
/// earlier name each field has had, most recent first. A name `shape` itself records is that field,
/// not an earlier name of another.
fn renames_into(shape: &AgentShape) -> Vec<(String, String)> {
    let recorded = |name: &String| shape.fields.iter().any(|f| &f.name == name);
    shape
        .fields
        .iter()
        .flat_map(|f| {
            f.renamed_from
                .iter()
                .filter(|old| !recorded(old))
                .map(|old| (old.clone(), f.name.clone()))
        })
        .collect()
}

/// The storage kinds a migration step can neither read nor assign: they have
/// no value type (#2224 Decision A).
fn kind_has_no_value(kind: &str) -> bool {
    matches!(kind, "Set" | "Log" | "Cache")
}

/// The fields a step reads off its `old` parameter (`old.f` in its body).
fn step_reads(step: &MigrateDecl) -> std::collections::BTreeSet<String> {
    fn walk(e: &Expr, old: &str, out: &mut std::collections::BTreeSet<String>) {
        if let ExprKind::FieldAccess { receiver, field } = &e.kind
            && matches!(&receiver.kind, ExprKind::Ident(id) if id.name == old)
        {
            out.insert(field.name.clone());
        }
        for c in bynk_syntax::ast::expr_children(e) {
            walk(c, old, out);
        }
    }
    let mut out = std::collections::BTreeSet::new();
    if let Some(old) = &step.old {
        for item in &step.items {
            match item {
                MigrateItem::Let(l) => walk(&l.value, &old.name.name, &mut out),
                MigrateItem::Assign(a) => walk(&a.value, &old.name.name, &mut out),
                MigrateItem::Drop(_) => {}
            }
        }
    }
    out
}

/// Check one `migrate from N` step against the lock (#2224 Decisions A, C): its
/// version is recorded and below the current one, each field of its old type
/// matches version N's recorded field on structure (refinement-only
/// differences warn), each `drop` names a real field, and it accounts for
/// every change from version N to the current shape. Returns whether it holds;
/// diagnostics go onto `errors`.
fn check_step(
    agent: &AgentDecl,
    step: &MigrateDecl,
    entry: &AgentEntry,
    current: &[StoreShape],
    types: &std::collections::HashMap<String, std::sync::Arc<bynk_syntax::ast::TypeDecl>>,
    errors: &mut Vec<CompileError>,
) -> Option<StepPlanParts> {
    let n = step.from;
    // State-migrations S4 (#2259 Decision G): a complete sweep raised the
    // floor past N. Versions are numbered contiguously from 1, so N was
    // recorded once, but no stored instance can hold it now: the step is dead
    // code, not an error. Its snapshot was dropped with the floor rise.
    if n >= 1 && n < entry.floor {
        errors.push(
            CompileError::new(
                "bynk.agent.migrate_below_floor",
                step.from_span,
                format!(
                    "`migrate from {n}`: agent `{}`'s floor is {}, so no stored instance can \
                     hold version {n}; this step can be deleted",
                    agent.name.name, entry.floor
                ),
            )
            .with_note("`bynk migrate sweep` raised the floor; the step emits nothing"),
        );
        return None;
    }
    let Some(snapshot) = entry
        .shape(n)
        .filter(|_| n >= entry.floor && n < entry.version)
    else {
        errors.push(
            CompileError::new(
                "bynk.agent.migrate_unknown_version",
                step.from_span,
                format!(
                    "`migrate from {n}`: the lock records agent `{}` at versions {}..={}, so a \
                     step can read a version from {} to {}",
                    agent.name.name,
                    entry.floor,
                    entry.version,
                    entry.floor,
                    entry.version - 1
                ),
            )
            .with_note("a step reads an older recorded version; the current version needs no step"),
        );
        return None;
    };
    let stored: BTreeMap<&str, &StoreShape> = snapshot
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();
    let now: BTreeMap<&str, &StoreShape> = current.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut ok = true;
    // The old type's fields that read a store `Map` (a `Record` on disk), as
    // opposed to a `Cell` holding a map value (already in its value wire form).
    let mut store_maps: Vec<String> = Vec::new();

    // The old type's fields against version N, on structure.
    if let Some(old) = &step.old
        && let TypeRef::Named(id) = &old.type_ref
        && let Some(decl) = types.get(&id.name)
        && let TypeBody::Record(r) = &decl.body
    {
        for f in &r.fields {
            // A `Map[K, V]` field names either a store `Map` of `K, V` or a
            // `Cell` whose value is a map: version N's recorded kind decides
            // (#2243 review). Every other type names a `Cell`.
            let recorded_kind = stored.get(f.name.name.as_str()).map(|s| s.kind.as_str());
            let (kind, ty, full) = match &f.type_ref {
                TypeRef::Map(k, v, _) if recorded_kind != Some("Cell") => {
                    let (ks, kf) = crate::contract::canon_storage_type(k, types);
                    let (vs, vf) = crate::contract::canon_storage_type(v, types);
                    ("Map", format!("{ks}, {vs}"), format!("{kf}, {vf}"))
                }
                other => {
                    let (s, full) = crate::contract::canon_storage_type(other, types);
                    ("Cell", s, full)
                }
            };
            if kind == "Map" {
                store_maps.push(f.name.name.clone());
            }
            match stored.get(f.name.name.as_str()) {
                Some(s) if s.kind == kind && s.ty == ty => {
                    if s.refinement != full {
                        errors.push(
                            CompileError::new(
                                "bynk.agent.refinement_changed",
                                f.span,
                                format!(
                                    "`{}.{}` differs from version {n}'s recorded field only in \
                                     its refinement",
                                    id.name, f.name.name
                                ),
                            )
                            .with_note(
                                "the step still reads the stored value; its output is validated \
                                 against the current type on load",
                            ),
                        );
                    }
                }
                Some(s) => {
                    ok = false;
                    errors.push(
                        CompileError::new(
                            "bynk.agent.migrate_shape_mismatch",
                            f.span,
                            format!(
                                "`{}.{}` is declared as `{kind}` of `{ty}`, but version {n} \
                                 recorded it as `{}` of `{}`",
                                id.name, f.name.name, s.kind, s.ty
                            ),
                        )
                        .with_note(
                            "declare the old field exactly as version N stored it, \
                             declaring a copy of any nested type that has changed since",
                        ),
                    );
                }
                None => {
                    ok = false;
                    errors.push(CompileError::new(
                        "bynk.agent.migrate_shape_mismatch",
                        f.span,
                        format!(
                            "`{}.{}`: agent `{}` had no field `{}` at version {n}",
                            id.name, f.name.name, agent.name.name, f.name.name
                        ),
                    ));
                }
            }
        }
    }

    let mut dropped = std::collections::BTreeSet::new();
    let mut assigned = std::collections::BTreeSet::new();
    for item in &step.items {
        match item {
            MigrateItem::Drop(d) => {
                let name = d.field.name.as_str();
                if !stored.contains_key(name) && !now.contains_key(name) {
                    ok = false;
                    errors.push(CompileError::new(
                        "bynk.agent.migrate_shape_mismatch",
                        d.field.span,
                        format!(
                            "`drop {name}`: agent `{}` has no field `{name}` at version {n} or now",
                            agent.name.name
                        ),
                    ));
                }
                dropped.insert(name.to_string());
            }
            MigrateItem::Assign(a) => {
                assigned.insert(a.target.name.clone());
            }
            MigrateItem::Let(_) => {}
        }
    }
    let reads = step_reads(step);

    // Coverage against the current shape (#2224 Decision C).
    let mut unread: Vec<String> = Vec::new();
    let mut unassigned: Vec<String> = Vec::new();
    for (name, s) in &stored {
        match now.get(name) {
            None => {
                if !reads.contains(*name) && !dropped.contains(*name) {
                    unread.push(name.to_string());
                }
            }
            Some(c) if c.kind != s.kind || c.ty != s.ty => {
                let no_value = kind_has_no_value(&c.kind) || kind_has_no_value(&s.kind);
                let covered = assigned.contains(*name) || (no_value && dropped.contains(*name));
                if !covered {
                    unassigned.push(name.to_string());
                }
            }
            Some(_) => {}
        }
    }
    if !unread.is_empty() || !unassigned.is_empty() {
        ok = false;
        let mut parts = Vec::new();
        if !unread.is_empty() {
            parts.push(format!(
                "removed field(s) neither read (`old.f`) nor dropped: {}",
                unread.join(", ")
            ));
        }
        if !unassigned.is_empty() {
            parts.push(format!(
                "changed field(s) not assigned: {}",
                unassigned.join(", ")
            ));
        }
        errors.push(
            CompileError::new(
                "bynk.agent.migrate_incomplete",
                step.keyword.merge(step.from_span),
                format!(
                    "`migrate from {n}` does not account for every change from version {n} to \
                     the current shape — {}",
                    parts.join("; ")
                ),
            )
            .with_note(
                "read a removed field through `old` or `drop` it; assign a changed field (a \
                 `Set`, `Log` or `Cache` field can only be dropped, which starts it afresh)",
            ),
        );
    }
    if !ok {
        return None;
    }
    let carried = stored
        .iter()
        .filter(|(name, s)| {
            now.get(*name)
                .is_some_and(|c| c.kind == s.kind && c.ty == s.ty)
        })
        .map(|(name, _)| name.to_string())
        .collect();
    let known = stored.keys().map(|n| n.to_string()).collect();
    Some(StepPlanParts {
        carried,
        known,
        store_maps,
    })
}

/// What a passing [`check_step`] hands to [`MigrationStep`].
#[derive(Debug, Clone, Default)]
struct StepPlanParts {
    carried: Vec<String>,
    known: Vec<String>,
    store_maps: Vec<String>,
}

/// Reconcile every agent class across every unit against `existing`, writing
/// each class's entry into `updated` (the document [`reconcile`] already
/// rebuilt for events). Diagnostics go onto `errors`; a refused change keeps
/// the class's stored entry untouched, as a refused event change does.
///
/// Returns each live class's [`AgentVersions`], keyed `<unit>.<Agent>`, read
/// from the *reconciled* entry — so a read-only `check`/`test` reports the
/// version the next build will record.
pub fn reconcile_agents(
    existing: &SchemaRegistry,
    updated: &mut SchemaRegistry,
    unit_tables: &std::collections::HashMap<String, UnitTable>,
    unit_uses: &std::collections::HashMap<String, Vec<String>>,
    errors: &mut Vec<CompileError>,
) -> std::collections::HashMap<String, AgentVersions> {
    let mut versions = std::collections::HashMap::new();
    let mut live = std::collections::BTreeSet::new();
    // State-migrations S3 (#2248, Decision C): recorded classes a declaration
    // accounts for — renamed away, or removed — so they are not reported
    // `class_removed` and are not carried forward under their old key.
    let mut accounted = std::collections::BTreeSet::new();
    let mut units: Vec<_> = unit_tables.iter().collect();
    units.sort_by_key(|(name, _)| *name);
    for (unit_name, table) in units {
        let types = crate::symbols::combined_types_for(unit_name, unit_tables, unit_uses);
        // A `removed agent` accounts for its recorded entry, which is dropped.
        // A name the lock doesn't record needs nothing: after the build that
        // drops it the lock can't tell "already removed" from "never
        // recorded", and Cloudflare treats a `deleted` tombstone for a
        // namespace that doesn't exist as stale, with no effect.
        for r in &table.removed_agents {
            let key = format!("{unit_name}.{}", r.name.name);
            if existing.get_agent(&key).is_some() {
                accounted.insert(key);
            }
        }
        let mut agents: Vec<_> = table.agents.iter().collect();
        agents.sort_by_key(|(name, _)| *name);
        for (agent_name, agent) in agents {
            let key = format!("{unit_name}.{agent_name}");
            live.insert(key.clone());
            let mut current = agent_snapshot(agent, &types);
            // The step that carries the stored version across this build's
            // non-additive change, when one is declared and checked here.
            let mut transition_step: Option<(i64, Option<StepPlanParts>)> = None;
            // State-migrations S3 (#2248, Decisions B, C): a rename takes the
            // old class's recorded history as this class's own.
            let mut history = existing.get_agent(&key);
            let mut renamed_now: Option<String> = None;
            if let Some(old) = &agent.replaces
                && !table.agents.contains_key(&old.name)
            {
                let old_key = format!("{unit_name}.{}", old.name);
                match (existing.get_agent(&old_key), history) {
                    // Already applied: an earlier build moved the entry here,
                    // and the declaration stays until Cloudflare reports its
                    // tombstone stale. `renamed_from` tells that apart from a
                    // mistyped old name (#2253 review).
                    (None, Some(h)) if h.renamed_from.contains(&old.name) => {}
                    (None, _) => errors.push(
                        CompileError::new(
                            "bynk.agent.replaces_unknown",
                            old.span,
                            format!(
                                "agent `{agent_name}` replaces `{}`, but `bynk.schema.lock` \
                                 records no class `{old_key}`",
                                old.name
                            ),
                        )
                        .with_note(
                            "a rename moves a recorded class's data and history; check the old \
                             name, and that it was built with this context",
                        ),
                    ),
                    (Some(_), Some(_)) => errors.push(
                        CompileError::new(
                            "bynk.agent.class_conflict",
                            agent.name.span,
                            format!(
                                "agent `{agent_name}` replaces `{}`, but `{key}` already has its \
                                 own recorded history",
                                old.name
                            ),
                        )
                        .with_note(
                            "renaming onto a recorded class would merge two histories (and \
                             Cloudflare refuses a rename onto an existing namespace)",
                        ),
                    ),
                    (Some(old_entry), None) => {
                        accounted.insert(old_key);
                        history = Some(old_entry);
                        renamed_now = Some(old.name.clone());
                    }
                }
            }
            // #3793: `replaces` clauses the lock records no name for (`None`: a baseline).
            let mut unrecorded: Option<Vec<String>> = None;
            let mut previous: Vec<StoreShape> = Vec::new(); // #4483: recorded before this build
            let entry = match history {
                None => AgentEntry {
                    version: 1,
                    floor: 1,
                    shapes: vec![AgentShape {
                        version: 1,
                        additive: false,
                        fields: current.clone(),
                    }],
                    renamed_from: Vec::new(),
                    timers: Vec::new(),
                },
                Some(stored_entry) => {
                    // `parse` refuses an entry whose `version` names no
                    // snapshot (`bynk.project.schema_registry_corrupt`), so
                    // there is always one to compare against.
                    let recorded = stored_entry
                        .current()
                        .map(|s| s.fields.as_slice())
                        .expect("a parsed agent entry has a snapshot at its version");
                    previous = recorded.to_vec();
                    let (change, rename) =
                        classify_renamed(agent, &types, &key, &mut current, recorded, errors);
                    unrecorded = Some(rename.unrecorded.clone());
                    match change {
                        AgentChange::Unchanged => {
                            // #2676 (Decision C): see `backfill_paths`.
                            let mut entry = stored_entry.clone();
                            let version = entry.version;
                            if let Some(snapshot) =
                                entry.shapes.iter_mut().find(|s| s.version == version)
                            {
                                backfill_paths(&mut snapshot.fields, &current);
                            }
                            entry
                        }
                        AgentChange::Additive { refined, .. } => {
                            for name in &refined {
                                errors.push(refinement_changed_warning(agent, name));
                            }
                            let mut next = stored_entry.clone();
                            next.version += 1;
                            next.shapes.push(AgentShape {
                                version: next.version,
                                additive: true,
                                fields: current.clone(),
                            });
                            next
                        }
                        AgentChange::NonAdditive {
                            removed,
                            added,
                            retyped,
                            rekinded,
                            unrecorded,
                        } => {
                            // State-migrations S2 (#2224 Decision C): a
                            // `migrate from <stored version>` step that checks
                            // against the lock carries the change.
                            let from = stored_entry.version;
                            match agent.migrations.iter().find(|m| m.from == from) {
                                Some(step) => {
                                    let mut probe = stored_entry.clone();
                                    probe.version += 1;
                                    let plan =
                                        check_step(agent, step, &probe, &current, &types, errors);
                                    let accepted = plan.is_some();
                                    transition_step = Some((from, plan));
                                    if accepted {
                                        probe.shapes.push(AgentShape {
                                            version: probe.version,
                                            additive: false,
                                            fields: current.clone(),
                                        });
                                        probe
                                    } else {
                                        stored_entry.clone()
                                    }
                                }
                                None => {
                                    errors.push(non_additive_state_refusal(
                                        agent,
                                        (&key, from),
                                        (&rename.view, &current),
                                        (&removed, &retyped, &rekinded, &added),
                                        unrecorded,
                                    ));
                                    stored_entry.clone()
                                }
                            }
                        }
                    }
                }
            };
            let renames = crate::rename_plan::store_renames(
                agent,
                &entry,
                (&previous, &current),
                unrecorded.as_deref(),
                errors,
            );
            // A rename applied by this build is remembered on the entry.
            let mut entry = entry;
            remember_class_rename(&mut entry, renamed_now);
            entry.timers =
                crate::timer_lock::reconcile_timers(agent, &types, &entry.timers, errors);
            // Every other step is checked against the reconciled entry and
            // the current shape; each valid one covers a range of versions.
            let mut steps = Vec::new();
            for step in &agent.migrations {
                let plan = match &transition_step {
                    Some((from, parts)) if *from == step.from => {
                        parts.clone().filter(|_| entry.version > step.from)
                    }
                    _ => check_step(agent, step, &entry, &current, &types, errors),
                };
                if let Some(parts) = plan {
                    let lo = entry.oldest_readable_to(step.from);
                    steps.push(MigrationStep {
                        lo,
                        from: step.from,
                        carried: parts.carried,
                        known: parts.known,
                        store_maps: parts.store_maps,
                        renames: entry
                            .shape(step.from)
                            .filter(|_| lo < step.from)
                            .map(renames_into)
                            .unwrap_or_default(),
                    });
                }
            }
            steps.sort_by_key(|s| s.from);
            let oldest_readable = entry.oldest_readable();
            for v in entry.floor..entry.version {
                let covered =
                    v >= oldest_readable || steps.iter().any(|s| s.lo <= v && v <= s.from);
                if !covered {
                    errors.push(
                        CompileError::new(
                            "bynk.agent.version_without_path",
                            agent.name.span,
                            format!(
                                "agent `{}`'s stored version {v} has no path to version {}: no \
                                 `migrate` step covers it, and its changes since were not all \
                                 additive",
                                agent.name.name, entry.version
                            ),
                        )
                        .with_note(format!(
                            "a stored record at version {v} faults on load (`NoMigrationPath`); \
                             add a `migrate from {v}` step, or ignore this if no instance can \
                             still hold it"
                        )),
                    );
                }
            }
            versions.insert(
                key.clone(),
                AgentVersions {
                    version: entry.version,
                    oldest_readable,
                    steps,
                    renames,
                    removed_timers: entry.removed_timers(),
                },
            );
            updated.insert_agent(key, entry);
        }
    }

    for (key, entry) in existing.agents() {
        if live.contains(key) || accounted.contains(key) {
            continue;
        }
        errors.push(
            CompileError::new(
                "bynk.agent.class_removed",
                // Spanless on purpose (#4979): the class is gone from source, so
                // there is no declaration or lock line to point at.
                Span::default(),
                class_removed_message(key),
            )
            .with_note(format!(
                "declare what became of it: `agent New replaces {class}` renames it (its data \
                 moves), `removed agent {class}` deletes its data; if `{key}` was never \
                 deployed, you can instead delete its `[agents.\"{key}\"]` entry from \
                 `bynk.schema.lock`",
                class = key.rsplit('.').next().unwrap_or(key)
            )),
        );
        updated.insert_agent(key.clone(), entry.clone());
    }
    versions
}

/// The `bynk.agent.class_removed` message for the recorded class `key` (`unit.Agent`). The class
/// key is the FIRST backtick-quoted token, and [`class_removed_key`] reads it back from there: keep
/// the two together (#5085, the #5013 review nit).
fn class_removed_message(key: &str) -> String {
    format!(
        "agent class `{key}` is recorded in `bynk.schema.lock` but no longer declared — a \
         deployment's stored instances of it would be orphaned"
    )
}

/// The recorded class key a `bynk.agent.class_removed` message names: the first backtick-quoted
/// token [`class_removed_message`] writes. `None` for text without one.
pub(crate) fn class_removed_key(message: &str) -> Option<&str> {
    message.split('`').nth(1)
}

#[cfg(test)]
mod class_removed_message_tests {
    use super::{class_removed_key, class_removed_message};

    /// The parse-failure filter (`unparsed.rs`) recovers the class from the message text, so the
    /// message must keep naming the key first, whatever follows it.
    #[test]
    fn the_message_names_its_class_key_first() {
        for key in ["shop.Cart", "billing.invoices.Invoice", "a.B"] {
            let message = class_removed_message(key);
            assert_eq!(class_removed_key(&message), Some(key), "{message}");
        }
        assert_eq!(class_removed_key("no quoted token here"), None);
    }
}

// ---------------------------------------------------------------------------
// #2467: the contract diff. What the editor lists as "every boundary change
// since the lock" is not a second classifier: events go through
// [`reconcile_one`] and agents through [`classify_agent_change`] and
// [`reconcile_agents`] themselves, the functions `bynk check`, the deploy
// build and the lock refresh run (ADR 0491's gate and `reconcile` share the
// one meaning of "breaking"). This module only reports their verdicts.
// ---------------------------------------------------------------------------

/// What kind of boundary type a [`BoundaryChange`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeKind {
    Event,
    Agent,
}

/// The classifier's verdict on one change since the lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeClass {
    /// A build accepts it and the lock refresh records the next version
    /// (additive, or carried by a declared `migrate from N` step).
    Compatible,
    /// A build refuses it: `bynk check` reports the non-additive diagnostic.
    Breaking,
    /// #4987: the lock records the type but the file that declares it does not parse, so what the
    /// source says about it is not known: neither a change nor a removal. Clears when the file parses.
    Unknown,
}

/// One event or agent class whose live shape differs from `bynk.schema.lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryChange {
    pub kind: ChangeKind,
    /// The declaring unit.
    pub unit: String,
    /// The event or agent class name.
    pub name: String,
    pub class: ChangeClass,
    /// The schema version (event) or state version (agent) the lock records.
    pub locked_version: i64,
    /// The change, in the diagnostic's words.
    pub detail: String,
    /// #4987: for an [`ChangeClass::Unknown`] row, the project-relative path of the one file that
    /// does not parse and could declare the type; `None` when there is not exactly one candidate
    /// (and for every other row, which is located by its declaration).
    pub unparsed_file: Option<std::path::PathBuf>,
}

/// Every event and agent class in `unit_tables` whose shape differs from
/// `existing`, classified. Unchanged and not-yet-recorded types are omitted
/// (a type the lock does not record is a baseline, not a change). Sorted by
/// kind, then qualified name.
pub fn diff_against_lock(
    existing: &SchemaRegistry,
    unit_tables: &std::collections::HashMap<String, UnitTable>,
    unit_uses: &std::collections::HashMap<String, Vec<String>>,
) -> Vec<BoundaryChange> {
    diff_against_lock_with(
        existing,
        unit_tables,
        unit_uses,
        &crate::unparsed::UnparsedAttribution::none(),
    )
}

/// [`diff_against_lock`], knowing which recorded names the project's parse failures could be hiding
/// (#4987): a recorded agent class no declaration accounts for, that `unparsed` attributes to a file
/// that does not parse, is an [`ChangeClass::Unknown`] row, not a removal.
pub fn diff_against_lock_with(
    existing: &SchemaRegistry,
    unit_tables: &std::collections::HashMap<String, UnitTable>,
    unit_uses: &std::collections::HashMap<String, Vec<String>>,
    unparsed: &crate::unparsed::UnparsedAttribution,
) -> Vec<BoundaryChange> {
    let mut out = Vec::new();

    for (unit_name, table) in unit_tables {
        for (event_name, event) in &table.events {
            let key = format!("{unit_name}.{event_name}");
            let Some(stored) = existing.get(&key) else {
                continue;
            };
            let types = crate::symbols::combined_types_for(unit_name, unit_tables, unit_uses);
            let mut current = snapshot(event, &types);
            let (mut view, plan) = crate::rename_plan::event_view(&mut current, stored);
            backfill_event_paths(&mut view.fields, &current);
            let (class, detail) = match reconcile_one(
                &current,
                Some(&view),
                !plan.applied.is_empty(),
            ) {
                Reconciled::Baseline { .. } | Reconciled::Unchanged { .. } => continue,
                Reconciled::Additive { .. } => {
                    let old: Vec<&str> = view.fields.iter().map(|f| f.name.as_str()).collect();
                    let added: Vec<&str> = current
                        .iter()
                        .map(|f| f.name.as_str())
                        .filter(|n| !old.contains(n))
                        .collect();
                    // Additive also covers a reorder and a field gaining a
                    // default, where nothing is added. #3793: and a rename.
                    let mut parts = Vec::new();
                    if !plan.applied.is_empty() {
                        let pairs: Vec<String> = plan
                            .applied
                            .iter()
                            .map(|(old, new)| format!("`{old}` to `{new}`"))
                            .collect();
                        parts.push(format!("field(s) renamed: {}", pairs.join(", ")));
                    }
                    if !added.is_empty() {
                        parts.push(format!(
                            "field(s) added with a default: {}",
                            added.join(", ")
                        ));
                    }
                    parts.extend(nested_change_parts(&view.fields, &current));
                    let detail = if parts.is_empty() {
                        "changed additively (a field gained a default, or fields were reordered)"
                            .to_string()
                    } else {
                        parts.join("; ")
                    };
                    (ChangeClass::Compatible, detail)
                }
                Reconciled::NonAdditive {
                    removed,
                    retyped,
                    added_without_default,
                    lost_default,
                } => (
                    ChangeClass::Breaking,
                    describe_non_additive_event(
                        &removed,
                        &retyped,
                        &added_without_default,
                        &lost_default,
                    ),
                ),
            };
            out.push(BoundaryChange {
                kind: ChangeKind::Event,
                unit: unit_name.clone(),
                name: event_name.clone(),
                class,
                locked_version: stored.schema,
                detail,
                unparsed_file: None,
            });
        }
    }

    // Agents: the real reconcile decides whether a build would accept the
    // change (an additive one, or one a `migrate from N` step carries, bumps
    // the version); the diagnostics it would raise are discarded.
    let mut scratch = SchemaRegistry::new();
    let mut ignored = Vec::new();
    reconcile_agents(existing, &mut scratch, unit_tables, unit_uses, &mut ignored);
    for (unit_name, table) in unit_tables {
        let types = crate::symbols::combined_types_for(unit_name, unit_tables, unit_uses);
        for (agent_name, agent) in &table.agents {
            let key = format!("{unit_name}.{agent_name}");
            let Some(stored_entry) = existing.get_agent(&key) else {
                continue;
            };
            let Some(stored) = stored_entry.current() else {
                continue;
            };
            let mut current = agent_snapshot(agent, &types);
            // #3793: a `replaces` clause renames the recorded field first.
            let (stored_view, plan) = crate::rename_plan::store_view(&mut current, &stored.fields);
            let mut change =
                classify_agent_change_keyed(&current, &stored_view, &key_roots(agent, &types));
            if !plan.applied.is_empty() && change == AgentChange::Unchanged {
                change = AgentChange::Additive {
                    refined: Vec::new(),
                    nested: Vec::new(),
                };
            }
            out.extend(crate::timer_lock::timer_change(
                (unit_name, agent),
                &types,
                stored_entry,
            ));
            if change == AgentChange::Unchanged {
                continue;
            }
            let advanced = scratch
                .get_agent(&key)
                .is_some_and(|e| e.version > stored_entry.version);
            let (class, detail) = match change {
                AgentChange::Unchanged => continue,
                AgentChange::Additive { mut nested, .. } => {
                    // #3793: and a rename.
                    nested.extend(
                        plan.applied
                            .iter()
                            .map(|(old, new)| format!("`{old}` renamed to `{new}`")),
                    );
                    (
                        ChangeClass::Compatible,
                        // #2676 (Decision G): name what changed inside a value.
                        if nested.is_empty() {
                            "stored state changed additively".to_string()
                        } else {
                            format!("stored state changed additively ({})", nested.join(", "))
                        },
                    )
                }
                AgentChange::NonAdditive {
                    removed,
                    retyped,
                    rekinded,
                    ..
                } => {
                    let mut parts = Vec::new();
                    if !removed.is_empty() {
                        parts.push(format!("field(s) removed: {}", removed.join(", ")));
                    }
                    if !retyped.is_empty() {
                        parts.push(format!("field(s) retyped: {}", retyped.join(", ")));
                    }
                    if !rekinded.is_empty() {
                        parts.push(format!(
                            "field(s) changed storage kind: {}",
                            rekinded.join(", ")
                        ));
                    }
                    if advanced {
                        parts.push("carried by a `migrate` step".to_string());
                        (ChangeClass::Compatible, parts.join("; "))
                    } else {
                        (ChangeClass::Breaking, parts.join("; "))
                    }
                }
            };
            out.push(BoundaryChange {
                kind: ChangeKind::Agent,
                unit: unit_name.clone(),
                name: agent_name.clone(),
                class,
                locked_version: stored_entry.version,
                detail,
                unparsed_file: None,
            });
        }
    }

    // A recorded class no declaration accounts for: the real reconcile
    // reports `bynk.agent.class_removed`.
    for (key, entry) in existing.agents() {
        let live = unit_tables
            .iter()
            .any(|(u, t)| t.agents.keys().any(|a| format!("{u}.{a}") == *key));
        if live
            || !ignored.iter().any(|e| {
                e.category == "bynk.agent.class_removed" && e.message.contains(&format!("`{key}`"))
            })
        {
            continue;
        }
        let (unit, name) = key.rsplit_once('.').unwrap_or(("", key));
        // #4987: a class in a declaration or file that does not parse is not known to be removed.
        if let Some(files) = unparsed.hides(key) {
            out.push(BoundaryChange {
                kind: ChangeKind::Agent,
                unit: unit.to_string(),
                name: name.to_string(),
                class: ChangeClass::Unknown,
                locked_version: entry.version,
                detail: "the file declaring it does not parse".to_string(),
                unparsed_file: (files.len() == 1).then(|| files[0].clone()),
            });
            continue;
        }
        out.push(BoundaryChange {
            kind: ChangeKind::Agent,
            unit: unit.to_string(),
            name: name.to_string(),
            class: ChangeClass::Breaking,
            locked_version: entry.version,
            detail: "recorded in the lock but no longer declared".to_string(),
            unparsed_file: None,
        });
    }

    out.sort_by(|a, b| (a.kind, &a.unit, &a.name).cmp(&(b.kind, &b.unit, &b.name)));
    out
}

fn refinement_changed_warning(agent: &AgentDecl, field: &str) -> CompileError {
    let span = agent
        .store_fields
        .iter()
        .find(|f| f.name.name == field)
        .map_or(agent.name.span, |f| f.span);
    CompileError::new(
        "bynk.agent.refinement_changed",
        span,
        format!(
            "the refinement on `{}.{field}`'s stored type changed; a stored value that no \
             longer satisfies it faults on load (`RehydrationViolation`)",
            agent.name.name
        ),
    )
    .with_note(
        "widening a refinement is safe; if this narrows it, migrate the stored data before \
         deploying",
    )
}

/// The refusal for an agent whose stored state changed in a way deployed data cannot be read
/// through and which no `migrate` step carries: the message with its notes, and (#4983) the
/// machine-readable `data`. `(key, version)` is the qualified agent and its locked version;
/// `(stored, current)` the recorded and live shapes; `unrecorded` says the lock predates per-path
/// shapes.
fn non_additive_state_refusal(
    agent: &AgentDecl,
    (key, version): (&str, i64),
    (stored, current): (&[StoreShape], &[StoreShape]),
    (removed, retyped, rekinded, added): (&[String], &[String], &[String], &[String]),
    unrecorded: bool,
) -> CompileError {
    let hint = unambiguous_rename(removed, added, stored, current);
    let mut err = non_additive_state_error(
        agent, key, version, stored, removed, retyped, rekinded, &hint,
    );
    if unrecorded {
        err = err.with_note(
            "this lock predates per-path shapes, so a change inside a stored value can't be \
             judged field by field: build once with the definition the lock records, before \
             this change, so the lock records which fields have defaults; a record field added \
             with a default is then additive",
        );
    }
    err.with_data(non_additive_state_data(
        key,
        version,
        (stored, current),
        (removed, retyped, rekinded),
        &hint,
    ))
}

/// #4983: the machine-readable form of [`non_additive_state_error`]'s refusal, for a client that
/// would offer the cheaper fix (a `replaces` clause) or show what changed without parsing the
/// message: the qualified agent, the locked version, each removed, retyped or re-kinded field with
/// the old and new type or kind, and the rename hint as `{ from, to }` pairs (empty when the
/// compiler infers none; `renameAmbiguous` says several removed and added fields share a shape).
fn non_additive_state_data(
    key: &str,
    stored_version: i64,
    (stored_fields, current): (&[StoreShape], &[StoreShape]),
    (removed, retyped, rekinded): (&[String], &[String], &[String]),
    hint: &RenameHint<'_>,
) -> serde_json::Value {
    let find =
        |fields: &'_ [StoreShape], name: &str| fields.iter().find(|f| f.name == name).cloned();
    // A retyped entry may carry the paths that broke after its name (`prefs (prefs.size added
    // without a default)`); the name is what comes before. A #4037 key-hazard entry names a path
    // beneath the field instead (`items#0.sku (added beneath a key: ...)`): the field is its first
    // segment, and the path stays in the detail.
    let split = |entry: &str| {
        let (path, rest) = match entry.split_once(" (") {
            Some((path, rest)) => (path, Some(rest.strip_suffix(')').unwrap_or(rest))),
            None => (entry, None),
        };
        let name = path
            .find(['.', '#', '[', '?', '{', '|'])
            .map_or(path, |i| &path[..i]);
        let detail = match rest {
            Some(rest) if name != path => Some(format!("{path} {rest}")),
            Some(rest) => Some(rest.to_string()),
            None => None,
        };
        (name.to_string(), detail)
    };
    let removed: Vec<serde_json::Value> = removed
        .iter()
        .map(|name| {
            let old = find(stored_fields, name);
            serde_json::json!({
                "name": name,
                "kind": old.as_ref().map(|f| f.kind.clone()),
                "type": old.as_ref().map(|f| f.ty.clone()),
            })
        })
        .collect();
    // #5062: the message files a nested field added without a default under "added", but this
    // data keeps them in `retyped` on purpose: its shape is the #4983 contract, and each entry's
    // `detail` still carries the exact problem (`prefs.size added without a default`), so a client
    // can tell the two apart.
    let retyped: Vec<serde_json::Value> = retyped
        .iter()
        .map(|entry| {
            let (name, detail) = split(entry);
            let (old, new) = (find(stored_fields, &name), find(current, &name));
            serde_json::json!({
                "name": name,
                "oldType": old.map(|f| f.ty),
                "newType": new.map(|f| f.ty),
                "detail": detail,
            })
        })
        .collect();
    let rekinded: Vec<serde_json::Value> = rekinded
        .iter()
        .map(|name| {
            serde_json::json!({
                "name": name,
                "oldKind": find(stored_fields, name).map(|f| f.kind),
                "newKind": find(current, name).map(|f| f.kind),
            })
        })
        .collect();
    let (hints, ambiguous) = match hint {
        RenameHint::One(from, to) => (vec![serde_json::json!({ "from": from, "to": to })], false),
        RenameHint::Ambiguous => (Vec::new(), true),
        RenameHint::None => (Vec::new(), false),
    };
    serde_json::json!({
        "agent": key,
        "lockedVersion": stored_version,
        "removed": removed,
        "retyped": retyped,
        "rekinded": rekinded,
        "renameHints": hints,
        "renameAmbiguous": ambiguous,
    })
}

/// #5062: splits the `retyped` entries into those that really are a retype or a removal and
/// those whose only problems are a nested field added without a default (`items (items#1.size
/// added without a default)`), which read as `items (items#1.size)` under the label for an added
/// field rather than being called retyped.
fn split_added_without_default(entries: &[String]) -> (Vec<String>, Vec<String>) {
    const ADDED: &str = " added without a default";
    let mut retyped = Vec::new();
    let mut added = Vec::new();
    for entry in entries {
        let only_added = entry.split_once(" (").and_then(|(name, rest)| {
            let problems = rest.strip_suffix(')')?;
            let paths: Option<Vec<&str>> = problems
                .split(", ")
                .map(|p| p.strip_suffix(ADDED))
                .collect();
            Some(format!("{name} ({})", paths?.join(", ")))
        });
        match only_added {
            Some(a) => added.push(a),
            None => retyped.push(entry.clone()),
        }
    }
    (retyped, added)
}

#[allow(clippy::too_many_arguments)]
fn non_additive_state_error(
    agent: &AgentDecl,
    key: &str,
    stored_version: i64,
    stored_fields: &[StoreShape],
    removed: &[String],
    retyped: &[String],
    rekinded: &[String],
    hint: &RenameHint<'_>,
) -> CompileError {
    let mut parts = Vec::new();
    let (retyped, nested_added) = split_added_without_default(retyped);
    if !removed.is_empty() {
        parts.push(format!("field(s) removed: {}", removed.join(", ")));
    }
    if !retyped.is_empty() {
        parts.push(format!("field(s) retyped: {}", retyped.join(", ")));
    }
    if !nested_added.is_empty() {
        parts.push(format!(
            "field(s) added without a default: {}",
            nested_added.join(", ")
        ));
    }
    if !rekinded.is_empty() {
        parts.push(format!(
            "field(s) changed storage kind: {}",
            rekinded.join(", ")
        ));
    }
    let mut err = CompileError::new(
        "bynk.agent.non_additive_state_change",
        agent.name.span,
        format!(
            "agent `{}`'s stored state changed in a way deployed data cannot be read \
             through — {}",
            agent.name.name,
            parts.join("; ")
        ),
    );
    match hint {
        RenameHint::One(from, to) => {
            err = err.with_note(format!(
                "`{from}` was removed and `{to}` added with the same stored shape: if this \
                 is a rename, deployed `{from}` values are not carried over to `{to}` — they \
                 would read as `{to}`'s zero"
            ));
            // #3793, #4482: a rename of any storage kind needs no step: `replaces` reads a `Cell`'s
            // old key, and moves a collection's entries on the first load.
            if let Some(kind) = stored_fields
                .iter()
                .find(|f| f.name == *from)
                .map(|f| f.kind.as_str())
            {
                err = err.with_note(format!(
                    "if it is a rename, write `{to}`'s declaration with `replaces {from}` after \
                     its type (`store {to}: {kind}[…] replaces {from}`): the stored value is then \
                     read under `{from}` (a collection's entries are moved on the first load), \
                     and no `migrate` step is needed"
                ));
            }
            // State-migrations S2 (#2224): name the step that carries it. A
            // `Cell` whose stored type is a plain name spells the old type
            // exactly; anything structural is described instead.
            let old_ty = format!("{}V{stored_version}", agent.name.name);
            let shape = stored_fields.iter().find(|f| f.name == *from);
            err = err.with_note(match shape {
                Some(s) if s.kind == "Cell" && s.ty.chars().all(|c| c.is_alphanumeric()) => {
                    format!(
                        "to carry it, declare `type {old_ty} = {{ {from}: {} }}` and add \
                     `migrate from {stored_version} (old: {old_ty}) {{ {to} := old.{from} }}` to \
                     the agent",
                        s.ty
                    )
                }
                _ => format!(
                    "to carry it, declare a record type `{old_ty}` with `{from}` as version \
                     {stored_version} stored it, and add `migrate from {stored_version} (old: \
                     {old_ty}) {{ {to} := old.{from} }}` to the agent"
                ),
            });
        }
        RenameHint::Ambiguous => {
            err = err.with_note(
                "several removed and added fields share a stored shape, so which became \
                 which cannot be inferred; it will have to be declared",
            );
        }
        RenameHint::None => {}
    }
    err.with_note(never_deployed_note(key))
}

#[cfg(test)]
mod path_tests {
    use super::*;

    fn at(path: &str, ty: &str, default: bool) -> PathShape {
        PathShape {
            path: path.to_string(),
            ty: ty.to_string(),
            default,
            refinement: String::new(),
            renamed_from: None,
        }
    }

    fn renamed(path: &str, ty: &str, from: &str) -> PathShape {
        PathShape {
            renamed_from: Some(from.to_string()),
            ..at(path, ty, false)
        }
    }

    #[test]
    fn a_rename_inside_a_stored_record_needs_no_migration() {
        // #4483: `store prefs: Cell[Prefs]`, `Prefs.width` renamed to `size`.
        let stored = [at("prefs", "{}", false), at("prefs.width", "Int", false)];
        let live = [
            at("prefs", "{}", false),
            renamed("prefs.size", "Int", "width"),
        ];
        let change = compare_paths(&stored, &live);
        assert!(change.problems.is_empty(), "{:?}", change.problems);
        assert_eq!(change.renamed, ["prefs.width → prefs.size"]);
        // The same field under a `Map` value, and under a renamed parent.
        let stored = [at("m#1", "{}", false), at("m#1.width", "Int", false)];
        let live = [at("m#1", "{}", false), renamed("m#1.size", "Int", "width")];
        assert!(compare_paths(&stored, &live).problems.is_empty());
        let stored = [
            at("a", "{}", false),
            at("a.old", "{}", false),
            at("a.old.x", "Int", false),
        ];
        let live = [
            at("a", "{}", false),
            renamed("a.new", "{}", "old"),
            renamed("a.new.y", "Int", "x"),
        ];
        let change = compare_paths(&stored, &live);
        assert!(change.problems.is_empty(), "{:?}", change.problems);
        assert_eq!(change.renamed.len(), 2);
    }

    #[test]
    fn a_rename_that_is_not_one_is_still_a_removal() {
        let stored = [at("prefs", "{}", false), at("prefs.width", "Int", false)];
        // No clause: removed and added without a default.
        let live = [at("prefs", "{}", false), at("prefs.size", "Int", false)];
        assert!(!compare_paths(&stored, &live).problems.is_empty());
        // The old field is still there beside the one that claims to replace it.
        let live = [
            at("prefs", "{}", false),
            at("prefs.width", "Int", false),
            renamed("prefs.size", "Int", "width"),
        ];
        let change = compare_paths(&stored, &live);
        assert!(change.renamed.is_empty());
        assert!(!change.problems.is_empty());
        // A rename that also retypes the field is a retype.
        let live = [
            at("prefs", "{}", false),
            renamed("prefs.size", "Text", "width"),
        ];
        assert!(!compare_paths(&stored, &live).problems.is_empty());
    }

    #[test]
    fn is_under_needs_a_segment_boundary() {
        assert!(is_under("prefs.size", "prefs"));
        assert!(is_under("items[].note", "items"));
        assert!(is_under("byId#1.label", "byId"));
        assert!(is_under("last?|Added.sku", "last?|Added"));
        assert!(!is_under("prefs.sizes", "prefs.size"));
        assert!(!is_under("prefs", "prefs"));
    }

    #[test]
    fn only_a_topmost_new_defaulted_field_is_additive() {
        let old = [at("p", "{}", false), at("p.theme", "String", false)];
        let added = [
            at("p", "{}", false),
            at("p.extra", "{}", true),
            at("p.extra.note", "String", false),
            at("p.theme", "String", false),
        ];
        let change = compare_paths(&old, &added);
        assert!(change.problems.is_empty(), "{change:?}");
        assert_eq!(change.added, ["p.extra"]);

        let undefaulted = [
            at("p", "{}", false),
            at("p.dark", "Bool", false),
            at("p.theme", "String", false),
        ];
        assert_eq!(
            compare_paths(&old, &undefaulted).problems,
            ["p.dark added without a default"]
        );
    }

    #[test]
    fn removal_retype_lost_default_and_a_variant_are_problems() {
        let old = [
            at("p", "{}", false),
            at("p.size", "Int", true),
            at("p.theme", "String", false),
        ];
        let new = [at("p", "{}", false), at("p.size", "String", false)];
        assert_eq!(
            compare_paths(&old, &new).problems,
            ["p.size retyped", "p.theme removed"]
        );
        let lost = [
            at("p", "{}", false),
            at("p.size", "Int", false),
            at("p.theme", "String", false),
        ];
        assert_eq!(
            compare_paths(&old, &lost).problems,
            ["p.size lost its default"]
        );
    }

    #[test]
    fn a_new_variant_is_additive_but_a_removed_one_is_not() {
        let sum = [at("e", "|", false), at("e|A", "variant", false)];
        let more = [
            at("e", "|", false),
            at("e|A", "variant", false),
            at("e|B", "variant", false),
            at("e|B.sku", "String", false),
        ];
        let change = compare_paths(&sum, &more);
        assert!(change.problems.is_empty(), "{change:?}");
        assert_eq!(change.variants, ["e|B"]);
        // Removal (and so a rename) stays refused.
        assert_eq!(
            compare_paths(&more, &sum).problems,
            ["e|B removed", "e|B.sku removed"]
        );
        // An existing variant gaining a payload field stays refused.
        let grown = [
            at("e", "|", false),
            at("e|A", "variant", false),
            at("e|A.x", "Int", false),
        ];
        assert_eq!(
            compare_paths(&sum, &grown).problems,
            ["e|A.x added without a default"]
        );
        // The accepted variant is recorded, so the change bumps the version.
        let old = vec![store("|", sum.to_vec())];
        let new = vec![store("|", more.to_vec())];
        match classify_agent_change(&new, &old) {
            AgentChange::Additive { nested, .. } => assert_eq!(nested, ["e|B variant added"]),
            other => panic!("expected Additive, got {other:?}"),
        }
    }

    fn store(ty: &str, paths: Vec<PathShape>) -> StoreShape {
        StoreShape {
            name: "p".to_string(),
            kind: "Cell".to_string(),
            ty: ty.to_string(),
            refinement: String::new(),
            paths,
            renamed_from: Vec::new(),
        }
    }

    #[test]
    fn backfill_leaves_a_recorded_snapshot_with_reordered_paths_alone() {
        // #2688: the paths come back in another order, which classifies as
        // Unchanged; the stored bytes must not be rewritten.
        let a = vec![at("p", "{}", false), at("p.size", "Int", false)];
        let b = vec![at("p.size", "Int", false), at("p", "{}", false)];
        let stored = vec![store("{size: Int}", a)];
        let current = vec![store("{size: Int}", b)];
        assert_eq!(
            classify_agent_change(&current, &stored),
            AgentChange::Unchanged
        );
        let mut after = stored.clone();
        backfill_paths(&mut after, &current);
        assert_eq!(after, stored);
    }

    #[test]
    fn backfill_fills_only_the_field_with_no_recorded_paths() {
        let recorded = vec![at("p", "{}", false), at("p.size", "Int", false)];
        let reordered = vec![at("p.size", "Int", false), at("p", "{}", false)];
        let mut old = store("{size: Int}", recorded.clone());
        old.name = "p".to_string();
        let mut legacy = store("Int", Vec::new());
        legacy.name = "q".to_string();
        let mut cur_p = store("{size: Int}", reordered);
        cur_p.name = "p".to_string();
        let mut cur_q = store("Int", vec![at("q", "Int", false)]);
        cur_q.name = "q".to_string();
        let mut stored = vec![old, legacy];
        backfill_paths(&mut stored, &[cur_p, cur_q]);
        assert_eq!(stored[0].paths, recorded, "recorded field untouched");
        assert_eq!(stored[1].paths, [at("q", "Int", false)]);
    }

    #[test]
    fn a_type_string_difference_no_path_explains_is_refused() {
        // #2688: the recorded paths agree, yet the structure strings differ.
        // Never guess: the change is non-additive.
        let paths = vec![at("p", "{}", false), at("p.size", "Int", false)];
        let old = [store("{size: Int}", paths.clone())];
        let new = [store("{size: Int, ghost: Int}", paths)];
        match classify_agent_change(&new, &old) {
            AgentChange::NonAdditive { retyped, .. } => assert_eq!(retyped, ["p"]),
            other => panic!("expected NonAdditive, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bynk_syntax::ast::{
        Annotation, AnnotationArg, BaseType, Expr, ExprId, ExprKind, Ident, RecordBody, Trivia,
    };
    use bynk_syntax::span::Span;
    use std::collections::HashMap as StdHashMap;

    fn ident(name: &str) -> Ident {
        Ident {
            name: name.to_string(),
            span: Span::default(),
        }
    }

    fn int_lit(value: i64) -> Expr {
        Expr {
            id: ExprId::SYNTHETIC,
            kind: ExprKind::IntLit {
                value,
                lexeme: value.to_string(),
            },
            span: Span::default(),
        }
    }

    fn field(name: &str, ty: TypeRef, has_default: bool) -> bynk_syntax::ast::RecordField {
        bynk_syntax::ast::RecordField {
            annotations: Vec::new(),
            replaces: None,
            documentation: None,
            trivia: Default::default(),
            name: ident(name),
            type_ref: ty,
            refinement: None,
            init: has_default.then(|| int_lit(0)),
            span: Span::default(),
        }
    }

    fn schema_annotation(n: i64) -> Annotation {
        Annotation {
            name: ident("schema"),
            args: vec![AnnotationArg {
                label: None,
                value: int_lit(n),
                span: Span::default(),
                from_const: None,
                element_consts: Vec::new(),
            }],
            span: Span::default(),
        }
    }

    fn event(
        name: &str,
        annotations: Vec<Annotation>,
        fields: Vec<bynk_syntax::ast::RecordField>,
    ) -> EventDecl {
        EventDecl {
            name: ident(name),
            annotations,
            body: RecordBody {
                trailing_comments: Default::default(),
                fields,
                span: Span::default(),
            },
            documentation: None,
            span: Span::default(),
            trivia: Trivia::default(),
        }
    }

    fn int_ty() -> TypeRef {
        TypeRef::Base(BaseType::Int, Span::default())
    }
    fn string_ty() -> TypeRef {
        TypeRef::Base(BaseType::String, Span::default())
    }

    fn shape(name: &str, ty: &str, default: bool) -> FieldShape {
        FieldShape {
            name: name.to_string(),
            ty: ty.to_string(),
            default,
            renamed_from: Vec::new(),
            paths: Vec::new(),
        }
    }

    // -- canon_type -----------------------------------------------------

    #[test]
    fn canon_type_renders_base_and_generic_shapes() {
        assert_eq!(canon_type(&int_ty()), "Int");
        assert_eq!(
            canon_type(&TypeRef::Option(Box::new(string_ty()), Span::default())),
            "Option[String]"
        );
        assert_eq!(
            canon_type(&TypeRef::List(Box::new(int_ty()), Span::default())),
            "List[Int]"
        );
    }

    // -- reconcile_one ----------------------------------------------------

    #[test]
    fn no_entry_baselines_silently() {
        let current = vec![shape("orderId", "String", false)];
        match reconcile_one(&current, None, false) {
            Reconciled::Baseline { fields } => assert_eq!(fields, current),
            _ => panic!("expected Baseline"),
        }
    }

    #[test]
    fn unchanged_shape_keeps_stored_version() {
        let current = vec![shape("orderId", "String", false)];
        let stored = EventEntry {
            schema: 2,
            fields: current.clone(),
        };
        match reconcile_one(&current, Some(&stored), false) {
            Reconciled::Unchanged { stored: v, .. } => assert_eq!(v, 2),
            _ => panic!("expected Unchanged"),
        }
    }

    #[test]
    fn additive_field_with_default_bumps_version() {
        let old = vec![shape("orderId", "String", false)];
        let new = vec![
            shape("orderId", "String", false),
            shape("region", "Region", true),
        ];
        let stored = EventEntry {
            schema: 1,
            fields: old,
        };
        match reconcile_one(&new, Some(&stored), false) {
            Reconciled::Additive { bumped, .. } => assert_eq!(bumped, 2),
            _ => panic!("expected Additive"),
        }
    }

    #[test]
    fn field_removed_is_non_additive() {
        let old = vec![
            shape("orderId", "String", false),
            shape("region", "Region", false),
        ];
        let new = vec![shape("orderId", "String", false)];
        let stored = EventEntry {
            schema: 1,
            fields: old,
        };
        match reconcile_one(&new, Some(&stored), false) {
            Reconciled::NonAdditive { removed, .. } => {
                assert_eq!(removed, vec!["region".to_string()])
            }
            _ => panic!("expected NonAdditive"),
        }
    }

    #[test]
    fn field_retyped_is_non_additive() {
        let old = vec![shape("orderId", "String", false)];
        let new = vec![shape("orderId", "Int", false)];
        let stored = EventEntry {
            schema: 1,
            fields: old,
        };
        match reconcile_one(&new, Some(&stored), false) {
            Reconciled::NonAdditive { retyped, .. } => {
                assert_eq!(retyped, vec!["orderId".to_string()])
            }
            _ => panic!("expected NonAdditive"),
        }
    }

    #[test]
    fn field_added_without_default_is_non_additive() {
        let old = vec![shape("orderId", "String", false)];
        let new = vec![
            shape("orderId", "String", false),
            shape("region", "Region", false),
        ];
        let stored = EventEntry {
            schema: 1,
            fields: old,
        };
        match reconcile_one(&new, Some(&stored), false) {
            Reconciled::NonAdditive {
                added_without_default,
                ..
            } => assert_eq!(added_without_default, vec!["region".to_string()]),
            _ => panic!("expected NonAdditive"),
        }
    }

    #[test]
    fn a_field_losing_its_default_is_non_additive() {
        // An older wire event that omitted `region` (relying on the default)
        // could no longer decode once the default is gone — the same
        // forward-compatibility break as adding a field without one, from
        // the other direction.
        let old = vec![
            shape("orderId", "String", false),
            shape("region", "String", true),
        ];
        let new = vec![
            shape("orderId", "String", false),
            shape("region", "String", false),
        ];
        let stored = EventEntry {
            schema: 1,
            fields: old,
        };
        match reconcile_one(&new, Some(&stored), false) {
            Reconciled::NonAdditive { lost_default, .. } => {
                assert_eq!(lost_default, vec!["region".to_string()])
            }
            _ => panic!("expected NonAdditive"),
        }
    }

    // -- reconcile (full pipeline, with real EventDecls) -------------------

    fn table_with(events: Vec<(&str, EventDecl)>) -> UnitTable {
        UnitTable {
            exec_plan: Default::default(),
            agent_locks: Default::default(),
            kind: None,
            test_only: false,
            removed_agents: Vec::new(),
            types: StdHashMap::new(),
            fns: StdHashMap::new(),
            methods: StdHashMap::new(),
            capabilities: StdHashMap::new(),
            providers: StdHashMap::new(),
            services: StdHashMap::new(),
            agents: StdHashMap::new(),
            actors: StdHashMap::new(),
            exported_capabilities: Default::default(),
            events: events
                .into_iter()
                .map(|(n, e)| (n.to_string(), e))
                .collect(),
            flattened_caps: StdHashMap::new(),
            consumed_type_aliases: StdHashMap::new(),
            unselected_consumed_types: Default::default(),
            unlisted_consumed_types: Default::default(),
            first_party_consumes: Default::default(),
            first_party_whole: Default::default(),
            assets: StdHashMap::new(),
            embeds: StdHashMap::new(),
            consts: StdHashMap::new(),
            derived: StdHashMap::new(),
            use_views: Default::default(),
            ambiguous_uses: Default::default(),
            use_origin: Default::default(),
            message_codes: None,
            bundle_render_spellings: Default::default(),
        }
    }

    #[test]
    fn diff_against_lock_describes_an_additive_change_that_adds_no_field() {
        // `region` gains a default: `Additive` to the classifier, but no
        // field is added, so the detail must not claim one.
        let e = event(
            "Paid",
            vec![],
            vec![
                field("orderId", string_ty(), false),
                field("region", string_ty(), true),
            ],
        );
        let mut units = StdHashMap::new();
        units.insert("shop.order".to_string(), table_with(vec![("Paid", e)]));
        let mut existing = SchemaRegistry::new();
        existing.insert(
            "shop.order.Paid".to_string(),
            EventEntry {
                schema: 1,
                fields: vec![
                    shape("orderId", "String", false),
                    shape("region", "String", false),
                ],
            },
        );
        let diff = diff_against_lock(&existing, &units, &StdHashMap::new());
        assert_eq!(diff.len(), 1);
        assert_eq!(diff[0].class, ChangeClass::Compatible);
        assert!(
            !diff[0].detail.ends_with(": "),
            "no dangling field list: {}",
            diff[0].detail
        );
    }

    #[test]
    fn reconcile_baselines_a_brand_new_event_at_its_declared_annotation() {
        let e = event(
            "PaymentConfirmed",
            vec![schema_annotation(3)],
            vec![field("orderId", string_ty(), false)],
        );
        let mut units = StdHashMap::new();
        units.insert(
            "commerce.order".to_string(),
            table_with(vec![("PaymentConfirmed", e)]),
        );
        let existing = SchemaRegistry::new();
        let mut errors = Vec::new();
        let (updated, effective) = reconcile(&existing, (&units, &Default::default()), &mut errors);
        assert!(errors.is_empty(), "a first-ever compile must not error");
        assert_eq!(effective.get("commerce.order.PaymentConfirmed"), Some(&3));
        assert_eq!(
            updated
                .get("commerce.order.PaymentConfirmed")
                .unwrap()
                .schema,
            3
        );
    }

    #[test]
    fn reconcile_rejects_a_mismatched_schema_annotation_on_an_unchanged_event() {
        let e = event(
            "PaymentConfirmed",
            vec![schema_annotation(5)],
            vec![field("orderId", string_ty(), false)],
        );
        let mut units = StdHashMap::new();
        units.insert(
            "commerce.order".to_string(),
            table_with(vec![("PaymentConfirmed", e)]),
        );
        let mut existing = SchemaRegistry::new();
        existing.insert(
            "commerce.order.PaymentConfirmed".to_string(),
            EventEntry {
                schema: 2,
                fields: vec![shape("orderId", "String", false)],
            },
        );
        let mut errors = Vec::new();
        let (_, effective) = reconcile(&existing, (&units, &Default::default()), &mut errors);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].category, "bynk.event.schema_version_mismatch");
        // The registry's computed version wins as the effective one, not the
        // author's stale annotation.
        assert_eq!(effective.get("commerce.order.PaymentConfirmed"), Some(&2));
    }

    #[test]
    fn reconcile_auto_bumps_an_unannotated_additive_change() {
        let e = event(
            "OrderCancelled",
            vec![],
            vec![
                field("orderId", string_ty(), false),
                field("reason", string_ty(), true),
            ],
        );
        let mut units = StdHashMap::new();
        units.insert(
            "commerce.order".to_string(),
            table_with(vec![("OrderCancelled", e)]),
        );
        let mut existing = SchemaRegistry::new();
        existing.insert(
            "commerce.order.OrderCancelled".to_string(),
            EventEntry {
                schema: 1,
                fields: vec![shape("orderId", "String", false)],
            },
        );
        let mut errors = Vec::new();
        let (updated, effective) = reconcile(&existing, (&units, &Default::default()), &mut errors);
        assert!(errors.is_empty());
        assert_eq!(effective.get("commerce.order.OrderCancelled"), Some(&2));
        assert_eq!(
            updated.get("commerce.order.OrderCancelled").unwrap().schema,
            2
        );
    }

    #[test]
    fn reconcile_rejects_a_non_additive_change_and_keeps_the_old_entry() {
        let e = event(
            "OrderCancelled",
            vec![],
            vec![field("orderId", string_ty(), false)],
        );
        let mut units = StdHashMap::new();
        units.insert(
            "commerce.order".to_string(),
            table_with(vec![("OrderCancelled", e)]),
        );
        let mut existing = SchemaRegistry::new();
        existing.insert(
            "commerce.order.OrderCancelled".to_string(),
            EventEntry {
                schema: 4,
                fields: vec![
                    shape("orderId", "String", false),
                    shape("reason", "String", false),
                ],
            },
        );
        let mut errors = Vec::new();
        let (updated, effective) = reconcile(&existing, (&units, &Default::default()), &mut errors);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].category, "bynk.event.non_additive_schema_change");
        assert_eq!(effective.get("commerce.order.OrderCancelled"), Some(&4));
        assert_eq!(
            updated.get("commerce.order.OrderCancelled").unwrap().schema,
            4
        );
    }

    #[test]
    fn a_stale_key_for_a_renamed_event_is_dropped_silently() {
        // The old table had `PaymentConfirmed`; the new one only has
        // `PaymentConfirmedV2` (the track's prescribed rename-for-breaking-
        // change path). No diagnostic, and the old key does not survive into
        // the updated document.
        let e = event(
            "PaymentConfirmedV2",
            vec![],
            vec![field("orderId", string_ty(), false)],
        );
        let mut units = StdHashMap::new();
        units.insert(
            "commerce.order".to_string(),
            table_with(vec![("PaymentConfirmedV2", e)]),
        );
        let mut existing = SchemaRegistry::new();
        existing.insert(
            "commerce.order.PaymentConfirmed".to_string(),
            EventEntry {
                schema: 3,
                fields: vec![shape("orderId", "String", false)],
            },
        );
        let mut errors = Vec::new();
        let (updated, _) = reconcile(&existing, (&units, &Default::default()), &mut errors);
        assert!(errors.is_empty());
        assert!(updated.get("commerce.order.PaymentConfirmed").is_none());
        assert!(updated.get("commerce.order.PaymentConfirmedV2").is_some());
    }

    // `serialize`, and `parse`'s own parsing rules, are
    // `bynk_project::schema_registry`'s (P4.0, #1113) — covered by that
    // crate's own tests; nothing left to duplicate here.

    // -- parse_or_diagnose (P5.5) ------------------------------------------

    #[test]
    fn parse_or_diagnose_passes_through_a_valid_registry() {
        let mut reg = SchemaRegistry::new();
        reg.insert(
            "commerce.order.PaymentConfirmed".to_string(),
            EventEntry {
                schema: 1,
                fields: vec![shape("orderId", "String", false)],
            },
        );
        let text = bynk_project::schema_registry::serialize(&reg);
        let parsed = parse_or_diagnose(Some(&text), std::path::Path::new("/tmp"))
            .expect("a freshly serialized registry must parse");
        assert_eq!(
            parsed
                .get("commerce.order.PaymentConfirmed")
                .map(|e| e.schema),
            Some(1)
        );
    }

    #[test]
    fn parse_or_diagnose_reports_a_corrupt_registry_under_its_own_code() {
        let err = parse_or_diagnose(Some("not valid toml {{{"), std::path::Path::new("/tmp"))
            .expect_err("garbage content must not parse");
        assert_eq!(err.category, "bynk.project.schema_registry_corrupt");
    }

    #[test]
    fn parse_or_diagnose_with_no_existing_content_baselines_empty() {
        let parsed = parse_or_diagnose(None, std::path::Path::new("/tmp"))
            .expect("no lock file yet is not corruption");
        assert!(parsed.get("anything.at_all").is_none());
    }
}

/// #4983: the machine-readable form of the agent non-additive refusal.
#[cfg(test)]
mod non_additive_data_tests {
    use super::*;

    fn field(name: &str, kind: &str, ty: &str) -> StoreShape {
        StoreShape {
            name: name.to_string(),
            kind: kind.to_string(),
            ty: ty.to_string(),
            refinement: ty.to_string(),
            paths: Vec::new(),
            renamed_from: Vec::new(),
        }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn the_data_carries_the_agent_the_version_and_each_kind_of_change() {
        let stored = vec![
            field("owner", "Cell", "String"),
            field("count", "Cell", "Int"),
            field("tags", "Set", "String"),
        ];
        let current = vec![
            field("count", "Cell", "String"),
            field("tags", "Cell", "String"),
            field("ownerName", "Cell", "String"),
        ];
        let data = non_additive_state_data(
            "shop.cart.Cart",
            3,
            (&stored, &current),
            (&names(&["owner"]), &names(&["count"]), &names(&["tags"])),
            &RenameHint::One("owner", "ownerName"),
        );
        assert_eq!(
            data,
            serde_json::json!({
                "agent": "shop.cart.Cart",
                "lockedVersion": 3,
                "removed": [{ "name": "owner", "kind": "Cell", "type": "String" }],
                "retyped": [
                    { "name": "count", "oldType": "Int", "newType": "String", "detail": null }
                ],
                "rekinded": [{ "name": "tags", "oldKind": "Set", "newKind": "Cell" }],
                "renameHints": [{ "from": "owner", "to": "ownerName" }],
                "renameAmbiguous": false,
            })
        );
    }

    #[test]
    fn a_retyped_entry_with_broken_paths_is_split_into_its_name_and_detail() {
        let stored = vec![field("prefs", "Cell", "{}")];
        let current = vec![field("prefs", "Cell", "{}")];
        let data = non_additive_state_data(
            "a.B",
            1,
            (&stored, &current),
            (
                &[],
                &names(&["prefs (prefs.size added without a default)"]),
                &[],
            ),
            &RenameHint::None,
        );
        assert_eq!(data["retyped"][0]["name"], "prefs");
        assert_eq!(
            data["retyped"][0]["detail"],
            "prefs.size added without a default"
        );
    }

    #[test]
    fn a_key_hazard_entry_names_its_field_and_keeps_the_path_in_the_detail() {
        // #4037: a defaulted field added to a `Map` key's record is reported by the path beneath
        // the key, not by a store field; and a `)` inside the detail is not stripped.
        let stored = vec![field("items", "Map", "String, {}")];
        let current = stored.clone();
        let data = non_additive_state_data(
            "a.B",
            1,
            (&stored, &current),
            (
                &[],
                &names(&[
                    "items#0.sku (added beneath a key: a defaulted field (sku) changes how keys are stored)",
                    "tags.x (added beneath a key: y)",
                ]),
                &[],
            ),
            &RenameHint::None,
        );
        assert_eq!(data["retyped"][0]["name"], "items");
        assert_eq!(
            data["retyped"][0]["detail"],
            "items#0.sku added beneath a key: a defaulted field (sku) changes how keys are stored"
        );
        assert_eq!(data["retyped"][0]["oldType"], "String, {}");
        assert_eq!(data["retyped"][1]["name"], "tags");
        assert_eq!(
            data["retyped"][1]["detail"],
            "tags.x added beneath a key: y"
        );
    }

    #[test]
    fn an_ambiguous_or_absent_rename_hint_gives_no_pairs() {
        for (hint, ambiguous) in [(RenameHint::Ambiguous, true), (RenameHint::None, false)] {
            let data = non_additive_state_data("a.B", 1, (&[], &[]), (&[], &[], &[]), &hint);
            assert_eq!(data["renameHints"], serde_json::json!([]));
            assert_eq!(data["renameAmbiguous"], ambiguous);
        }
    }
}
