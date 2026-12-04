//! #4984: `bynk/agentShape` — an agent's declared `store` shape, and the shape `bynk.schema.lock`
//! records for it at its current version, in one form so a client can compare them like for like.
//!
//! The declared half is [`bynk_check::schema_registry::agent_snapshot`] — the shape the lock *would*
//! record now, the one the reconcile and the **Add migration** action compare against — so a client
//! never re-derives it: a record or a sum is recorded with its names erased, and a second reading of
//! the language would report differences the checker does not see. The locked half is the lock's own
//! entry at the agent's current version, read on the request (read-only, never cached) the way
//! `bynk/lockedSymbol` reads it. Both halves are the same [`StoreShape`], mapped one-to-one onto the
//! wire type here, so a field compares equal to its locked self when nothing changed.
//!
//! #5021: when the agent's declaration sits in a file that does not parse, the declaration cannot be
//! read, but the lock still records the class: the answer says so (`declaredStatus: "unknown"`, no
//! declared fields, `loc` at the one file that could hold it) and still carries the locked half, so a
//! client does not read an empty shape as "every recorded field was removed". Only an agent named by
//! qualified name can be answered this way; a position inside a skipped declaration names nothing.
//!
//! The agent is named by position (anywhere in the `agent` declaration) or by qualified name,
//! `unit.Agent`, where the unit may itself have dots; a name wins over a position.

use std::collections::HashMap;
use std::sync::Arc;

use bynk_check::align_store_history;
use bynk_check::schema_registry::{
    AgentEntry, PathShape, SchemaRegistry, StoreShape, agent_snapshot,
};
use bynk_syntax::ast::{AgentDecl, TypeDecl};
use serde::{Deserialize, Serialize};

use crate::contract_diff_request::{CdLoc, LockWire};

/// The wire names of `declaredStatus` (the editor contract's `lspWire.agentShape.declaredStatus`).
pub const KNOWN: &str = "known";
pub const UNKNOWN: &str = "unknown";
pub const DECLARED_STATUSES: [&str; 2] = [KNOWN, UNKNOWN];

/// The `bynk/agentShape` request params. `agent` is a qualified name (`unit.Agent`); a name wins over
/// a position when both are given, as `bynk/lockedSymbol` does.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentShapeParams {
    pub text_document: tower_lsp::lsp_types::TextDocumentIdentifier,
    #[serde(default)]
    pub position: Option<tower_lsp::lsp_types::Position>,
    #[serde(default)]
    pub agent: Option<String>,
}

/// One position in a stored value, as the lock records it: `path` starts at the `store` field's name
/// and appends `.field`, `|Variant`, `[]`, `?`, `{}` and the like (see the lock format).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WirePath {
    pub path: String,
    #[serde(rename = "type")]
    pub ty: String,
    /// The record field declares a default.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
    /// The node with its predicates kept, when that differs from `type`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub refinement: String,
    /// The name this record field replaces (its own `replaces`), on the field's own path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
}

/// One `store` field's shape, in `agent_snapshot`'s form.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WireStoreField {
    pub name: String,
    /// The storage kind: `Cell`, `Map`, `Set`, `Log`, `Cache`, …
    pub kind: String,
    /// The type as the lock records it: structural, with every refinement predicate stripped and a
    /// record or sum's names erased. Several arguments (`Map[K, V]`) are joined with `, `.
    #[serde(rename = "type")]
    pub ty: String,
    /// The same walk with predicates kept; equal to `type` for a field with none.
    pub refinement: String,
    /// The names the field was renamed from, most recent first: the `replaces` clause's old name,
    /// then the names that field was itself renamed from. The declared shape's history is brought in
    /// line with the lock's (as the reconcile does before it compares), so it survives the clause
    /// being deleted and an unchanged field equals its locked self.
    pub renamed_from: Vec<String>,
    pub paths: Vec<WirePath>,
}

