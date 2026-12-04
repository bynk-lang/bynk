//! #4968: `bynk/lockedSymbol` — whether `bynk.schema.lock` records an agent class, an event or one of
//! their fields, and under what name.
//!
//! A `replaces old` clause is right only when the lock records `old`: otherwise the build fails with
//! `bynk.agent.replaces_unknown` or `bynk.field.replaces_unknown`. A client that writes the clause (the
//! extension's contract-aware rename) asks here first, instead of reading `bynk.schema.lock` itself
//! and tying itself to the lock's file format.
//!
//! The symbol is named by a qualified name, `unit.Agent`, `unit.Event`, `unit.Agent.field`,
//! `unit.Event.field` or, for a position inside a stored or carried value, `unit.Agent.field.inner`,
//! or by a position in a document the index resolves to one. The qualified name is answered from the
//! lock alone and does not need the source to still declare it: the old name a clause would name is by
//! then gone from the source, and that is exactly the name to ask about.
//!
//! The lock is read on request, read-only and not cached, the way `bynk/contractDiff` reads the deploy
//! ledger, so a lock a build has written since the last round is seen. `recorded` means the lock
//! records the name as a live one: an agent's field when the class's current shape holds it, an
//! event's when its entry does, a position inside a value when some recorded path has these names
//! (container and sum markers such as `[]`, `?`, `{}`, `|Ok` and `#1` are not names). The checker
//! also accepts a `replaces old` the lock has already applied (the new name's `renamedFrom` holds
//! `old`); that old name is history, not a live name, so it is not `recorded` here, and a client asks
//! the new name and reads `renamedFrom` for it. `renamedFrom` is the history the lock keeps, most
//! recent first.

use std::path::Path;

use bynk_check::schema_registry::{AgentEntry, EventEntry, PathShape, SchemaRegistry};
use serde::{Deserialize, Serialize};

use crate::contract_diff_request::LockWire;

/// The `bynk/lockedSymbol` request params. `symbol` is a qualified name; a name wins over a position
/// when both are given, as `bynk/boundaryUses` does.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockedSymbolParams {
    pub text_document: tower_lsp::lsp_types::TextDocumentIdentifier,
    #[serde(default)]
    pub position: Option<tower_lsp::lsp_types::Position>,
    #[serde(default)]
    pub symbol: Option<String>,
}

/// What a symbol is, as far as the request knows: the owner the name resolved to and how deep it goes.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SymbolKindWire {
    /// An agent class.
    Agent,
    /// An event.
    Event,
    /// One of an agent's `store` fields.
    StoreField,
    /// One of an event's fields.
    EventField,
    /// A position inside a stored or carried value (`field.inner`).
    NestedField,
    /// #4981: a field of an ordinary record type that locked entries carry, asked by position. The
    /// answer is in `carriers`, one per entry and position.
    RecordField,
}

/// Whether a carrier is an event or an agent class.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CarrierKindWire {
    Agent,
    Event,
}

/// #4981: one locked entry that carries the record, at one position.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WireCarrier {
    /// The entry, qualified as the lock keys it (`shop.cart.Cart`).
    pub entry: String,
    pub kind: CarrierKindWire,
    /// The lock path to the field at this position (`items[].name`).
    pub path: String,
    /// Whether the lock records the field at exactly this path, as `replaces_unknown` would judge a
    /// `replaces` on it.
    pub recorded: bool,
    /// `false` when no `replaces` could ever be recorded here: the record sits beneath a map's key,
    /// which the lock does not record.
    pub replaceable: bool,
    /// Where the entry stands against the lock (`unchanged`, `changed`, `notLocked`); absent with no
    /// readable lock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standing: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WireLockedSymbol {
    /// What the request found when it read `bynk.schema.lock`: `read`, `absent` (no lock) or
    /// `unreadable` (a lock that does not parse). `recorded` is `false` for the last two, which a
    /// client must not take for an unknown name.
    pub lock: LockWire,
    /// Whether a readable lock records the symbol as a live name. A name the lock already renamed
    /// away is not live: it appears in the new name's `renamed_from`.
    pub recorded: bool,
    /// What the name resolved to, when the lock has the owner: an agent class or an event, and for a
    /// name beneath one, what was asked about even when that field is not recorded. Absent when no
    /// recorded agent or event owns the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<SymbolKindWire>,
    /// The name the lock records the symbol under: what `replaces` must say. Absent when it is not
    /// recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The names the symbol was renamed from, most recent first. Empty when it never was.
    pub renamed_from: Vec<String>,
    /// #4981: for a field of a record type (`kind: recordField`), every locked entry that carries
    /// the record, sorted by entry and then path, so a client can diff it. Empty for any other
    /// answer. `recorded` is true only when there is a carrier and every carrier records the field.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub carriers: Vec<WireCarrier>,
    /// #4981: why a record field is not recorded when the lock cannot say: `lockPredatesPaths`, the
    /// lock records no per-path shapes for a carrier (it was written before they existed), so no
    /// path can match until a build rewrites it. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Read and parse the project's `bynk.schema.lock`, read-only: `Absent` for no file, `Unreadable` for