/// The lock's entry for the agent at its current version.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WireLockedShape {
    pub version: i64,
    /// The oldest stored version a record is still read at without a migration step.
    pub floor: i64,
    pub fields: Vec<WireStoreField>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WireAgentShape {
    /// The agent's qualified name, `unit.Agent`.
    pub agent: String,
    /// What the request found when it read `bynk.schema.lock`: `read`, `absent` or `unreadable`.
    /// Without a readable lock there is no locked shape, which is not an agent the lock does not
    /// record (see `locked`).
    pub lock: LockWire,
    /// Whether `declared` is known: `known`, or `unknown` when the file that would declare the agent
    /// does not parse (`declared` is then empty, not "no fields"; see `loc`).
    pub declared_status: &'static str,
    /// The agent's declared `store` fields as the lock would record them now, sorted by name.
    pub declared: Vec<WireStoreField>,
    /// For an `unknown` declared shape, the start of the one file that does not parse and could
    /// declare the agent; absent when there are several candidates, and for a `known` shape.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc: Option<CdLoc>,
    /// The lock's shape at the agent's current version. Absent for an `absent` or `unreadable` lock,
    /// and for an agent a readable lock does not record (a class new in this build).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<WireLockedShape>,
}

fn wire_path(p: &PathShape) -> WirePath {
    WirePath {
        path: p.path.clone(),
        ty: p.ty.clone(),
        default: p.default,
        refinement: p.refinement.clone(),
        renamed_from: p.renamed_from.clone(),
    }
}

fn wire_field(f: &StoreShape) -> WireStoreField {
    WireStoreField {
        name: f.name.clone(),
        kind: f.kind.clone(),
        ty: f.ty.clone(),
        refinement: f.refinement.clone(),
        renamed_from: f.renamed_from.clone(),
        paths: f.paths.iter().map(wire_path).collect(),
    }
}

/// The shape of `agent` as declared now: `agent_snapshot` against the unit's combined type table,
/// its rename history brought in line with `locked`'s (the lock's fields at the current version),
/// as the reconcile does before it compares, so a field the source has not changed is equal to its
/// locked self whatever happened to its `replaces` clause since.
pub fn declared(
    agent: &AgentDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    locked: Option<&[StoreShape]>,
) -> Vec<WireStoreField> {
    let mut shapes = agent_snapshot(agent, types);
    if let Some(locked) = locked {
        align_store_history(&mut shapes, locked);
    }
    shapes.iter().map(wire_field).collect()
}

/// The lock's entry for `key` (`unit.Agent`) at its current version: the shape, and the fields it
/// records. `None` when the lock does not record the class (or, defensively, holds no snapshot for
/// its current version).
fn locked_fields<'a>(
    registry: &'a SchemaRegistry,
    key: &str,
) -> Option<(&'a AgentEntry, &'a [StoreShape])> {
    let entry = registry.get_agent(key)?;
    let shape = entry.shapes.iter().find(|s| s.version == entry.version)?;
    Some((entry, &shape.fields))
}

/// The lock's shape of `key` (`unit.Agent`) at the entry's current version, or `None` when the lock
/// does not record the class.
pub fn locked(registry: &SchemaRegistry, key: &str) -> Option<WireLockedShape> {
    let (entry, fields) = locked_fields(registry, key)?;
    Some(WireLockedShape {
        version: entry.version,
        floor: entry.floor,
        fields: fields.iter().map(wire_field).collect(),
    })
}

/// The answer for `agent` (declared against `types`) in unit `unit`, against the lock read as
/// `lock`/`registry`.
pub fn answer(
    unit: &str,
    agent: &AgentDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    lock: LockWire,
    registry: Option<&SchemaRegistry>,
) -> WireAgentShape {
    let key = format!("{unit}.{}", agent.name.name);
    let recorded = registry.and_then(|r| locked_fields(r, &key));
    WireAgentShape {
        declared_status: KNOWN,
        declared: declared(agent, types, recorded.map(|(_, fields)| fields)),
        loc: None,
        locked: registry.and_then(|r| locked(r, &key)),
        agent: key,
        lock,
    }
}

/// #5021: the answer for the qualified name `key` (`unit.Agent`) when no parsed declaration was found
/// for it: `unknown` if a parse failure accounts for it (`diff.unparsed`) and a readable lock records
/// the class, otherwise `None` (a class neither declared nor recorded has no answer, as before).
pub fn unparsed_answer(
    key: &str,
    diff: &bynk_check::analysis::ContractDiff,
    project_root: &std::path::Path,
    snapshots: &HashMap<std::path::PathBuf, String>,
) -> Option<WireAgentShape> {
    let files = diff.unparsed.hides(key)?;
    let (lock, registry) = crate::locked_symbol_request::read_registry(project_root);
    let locked = locked(registry.as_ref()?, key)?;
    let loc = match files.as_slice() {
        [file] => crate::contract_diff_request::unparsed_loc(project_root, snapshots, file),
        _ => None,
    };
    Some(WireAgentShape {
        agent: key.to_string(),
        lock,
        declared_status: UNKNOWN,
        declared: Vec::new(),
        loc,
        locked: Some(locked),
    })
}

/// Split a qualified agent name into its unit and the agent: an agent's name has no dots, so the
/// agent is what follows the last one and the unit (which may have dots of its own) is everything
/// before it, if `is_unit` accepts it.
pub fn split_qualified(name: &str, is_unit: impl Fn(&str) -> bool) -> Option<(String, String)> {
    let (unit, agent) = name.rsplit_once('.')?;
    (!agent.is_empty() && is_unit(unit)).then(|| (unit.to_string(), agent.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lock whose agent is at version 2 with the floor raised to it (so no older version needs the
    /// old name), recording `owner` renamed from `customer`.
    const SETTLED: &str = "version = 2\n\n[events]\n\n[agents.\"shop.Cart\"]\nversion = 2\nfloor = 2\n\n\
        [[agents.\"shop.Cart\".shapes]]\nversion = 2\nadditive = true\n\n\
        [[agents.\"shop.Cart\".shapes.fields]]\nname = \"owner\"\nkind = \"Cell\"\ntype = \"String\"\n\
        refinement = \"String\"\nrenamed_from = [\"customer\"]\n\n\
        [[agents.\"shop.Cart\".shapes.fields.paths]]\npath = \"owner\"\ntype = \"String\"\n";

    fn cart(store: &str) -> AgentDecl {
        let src = format!(
            "context shop\n\nagent Cart {{\n  key id: String\n\n  {store}\n\n  on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n"
        );
        crate::agent_state_request::agents(&src)
            .into_iter()
            .next()
            .expect("an agent")
    }

    /// The reconcile aligns the live fields' rename history with the lock's before it compares
    /// (`deleting a clause never forgets a rename`), so a field whose `replaces` clause was deleted
    /// once the lock no longer needed it still equals its locked self; the request does the same.
    #[test]
    fn a_deleted_replaces_clause_does_not_make_an_unchanged_field_differ_from_the_lock() {
        let registry =
            bynk_check::schema_registry::parse_lock(Some(SETTLED), std::path::Path::new("/p"))
                .expect("a lock");
        let locked = locked(&registry, "shop.Cart").expect("the class is recorded");
        assert_eq!(locked.fields[0].renamed_from, ["customer"]);
        let (_, fields) = locked_fields(&registry, "shop.Cart").expect("recorded");
        let no_clause = cart("store owner: Cell[String]");
        let types = HashMap::new();
        assert_eq!(declared(&no_clause, &types, Some(fields)), locked.fields);
        // Without the lock to align with, the declared field has no history of its own.
        assert!(
            declared(&no_clause, &types, None)[0]
                .renamed_from
                .is_empty()
        );
        // A field the lock does not hold, or one that really changed, still differs.
        let retyped = cart("store owner: Cell[Int]");
        assert_ne!(declared(&retyped, &types, Some(fields)), locked.fields);
    }

    #[test]
    fn a_qualified_name_splits_at_the_last_dot() {
        let units = ["shop", "shop.cart"];
        let is_unit = |u: &str| units.contains(&u);
        assert_eq!(
            split_qualified("shop.cart.Cart", is_unit),
            Some(("shop.cart".into(), "Cart".into()))
        );
        assert_eq!(
            split_qualified("shop.Cart", is_unit),
            Some(("shop".into(), "Cart".into()))
        );
        assert_eq!(split_qualified("Cart", is_unit), None);
        assert_eq!(split_qualified("other.Cart", is_unit), None);
        assert_eq!(split_qualified("shop.cart.", is_unit), None);
    }
}