/// one that cannot be read or does not parse, `Read` with the registry otherwise.
pub fn read_registry(project_root: &Path) -> (LockWire, Option<SchemaRegistry>) {
    let path = crate::schema_lock::lock_path(project_root);
    match std::fs::read_to_string(&path) {
        Ok(text) => match bynk_check::schema_registry::parse_lock(Some(&text), project_root) {
            Ok(registry) => (LockWire::Read, Some(registry)),
            Err(_) => (LockWire::Unreadable, None),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (LockWire::Absent, None),
        Err(e) => {
            tracing::warn!("could not read {}: {e}", path.display());
            (LockWire::Unreadable, None)
        }
    }
}

/// #4986: whether `initializationOptions` set `contractAwareRename`, as `{ "bynk": {
/// "contractAwareRename": true } }` or the section itself: the client writes `replaces` when it
/// renames a locked field, so the server need not warn about the lost value.
pub fn contract_aware_rename(settings: &serde_json::Value) -> bool {
    settings
        .get("bynk")
        .unwrap_or(settings)
        .get("contractAwareRename")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// #4986: the warning for renaming the index symbol `key` (a record, event or agent `store` field is
/// a `Field` keyed `Owner.field` in its unit) when the lock records it as a live field: the stored
/// value does not follow the new name without `replaces <old>`. `None` for any other symbol, an
/// unrecorded field, or no registry (no lock, or one that does not read). It only warns; the rename
/// goes ahead.
pub fn lost_value_warning(
    registry: Option<&SchemaRegistry>,
    key: &bynk_check::index::SymbolKey,
    new_name: &str,
) -> Option<String> {
    if key.kind != bynk_check::index::SymbolKind::Field {
        return None;
    }
    let found = locate(registry?, &format!("{}.{}", key.unit, key.name));
    if !found.recorded
        || !matches!(
            found.kind,
            Some(SymbolKindWire::StoreField | SymbolKindWire::EventField)
        )
    {
        return None;
    }
    let old = found.name?;
    Some(format!(
        "`{old}` is recorded in bynk.schema.lock, so write `replaces {old}` on the field renamed to \
         `{new_name}`, or its stored value is lost on deploy."
    ))
}

/// #5006: the warning for renaming a field of an ordinary record type that locked entries carry,
/// when the lock records the field at one or more of them: the stored value does not follow the new
/// name without `replaces <old>`. `None` when no carrier records it (no locked entry reaches the
/// record, or the lock records none of its paths), so a record used only outside stored state, or
/// not yet locked, is not warned about.
pub fn record_lost_value_warning(
    registry: Option<&SchemaRegistry>,
    carriers: &[bynk_ide::boundary_uses::FieldCarrier],
    (old, new_name): (&str, &str),
) -> Option<String> {
    let verdict = judge_carriers(registry, carriers);
    let recorded: Vec<&WireCarrier> = verdict.carriers.iter().filter(|c| c.recorded).collect();
    let first = recorded.first()?;
    // Count distinct entries, not positions: one entry can carry the record at several places.
    let others = recorded
        .iter()
        .map(|c| c.entry.as_str())
        .filter(|e| *e != first.entry)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let more = match others {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    Some(format!(
        "`{old}` is recorded in bynk.schema.lock inside {}{more}, so write `replaces {old}` on the \
         field renamed to `{new_name}`, or its stored value is lost on deploy.",
        first.entry
    ))
}

/// The answer for `symbol` against `lock`, and the registry it was read from.
pub fn answer(lock: LockWire, registry: Option<&SchemaRegistry>, symbol: &str) -> WireLockedSymbol {
    let found = registry.map_or_else(Located::unrecorded, |r| locate(r, symbol));
    WireLockedSymbol {
        lock,
        recorded: lock == LockWire::Read && found.recorded,
        kind: found.kind,
        name: found.name,
        renamed_from: found.renamed_from,
        carriers: Vec::new(),
        reason: None,
    }
}

/// What the lock says of each carrier of a record's field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarrierVerdict {
    pub carriers: Vec<WireCarrier>,
    /// Some carrier's entry is in the lock but records no per-path shapes, so none of its paths
    /// can match.
    pub lock_predates_paths: bool,
    /// The names the lock records the field's path as renamed from, over the recorded carriers.
    pub renamed_from: Vec<String>,
}

impl CarrierVerdict {
    /// There is a carrier and every carrier records the field.
    pub fn all_recorded(&self) -> bool {
        !self.carriers.is_empty() && self.carriers.iter().all(|c| c.recorded)
    }

    /// At least one carrier records the field.
    pub fn any_recorded(&self) -> bool {
        self.carriers.iter().any(|c| c.recorded)
    }
}

/// The recorded fields of the lock's entry for `carrier`: an event's, or an agent class's current
/// shape's, as the (name, paths) of each. `None` when the lock has no such entry.
fn recorded_paths<'r>(
    registry: &'r SchemaRegistry,
    carrier: &bynk_ide::boundary_uses::FieldCarrier,
) -> Option<Vec<(&'r str, &'r [PathShape])>> {
    let key = carrier.entry();
    match carrier.kind {
        bynk_check::schema_registry::ChangeKind::Event => Some(
            registry
                .get(&key)?
                .fields
                .iter()
                .map(|f| (f.name.as_str(), f.paths.as_slice()))
                .collect(),
        ),
        bynk_check::schema_registry::ChangeKind::Agent => Some(
            registry
                .get_agent(&key)?
                .current()?
                .fields
                .iter()
                .map(|f| (f.name.as_str(), f.paths.as_slice()))
                .collect(),
        ),
    }
}

/// #4981: judge each carrier of a record's field against the lock: the field is recorded at a
/// carrier when the lock's entry records exactly that path under the top-level field it is rooted
/// at (the lock's own syntax, no name matching). No registry (no lock, or one that did not read)
/// records nothing.
pub fn judge_carriers(
    registry: Option<&SchemaRegistry>,
    carriers: &[bynk_ide::boundary_uses::FieldCarrier],
) -> CarrierVerdict {
    let mut lock_predates_paths = false;
    let mut renamed_from: Vec<String> = Vec::new();
    let wire = carriers
        .iter()
        .map(|c| {
            let root = c
                .path
                .split(['.', '#', '[', '?', '{', '|'])
                .next()
                .unwrap_or("");
            let fields = registry.and_then(|r| recorded_paths(r, c));
            let recorded_at = fields.as_ref().and_then(|fields| {
                fields
                    .iter()
                    .find(|(name, _)| *name == root)
                    .map(|(_, paths)| *paths)
            });
            let hit = recorded_at.and_then(|paths| paths.iter().find(|p| p.path == c.path));
            if recorded_at.is_some_and(<[PathShape]>::is_empty) {
                lock_predates_paths = true;
            }
            let recorded = c.replaceable() && hit.is_some();
            if let (true, Some(hit)) = (recorded, hit) {
                for old in hit.renamed_from.iter() {
                    if !renamed_from.contains(old) {
                        renamed_from.push(old.clone());
                    }
                }
            }
            WireCarrier {
                entry: c.entry(),
                kind: match c.kind {
                    bynk_check::schema_registry::ChangeKind::Event => CarrierKindWire::Event,
                    bynk_check::schema_registry::ChangeKind::Agent => CarrierKindWire::Agent,
                },
                path: c.path.clone(),
                recorded,
                replaceable: c.replaceable(),
                standing: c.standing.map(|s| s.name().to_string()),
            }
        })
        .collect();
    CarrierVerdict {
        carriers: wire,
        lock_predates_paths,
        renamed_from,
    }
}

/// #4981: the answer for a field of a record type that `carriers` carry. The caller has found at
/// least one carrier (a record no locked entry reaches answers nothing).
pub fn answer_record_field(
    lock: LockWire,
    registry: Option<&SchemaRegistry>,
    field: &str,
    carriers: &[bynk_ide::boundary_uses::FieldCarrier],
) -> WireLockedSymbol {
    let verdict = judge_carriers(registry, carriers);
    let recorded = lock == LockWire::Read && verdict.all_recorded();
    WireLockedSymbol {
        lock,
        recorded,
        kind: Some(SymbolKindWire::RecordField),
        name: recorded.then(|| field.to_string()),
        renamed_from: if recorded {
            verdict.renamed_from.clone()
        } else {
            Vec::new()
        },
        reason: (lock == LockWire::Read && !recorded && verdict.lock_predates_paths)
            .then(|| "lockPredatesPaths".to_string()),
        carriers: verdict.carriers,
    }
}

/// What the lock says about one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub kind: Option<SymbolKindWire>,
    pub recorded: bool,
    pub name: Option<String>,
    pub renamed_from: Vec<String>,
}

impl Located {
    fn unrecorded() -> Self {
        Self {
            kind: None,
            recorded: false,
            name: None,
            renamed_from: Vec::new(),
        }
    }

    fn asked(kind: SymbolKindWire) -> Self {
        Self {
            kind: Some(kind),
            ..Self::unrecorded()
        }
    }

    fn found(kind: SymbolKindWire, name: &str, renamed_from: &[String]) -> Self {
        Self {
            kind: Some(kind),
            recorded: true,
            name: Some(name.to_string()),
            renamed_from: renamed_from.to_vec(),
        }
    }
}

/// Which recorded owner a name starts with.
enum Owner<'a> {
    Agent(&'a AgentEntry),
    Event(&'a EventEntry),
}

/// Resolve `symbol` against the registry: the longest prefix that is a recorded agent class or event
/// (`unit.Name`, where the unit itself has dots) is the owner, and what follows is a field and, below
/// it, a position inside its value. A name that no recorded owner starts is not recorded.
pub fn locate(registry: &SchemaRegistry, symbol: &str) -> Located {
    let parts: Vec<&str> = symbol.split('.').collect();
    for end in (2..=parts.len()).rev() {
        let key = parts[..end].join(".");
        let owner = match (registry.get_agent(&key), registry.get(&key)) {
            (Some(agent), _) => Owner::Agent(agent),
            (None, Some(event)) => Owner::Event(event),
            (None, None) => continue,
        };
        let rest = &parts[end..];
        let own_name = parts[end - 1];
        return match (owner, rest) {
            (Owner::Agent(agent), []) => {
                Located::found(SymbolKindWire::Agent, own_name, &agent.renamed_from)
            }
            (Owner::Event(_), []) => Located::found(SymbolKindWire::Event, own_name, &[]),
            (Owner::Agent(agent), [field, inner @ ..]) => agent_field(agent, field, inner),
            (Owner::Event(event), [field, inner @ ..]) => event_field(event, field, inner),
        };
    }
    Located::unrecorded()
}

/// A path's name segments: the lock roots a position inside a list, option, map, result, sum or
/// multi-argument kind with markers on the segment (`items[]`, `maybe?`, `by{}`, `res|Ok`,
/// `prefs#1`), which carry no name, so they are cut off.
fn name_segments(path: &str) -> Vec<&str> {
    path.split('.')
        .map(|segment| {
            segment
                .split(['#', '[', '?', '{', '|'])
                .next()
                .unwrap_or(segment)
        })
        .collect()
}

/// A position inside a recorded value: the recorded paths are rooted at the field's name, with
/// container and sum markers between the names (`items[].name`), so a position is recorded when some
/// path has exactly these name segments. A path's own history is the one name it was renamed from, if
/// any; positions reached through different markers share the name, so their histories are joined.
fn nested(paths: &[PathShape], field: &str, inner: &[&str]) -> Located {
    let wanted: Vec<&str> = std::iter::once(field)
        .chain(inner.iter().copied())
        .collect();
    let mut history: Vec<String> = Vec::new();
    let mut recorded = false;
    for p in paths.iter().filter(|p| name_segments(&p.path) == wanted) {
        recorded = true;
        for old in p.renamed_from.iter() {
            if !history.contains(old) {
                history.push(old.clone());
            }
        }
    }
    if recorded {
        Located::found(
            SymbolKindWire::NestedField,
            inner.last().copied().unwrap_or(field),
            &history,
        )
    } else {
        Located::asked(SymbolKindWire::NestedField)
    }
}

/// A `store` field of the class's current recorded shape, or a position inside its value.
fn agent_field(agent: &AgentEntry, field: &str, inner: &[&str]) -> Located {
    let recorded = agent
        .current()
        .and_then(|shape| shape.fields.iter().find(|f| f.name == field));
    match (recorded, inner.is_empty()) {
        (Some(f), true) => Located::found(SymbolKindWire::StoreField, &f.name, &f.renamed_from),
        (None, true) => Located::asked(SymbolKindWire::StoreField),
        (Some(f), false) => nested(&f.paths, field, inner),
        (None, false) => Located::asked(SymbolKindWire::NestedField),
    }
}

/// A field of the event's recorded entry, or a position inside its value.
fn event_field(event: &EventEntry, field: &str, inner: &[&str]) -> Located {
    let recorded = event.fields.iter().find(|f| f.name == field);
    match (recorded, inner.is_empty()) {
        (Some(f), true) => Located::found(SymbolKindWire::EventField, &f.name, &f.renamed_from),
        (None, true) => Located::asked(SymbolKindWire::EventField),
        (Some(f), false) => nested(&f.paths, field, inner),
        (None, false) => Located::asked(SymbolKindWire::NestedField),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A lock recording an event with a renamed field and an agent class, renamed from `Basket`,
    /// whose current shape (version 2) holds `total` (renamed from `amount`, with a nested position
    /// that was renamed from `old`) and `note`; `owner` is only in the first version's shape.
    pub(crate) const LOCK: &str = "version = 2\n\n\
        [events.\"commerce.order.Paid\"]\nschema = 1\n\n\
        [[events.\"commerce.order.Paid\".fields]]\nname = \"orderId\"\ntype = \"String\"\n\
        default = false\nrenamed_from = [\"id\", \"legacyId\"]\n\n\
        [[events.\"commerce.order.Paid\".fields]]\nname = \"payer\"\ntype = \"{}\"\n\
        default = false\n\n\
        [[events.\"commerce.order.Paid\".fields.paths]]\npath = \"payer.email\"\ntype = \"String\"\n\
        renamed_from = \"mail\"\n\n\
        [agents.\"shop.cart.Cart\"]\nversion = 2\nfloor = 1\nrenamed_from = [\"Basket\"]\n\n\
        [[agents.\"shop.cart.Cart\".shapes]]\nversion = 1\nadditive = false\n\n\
        [[agents.\"shop.cart.Cart\".shapes.fields]]\nname = \"owner\"\nkind = \"Cell\"\n\
        type = \"String\"\nrefinement = \"String\"\n\n\
        [[agents.\"shop.cart.Cart\".shapes]]\nversion = 2\nadditive = true\n\n\
        [[agents.\"shop.cart.Cart\".shapes.fields]]\nname = \"note\"\nkind = \"Cell\"\n\
        type = \"String\"\nrefinement = \"String\"\n\n\
        [[agents.\"shop.cart.Cart\".shapes.fields]]\nname = \"total\"\nkind = \"Cell\"\n\
        type = \"{}\"\nrefinement = \"{}\"\nrenamed_from = [\"amount\", \"cost\"]\n\n\
        [[agents.\"shop.cart.Cart\".shapes.fields.paths]]\npath = \"total.sum\"\ntype = \"Int\"\n\
        renamed_from = \"old\"\n";

    fn registry() -> SchemaRegistry {
        bynk_check::schema_registry::parse_lock(Some(LOCK), Path::new("/p")).expect("a lock")
    }

    fn at(symbol: &str) -> Located {
        locate(&registry(), symbol)
    }

    #[test]
    fn an_agent_class_and_an_event_are_recorded_under_their_own_names() {
        let cart = at("shop.cart.Cart");
        assert_eq!(cart.kind, Some(SymbolKindWire::Agent));
        assert!(cart.recorded);
        assert_eq!(cart.name.as_deref(), Some("Cart"));
        // A class renamed from another keeps the history the lock records.
        assert_eq!(cart.renamed_from, ["Basket"]);

        let paid = at("commerce.order.Paid");
        assert_eq!(paid.kind, Some(SymbolKindWire::Event));
        assert!(paid.recorded);
        assert_eq!(paid.name.as_deref(), Some("Paid"));
        assert!(paid.renamed_from.is_empty());
    }

    #[test]
    fn a_field_is_recorded_when_the_current_shape_holds_it() {
        let total = at("shop.cart.Cart.total");
        assert_eq!(total.kind, Some(SymbolKindWire::StoreField));
        assert!(total.recorded);
        assert_eq!(total.name.as_deref(), Some("total"));
        // Most recent first, as the lock keeps it.
        assert_eq!(total.renamed_from, ["amount", "cost"]);
        assert!(at("shop.cart.Cart.note").recorded);

        let order_id = at("commerce.order.Paid.orderId");
        assert_eq!(order_id.kind, Some(SymbolKindWire::EventField));
        assert!(order_id.recorded);
        assert_eq!(order_id.renamed_from, ["id", "legacyId"]);
    }

    #[test]
    fn a_field_only_an_older_shape_held_is_not_recorded() {
        // `owner` was in version 1 and is not in the current shape, so a `replaces owner` would be
        // `bynk.field.replaces_unknown`, as the checker judges it against the current shape.
        let owner = at("shop.cart.Cart.owner");
        assert_eq!(owner.kind, Some(SymbolKindWire::StoreField));
        assert!(!owner.recorded);
        assert_eq!(owner.name, None);
        assert!(owner.renamed_from.is_empty());
        // A name the old name was renamed from is a history entry, not a recorded field.
        assert!(!at("shop.cart.Cart.amount").recorded);
        assert!(!at("commerce.order.Paid.id").recorded);
    }

    #[test]
    fn a_position_inside_a_value_is_recorded_by_its_path() {
        let sum = at("shop.cart.Cart.total.sum");
        assert_eq!(sum.kind, Some(SymbolKindWire::NestedField));
        assert!(sum.recorded);
        assert_eq!(sum.name.as_deref(), Some("sum"));
        assert_eq!(sum.renamed_from, ["old"]);
        let email = at("commerce.order.Paid.payer.email");
        assert!(
            email.recorded && email.renamed_from == ["mail"],
            "{email:?}"
        );
        // No such position, or beneath a field that is not recorded.
        let missing = at("shop.cart.Cart.total.nope");
        assert_eq!(missing.kind, Some(SymbolKindWire::NestedField));
        assert!(!missing.recorded);
        assert!(!at("shop.cart.Cart.owner.x").recorded);
    }

    #[test]
    fn a_name_no_recorded_owner_starts_says_nothing_of_its_kind() {
        for symbol in [
            "shop.cart.Gone",
            "shop.cart.Gone.total",
            "nowhere.Cart",
            "Cart",
            "",
        ] {
            let found = at(symbol);
            assert!(!found.recorded, "{symbol}");
            assert_eq!(found.kind, None, "{symbol}");
            assert_eq!(found.name, None, "{symbol}");
        }
    }

    #[test]
    fn the_unit_may_have_dots_and_the_longest_recorded_owner_wins() {
        // `shop.cart` is a unit, `Cart` an agent in it: the key is `shop.cart.Cart`, and a field
        // below it is `total`, not a unit segment.
        assert_eq!(
            at("shop.cart.Cart.total").kind,
            Some(SymbolKindWire::StoreField)
        );
        // A name that is also a prefix of a recorded owner's does not match it.
        assert!(!at("shop.cart").recorded);
    }

    #[test]
    fn a_lock_that_is_not_read_never_says_recorded() {
        let registry = registry();
        for lock in [LockWire::Absent, LockWire::Unreadable] {
            let none = answer(lock, None, "shop.cart.Cart");
            assert_eq!(none.lock, lock);
            assert!(!none.recorded && none.kind.is_none() && none.name.is_none());
            // Even a registry in hand cannot make an unread lock record anything.
            assert!(!answer(lock, Some(&registry), "shop.cart.Cart").recorded);
        }
        let read = answer(LockWire::Read, Some(&registry), "shop.cart.Cart");
        assert!(read.recorded && read.lock == LockWire::Read);
    }

    #[test]
    fn the_wire_shape_is_camel_case_and_omits_what_is_absent() {
        let registry = registry();
        let recorded = serde_json::to_value(answer(
            LockWire::Read,
            Some(&registry),
            "shop.cart.Cart.total",
        ))
        .unwrap();
        assert_eq!(
            recorded,
            serde_json::json!({
                "lock": "read",
                "recorded": true,
                "kind": "storeField",
                "name": "total",
                "renamedFrom": ["amount", "cost"],
            })
        );
        let unknown =
            serde_json::to_value(answer(LockWire::Absent, None, "shop.cart.Cart")).unwrap();
        assert_eq!(
            unknown,
            serde_json::json!({ "lock": "absent", "recorded": false, "renamedFrom": [] })
        );
    }

    /// A lock whose agent store has a `Map` and a `List` of records, the way `storage_paths` roots
    /// their positions (`prefs{}.size`, `items[].name`, a multi-argument kind's `#1`).
    const CONTAINER_LOCK: &str = "version = 2\n\n\
        [agents.\"shop.cart.Cart\"]\nversion = 1\nfloor = 1\n\n\
        [[agents.\"shop.cart.Cart\".shapes]]\nversion = 1\nadditive = false\n\n\
        [[agents.\"shop.cart.Cart\".shapes.fields]]\nname = \"prefs\"\nkind = \"Map\"\n\
        type = \"{}\"\nrefinement = \"{}\"\n\n\
        [[agents.\"shop.cart.Cart\".shapes.fields.paths]]\npath = \"prefs#1{}.size\"\ntype = \"Int\"\n\
        renamed_from = \"big\"\n\n\
        [[agents.\"shop.cart.Cart\".shapes.fields]]\nname = \"items\"\nkind = \"Cell\"\n\
        type = \"{}\"\nrefinement = \"{}\"\n\n\
        [[agents.\"shop.cart.Cart\".shapes.fields.paths]]\npath = \"items[].name\"\ntype = \"String\"\n";

    #[test]
    fn positions_inside_maps_lists_and_numbered_kinds_are_recorded_by_their_names() {
        let registry =
            bynk_check::schema_registry::parse_lock(Some(CONTAINER_LOCK), Path::new("/p"))
                .expect("a lock");
        let size = locate(&registry, "shop.cart.Cart.prefs.size");
        assert!(size.recorded, "{size:?}");
        assert_eq!(size.kind, Some(SymbolKindWire::NestedField));
        assert_eq!(size.renamed_from, ["big"]);
        assert!(locate(&registry, "shop.cart.Cart.items.name").recorded);
        assert!(!locate(&registry, "shop.cart.Cart.items.nope").recorded);
        assert!(!locate(&registry, "shop.cart.Cart.prefs.name").recorded);
    }

    #[test]
    fn a_name_the_lock_already_renamed_away_is_history_not_a_live_name() {
        // The checker accepts `total replaces amount` once the lock has applied it; the request
        // answers for live names, and the history is on the new name.
        assert!(!at("shop.cart.Cart.amount").recorded);
        assert!(
            at("shop.cart.Cart.total")
                .renamed_from
                .contains(&"amount".to_string())
        );
        assert!(!at("shop.cart.Basket").recorded);
        assert!(
            at("shop.cart.Cart")
                .renamed_from
                .contains(&"Basket".to_string())
        );
    }

    fn key(
        kind: bynk_check::index::SymbolKind,
        unit: &str,
        name: &str,
    ) -> bynk_check::index::SymbolKey {
        bynk_check::index::SymbolKey {
            unit: unit.to_string(),
            kind,
            name: name.to_string(),
        }
    }

    #[test]
    fn renaming_a_recorded_store_or_event_field_warns_and_anything_else_does_not() {
        use bynk_check::index::SymbolKind::{Field, Fn};
        let registry = registry();
        let warn = |k| lost_value_warning(Some(&registry), &k, "renamed");
        // A store field the current shape records, and an event field the entry records.
        let store = warn(key(Field, "shop.cart", "Cart.total")).expect("a store field warns");
        assert!(
            store.contains("`replaces total`") && store.contains("`renamed`"),
            "{store}"
        );
        assert!(warn(key(Field, "commerce.order", "Paid.orderId")).is_some());
        // A field only an older shape held, an unknown field, a record field of no recorded owner.
        assert!(warn(key(Field, "shop.cart", "Cart.owner")).is_none());
        assert!(warn(key(Field, "shop.cart", "Cart.nowhere")).is_none());
        assert!(warn(key(Field, "shop.cart", "Order.total")).is_none());
        // Not a field at all.
        assert!(warn(key(Fn, "shop.cart", "Cart.total")).is_none());
        // No lock, or one that did not read, has no registry and so no warning.
        assert!(lost_value_warning(None, &key(Field, "shop.cart", "Cart.total"), "x").is_none());
    }
}
