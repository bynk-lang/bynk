//! #2467: `bynk/contractDiff` — the contract-diff custom LSP request.
//!
//! Project-scoped, like `bynk/architectureModel`: the params carry a
//! `textDocument` only to resolve which project's committed round to read.
//! Two lists come back:
//!
//! - **`changes`**: every event and agent class whose shape differs from
//!   `bynk.schema.lock`, classified `compatible`, `breaking` or (#4987, for an agent class whose
//!   declaration sits in a file that does not parse) `unknown`. The
//!   classification is `bynk_check::schema_registry::diff_against_lock`,
//!   which reports the verdicts of the reconciliation `bynk check` runs; this
//!   module never decides what "breaking" means.
//! - **`services`**: each context's `on call` contract hash that differs from
//!   what `bynk.deploy.lock` records as live, per environment, as
//!   `changed`/`added`/`removed`. A hash says *whether* a contract moved, not
//!   whether the move is breaking (ADR 0491 compares hashes too), so a
//!   `changed` row also carries `compat` (#2485) when the ledger recorded the
//!   live contract's structure: `bynk_check::contract_compat::check_call` of
//!   the live contract (what its callers speak) against the one this source
//!   provides. No structure on record, no verdict.
//!
//! The ledger is read here, above the driver boundary, like the schema lock
//! (`schema_lock.rs`); read-only, on request, nothing cached.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use bynk_check::analysis::{ContractDiff, LockState, ProvidedContracts};
use bynk_check::contract_compat::{ServiceShape, check_call};
use bynk_check::index::{ProjectIndex, SymbolKey, SymbolKind};
use bynk_check::schema_registry::{BoundaryChange, ChangeClass, ChangeKind};
use serde::{Deserialize, Serialize};

pub use crate::architecture_request::WireLoc as CdLoc;

/// The deploy ledger's file name, at the project root.
pub(crate) const LEDGER_FILE: &str = "bynk.deploy.lock";

/// The `bynk/contractDiff` request payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractDiffParams {
    pub text_document: tower_lsp::lsp_types::TextDocumentIdentifier,
}

/// What the ledger read gave: the diff against it is only as good as this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LedgerState {
    /// No `bynk.deploy.lock`: nothing has been deployed from this checkout.
    Absent,
    /// Present but not parseable here; the services list is empty.
    Unreadable,
    Read,
}

/// [`LockState`] on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LockWire {
    Absent,
    Unreadable,
    Read,
}

/// The wire names of a change row's `class` (the editor contract's `lspWire.contractDiff.changeClass`).
pub const COMPATIBLE: &str = "compatible";
pub const BREAKING: &str = "breaking";
pub const UNKNOWN: &str = "unknown";
pub const CHANGE_CLASSES: [&str; 3] = [COMPATIBLE, BREAKING, UNKNOWN];

/// The wire names of a service row's `status` (`lspWire.contractDiff.serviceStatus`).
pub const ADDED: &str = "added";
pub const CHANGED: &str = "changed";
pub const REMOVED: &str = "removed";
pub const SERVICE_STATUSES: [&str; 4] = [ADDED, CHANGED, REMOVED, UNKNOWN];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CdChange {
    /// `event` or `agent`.
    pub kind: &'static str,
    pub unit: String,
    pub name: String,
    /// `compatible`, `breaking` or `unknown` ([`CHANGE_CLASSES`]).
    pub class: &'static str,
    pub locked_version: i64,
    pub detail: String,
    pub loc: Option<CdLoc>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CdService {
    pub environment: String,
    /// The providing context, qualified.
    pub context: String,
    pub service: String,
    /// `changed`, `added` (not in the live record), `removed` (in the live
    /// record, no longer provided) or `unknown` (in the live record, and the file that would declare
    /// it does not parse, so it is not known to be removed; `loc` is that file when there is one).
    pub status: &'static str,
    /// The hash the ledger records as live; `None` for `added`.
    pub live: Option<String>,
    /// The hash this source provides; `None` for `removed` and `unknown`.
    pub current: Option<String>,
    /// #2485: for a `changed` row, whether callers of the live contract still
    /// work against this source's, when the ledger recorded the live
    /// contract's structure. `None` otherwise.
    pub compat: Option<CdCompat>,
    pub loc: Option<CdLoc>,
}

/// A service change's compatibility verdict and the reasons behind it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CdCompat {
    /// `compatible` or `breaking`.
    pub verdict: &'static str,
    /// One line per difference, breaking ones first.
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CdModel {
    /// Whether there is a readable `bynk.schema.lock` to diff events and
    /// agents against.
    pub lock: LockWire,
    pub ledger: LedgerState,
    pub changes: Vec<CdChange>,
    pub services: Vec<CdService>,
}

/// The slice of `bynk.deploy.lock` this view reads. No `deny_unknown_fields`:
/// the `bynk` CLI owns the format and adds to it.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Ledger {
    #[serde(default)]
    pub(crate) environments: BTreeMap<String, LedgerEnvironment>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct LedgerEnvironment {
    #[serde(default)]
    pub(crate) workers: BTreeMap<String, LedgerWorker>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct LedgerWorker {
    /// `None`: a push that recorded no contracts. Silence is not a match
    /// (ADR 0491), so such a Worker yields no row.
    #[serde(default)]
    pub(crate) contracts: Option<BTreeMap<String, String>>,
    /// #2485: the structure behind each hash in `contracts`, by service.
    #[serde(default)]
    shapes: BTreeMap<String, String>,
    /// #5025: for a group's Worker, the member that provides each service in `contracts`. Absent
    /// for a Worker of one context and for a ledger written before the field.
    #[serde(default)]
    contract_owners: BTreeMap<String, String>,
    /// #3562: the contexts a group's Worker held as of the push that recorded it. Empty for a context
    /// on a Worker of its own, and for a ledger written before groups.
    #[serde(default)]
    contexts: Vec<String>,
}

/// Read `bynk.deploy.lock` for the project, read-only.
pub(crate) fn read_ledger(project_root: &Path) -> (LedgerState, Option<String>) {
    match std::fs::read_to_string(project_root.join(LEDGER_FILE)) {
        Ok(text) => (LedgerState::Read, Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (LedgerState::Absent, None),
        Err(e) => {
            tracing::warn!("could not read {LEDGER_FILE}: {e}");
            (LedgerState::Unreadable, None)
        }
    }
}

/// Where `unit`'s `kind` symbol `name` is declared, as a wire location, when the index and the
/// round's snapshots know it.
pub(crate) fn symbol_loc(
    index: &ProjectIndex,
    snapshots: &HashMap<PathBuf, String>,
    project_root: &Path,
    unit: &str,
    kind: SymbolKind,
    name: &str,
) -> Option<CdLoc> {
    let key = SymbolKey {
        unit: unit.to_string(),
        kind,
        name: name.to_string(),
    };
    let def = index.symbols.get(&key)?.def.as_ref()?;
    let text = snapshots.get(&def.path)?;
    let uri = tower_lsp::lsp_types::Url::from_file_path(project_root.join(&def.path)).ok()?;
    Some(CdLoc {
        uri,
        range: crate::position::span_to_range(text, def.span),
    })
}

/// #4987: the start of `file` (a project-relative path the round read), where an `unknown` row
/// points: the file that does not parse and could declare the type.
pub(crate) fn unparsed_loc(
    project_root: &Path,
    snapshots: &HashMap<PathBuf, String>,
    file: &Path,
) -> Option<CdLoc> {
    snapshots.get(file)?;
    let uri = tower_lsp::lsp_types::Url::from_file_path(project_root.join(file)).ok()?;
    Some(CdLoc {
        uri,
        range: tower_lsp::lsp_types::Range::default(),
    })
}

/// Lower the round's [`ContractDiff`] (and the ledger text, if any) to the
/// wire model.
pub fn to_wire(
    diff: &ContractDiff,
    ledger: (LedgerState, Option<&str>),
    project_root: &Path,
    index: &ProjectIndex,
    snapshots: &HashMap<PathBuf, String>,
) -> CdModel {
    let loc_of = |unit: &str, kind: SymbolKind, name: &str| {
        symbol_loc(index, snapshots, project_root, unit, kind, name)
    };

    let changes = diff
        .changes
        .iter()
        .map(|c: &BoundaryChange| CdChange {
            kind: match c.kind {
                ChangeKind::Event => "event",
                ChangeKind::Agent => "agent",
            },
            unit: c.unit.clone(),
            name: c.name.clone(),
            class: match c.class {
                ChangeClass::Compatible => COMPATIBLE,
                ChangeClass::Breaking => BREAKING,
                ChangeClass::Unknown => UNKNOWN,
            },
            locked_version: c.locked_version,
            detail: c.detail.clone(),
            loc: match &c.unparsed_file {
                // #4987: the declaration is not known, so point at the one file that does not parse.
                Some(file) => unparsed_loc(project_root, snapshots, file),
                None => loc_of(
                    &c.unit,
                    match c.kind {
                        ChangeKind::Event => SymbolKind::Type,
                        ChangeKind::Agent => SymbolKind::Agent,
                    },
                    &c.name,
                ),
            },
        })
        .collect();

    let (state, text) = ledger;
    let mut state = state;
    let mut services = Vec::new();
    if let Some(text) = text {
        match toml::from_str::<Ledger>(text) {
            Ok(ledger) => {
                let file_loc = |files: &[PathBuf]| match files {
                    [file] => unparsed_loc(project_root, snapshots, file),
                    _ => None,
                };
                services = service_rows(diff, &ledger, (&loc_of, &file_loc));
            }
            Err(e) => {
                tracing::warn!("could not parse {LEDGER_FILE}: {e}");
                state = LedgerState::Unreadable;
            }
        }
    }

    CdModel {
        lock: match diff.lock {
            LockState::Absent => LockWire::Absent,
            LockState::Unreadable => LockWire::Unreadable,
            LockState::Read => LockWire::Read,
        },
        ledger: state,
        changes,
        services,
    }
}

/// #2485: do callers of the contract the ledger recorded as live still work
/// against the one this source provides? Both shapes must be on record and
/// hash to the hashes beside them; otherwise there is no verdict.
fn classify(
    live: &LedgerWorker,
    current: &bynk_check::analysis::ProvidedContracts,
    service: &str,
    live_hash: &str,
    current_hash: &str,
) -> Option<CdCompat> {
    let old = ServiceShape::from_text_checked(live.shapes.get(service)?, live_hash)?;
    let new = ServiceShape::from_text_checked(current.shapes.get(service)?, current_hash)?;
    let c = check_call(&old, &new);
    Some(CdCompat {
        verdict: c.verdict.name(),
        reasons: c.lines(),
    })
}

/// Where a symbol is declared, as a wire location.
type SymbolLoc<'a> = dyn Fn(&str, SymbolKind, &str) -> Option<CdLoc> + 'a;
/// Where an `unknown` row points: the one file in the candidates, if there is exactly one.
type FileLoc<'a> = dyn Fn(&[PathBuf]) -> Option<CdLoc> + 'a;

/// A live service the source no longer provides: `removed`, or `unknown` when `hidden` (the files
/// that could declare it, from the round's [`bynk_check::unparsed::UnparsedAttribution`]) says a
/// parse failure accounts for it.
fn gone_row(
    environment: &str,
    context: &str,
    service: &str,
    live: &str,
    hidden: Option<Vec<PathBuf>>,
    file_loc: &dyn Fn(&[PathBuf]) -> Option<CdLoc>,
) -> CdService {
    CdService {
        environment: environment.to_string(),
        context: context.to_string(),
        service: service.to_string(),
        status: if hidden.is_some() { UNKNOWN } else { REMOVED },
        live: Some(live.to_string()),
        current: None,
        compat: None,
        loc: hidden.and_then(|files| file_loc(&files)),
    }
}

/// The contexts the project provides services from, by the Worker they deploy to (#5025): a
/// `[deploy.workers]` group is several contexts in one Worker, whose live record names every member's
/// services by bare name, so the record is judged against the group, never against one member.
/// In order of each Worker's first context.
fn workers_of(diff: &ContractDiff) -> Vec<(&str, Vec<(&String, &ProvidedContracts)>)> {
    let mut workers: Vec<(&str, Vec<(&String, &ProvidedContracts)>)> = Vec::new();
    for (context, current) in &diff.services {
        match workers.iter_mut().find(|(w, _)| *w == current.worker) {
            Some((_, members)) => members.push((context, current)),
            None => workers.push((&current.worker, vec![(context, current)])),
        }
    }
    workers
}

/// Compare what each Worker's contexts provide with the Worker's live record. The Worker for a
/// context is named as the deploy gate names it.
fn service_rows(
    diff: &ContractDiff,
    ledger: &Ledger,
    locs: (&SymbolLoc<'_>, &FileLoc<'_>),
) -> Vec<CdService> {
    let mut rows = Vec::new();
    let workers = workers_of(diff);
    for (environment, env) in &ledger.environments {
        for (key, members) in &workers {
            if let Some(record) = env.workers.get(*key) {
                worker_rows(&mut rows, (environment, key, record), members, diff, locs);
            }
        }
        // A live Worker no current context maps to: its context was deleted
        // or renamed, so everything it provides is gone.
        for (worker, record) in &env.workers {
            if workers.iter().any(|(w, _)| w == worker) {
                continue;
            }
            // #5022: a file with a broken unit header could be this Worker's context.
            let hidden = diff.unparsed_workers.get(worker).cloned();
            for (service, l) in record.contracts.iter().flatten() {
                rows.push(gone_row(
                    environment,
                    worker,
                    service,
                    l,
                    hidden.clone(),
                    locs.1,
                ));
            }
        }
    }
    rows
}

/// One live Worker's rows: each member's own services against the record, then what the record has
/// that no member provides now. That is judged once for the Worker (#5025): the record holds every
/// member's services, so a sibling's service is not this member's to have removed.
fn worker_rows(
    rows: &mut Vec<CdService>,
    (environment, key, worker): (&str, &str, &LedgerWorker),
    members: &[(&String, &ProvidedContracts)],
    diff: &ContractDiff,
    (loc_of, file_loc): (&SymbolLoc<'_>, &FileLoc<'_>),
) {
    let Some(live) = worker.contracts.as_ref() else {
        return;
    };
    for (context, current) in members {
        for (service, hash) in &current.hashes {
            let (status, recorded) = match live.get(service) {
                Some(l) if l == hash => continue,
                Some(l) => (CHANGED, Some(l.clone())),
                None => (ADDED, None),
            };
            let compat = recorded
                .as_deref()
                .and_then(|live_hash| classify(worker, current, service, live_hash, hash));
            rows.push(CdService {
                environment: environment.to_string(),
                context: (*context).clone(),
                service: service.clone(),
                status,
                live: recorded,
                current: Some(hash.clone()),
                compat,
                loc: loc_of(context, SymbolKind::Service, service),
            });
        }
    }
    for (service, l) in live {
        if members.iter().any(|(_, c)| c.hashes.contains_key(service)) {
            continue;
        }
        // #5022: a service in a declaration, or a file, that does not parse is not known to be
        // removed: by the declaration recovery skipped in any member, or, for a member whose unit
        // header does not parse, the files that could be the Worker's.
        let owner = worker.contract_owners.get(service);
        let hidden = match owner {
            // The ledger says whose it was: only that context's own parse failure can hide it.
            Some(owner) => diff.unparsed.hides(&format!("{owner}.{service}")),
            None => members
                .iter()
                .find_map(|(context, _)| diff.unparsed.hides(&format!("{context}.{service}"))),
        }
        .or_else(|| diff.unparsed_workers.get(key).cloned());
        // A Worker of one context says which; a group's record says it only from #5025 on, and
        // otherwise the row names the Worker.
        // "One context" is what the record says (it lists a group's members), not how many members
        // are left in the source: a group that lost a member still has a group's record.
        let context = match (owner, members) {
            (Some(owner), _) => owner.as_str(),
            (None, [(only, _)]) if worker.contexts.len() <= 1 => only.as_str(),
            (None, _) => key,
        };
        rows.push(gone_row(environment, context, service, l, hidden, file_loc));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn diff_with(context: &str, services: &[(&str, &str)]) -> ContractDiff {
        ContractDiff {
            lock: LockState::Read,
            changes: Vec::new(),
            locked_events: BTreeSet::new(),
            locked_agents: BTreeSet::new(),
            event_versions: BTreeMap::new(),
            agent_versions: BTreeMap::new(),
            services: BTreeMap::from([(
                context.to_string(),
                ProvidedContracts {
                    worker: context.replace('.', "-"),
                    hashes: services
                        .iter()
                        .map(|(s, h)| (s.to_string(), h.to_string()))
                        .collect(),
                    shapes: BTreeMap::new(),
                },
            )]),
            ..ContractDiff::default()
        }
    }

    fn model(diff: &ContractDiff, ledger: &str) -> CdModel {
        to_wire(
            diff,
            (LedgerState::Read, Some(ledger)),
            Path::new("/p"),
            &ProjectIndex::default(),
            &HashMap::new(),
        )
    }

    const LEDGER: &str = r#"
version = 1
[environments.default.workers.shop-billing]
deployed = true
[environments.default.workers.shop-billing.contracts]
charge = "aaaa"
refund = "bbbb"
"#;

    #[test]
    fn an_unchanged_hash_yields_no_row() {
        let m = model(
            &diff_with("shop.billing", &[("charge", "aaaa"), ("refund", "bbbb")]),
            LEDGER,
        );
        assert!(m.services.is_empty());
        assert_eq!(m.ledger, LedgerState::Read);
    }

    #[test]
    fn a_moved_hash_without_recorded_structure_is_changed_with_no_verdict() {
        let m = model(
            &diff_with("shop.billing", &[("charge", "cccc"), ("refund", "bbbb")]),
            LEDGER,
        );
        assert_eq!(m.services.len(), 1);
        let row = &m.services[0];
        assert_eq!((row.status, row.service.as_str()), ("changed", "charge"));
        assert_eq!(row.live.as_deref(), Some("aaaa"));
        assert_eq!(row.current.as_deref(), Some("cccc"));
        assert!(row.compat.is_none(), "hashes alone cannot be classified");
    }

    /// #2485: with the live structure on record, a `changed` row says whether
    /// the change is compatible, and why.
    #[test]
    fn a_changed_service_with_recorded_structure_is_classified() {
        use bynk_check::contract_compat::{Field, ServiceShape, Shape};
        let shape = |extra: bool| {
            let mut fields = vec![Field {
                name: "ok".into(),
                ty: Shape::Base("Bool".into()),
                preds: Vec::new(),
                defaulted: false,
                renamed_from: Vec::new(),
            }];
            if extra {
                fields.push(Field {
                    name: "at".into(),
                    ty: Shape::Base("Int".into()),
                    preds: Vec::new(),
                    defaulted: false,
                    renamed_from: Vec::new(),
                });
                fields.sort_by_key(|f| f.name.clone());
            }
            ServiceShape {
                name: "charge".into(),
                params: Vec::new(),
                ret: Shape::Record {
                    name: "Receipt".into(),
                    fields,
                },
            }
        };
        let (old, new) = (shape(false), shape(true));
        let ledger = format!(
            "version = 1\n[environments.default.workers.shop-billing]\ndeployed = true\n\
             [environments.default.workers.shop-billing.contracts]\ncharge = \"{}\"\n\
             [environments.default.workers.shop-billing.shapes]\ncharge = '{}'\n",
            old.hash(),
            old.to_text()
        );
        let mut diff = diff_with("shop.billing", &[("charge", &new.hash())]);
        let provided = diff.services.get_mut("shop.billing").unwrap();
        provided.shapes.insert("charge".into(), new.to_text());
        let m = model(&diff, &ledger);
        let c = m.services[0].compat.as_ref().expect("classified");
        assert_eq!(c.verdict, "compatible", "{c:?}");
        assert!(c.reasons[0].contains("response.at"), "{c:?}");
        // The reverse is a removal the old callers cannot read.
        let mut diff = diff_with("shop.billing", &[("charge", &old.hash())]);
        diff.services
            .get_mut("shop.billing")
            .unwrap()
            .shapes
            .insert("charge".into(), old.to_text());
        let ledger = ledger
            .replace(&old.hash(), &new.hash())
            .replace(&old.to_text(), &new.to_text());
        let m = model(&diff, &ledger);
        let c = m.services[0].compat.as_ref().expect("classified");
        assert_eq!(c.verdict, "breaking", "{c:?}");
    }

    #[test]
    fn added_and_removed_services_are_reported() {
        let m = model(
            &diff_with("shop.billing", &[("charge", "aaaa"), ("void", "dddd")]),
            LEDGER,
        );
        let by: Vec<_> = m
            .services
            .iter()
            .map(|r| (r.status, r.service.as_str()))
            .collect();
        assert_eq!(by, vec![("added", "void"), ("removed", "refund")]);
    }

    #[test]
    fn a_context_that_dropped_its_last_service_reports_it_removed() {
        let m = model(&diff_with("shop.billing", &[]), LEDGER);
        let by: Vec<_> = m
            .services
            .iter()
            .map(|r| (r.status, r.service.as_str()))
            .collect();
        assert_eq!(by, vec![("removed", "charge"), ("removed", "refund")]);
    }

    #[test]
    fn a_worker_with_no_current_context_reports_its_services_removed() {
        // `shop.billing` was deleted or renamed: only `shop.orders` remains.
        let m = model(&diff_with("shop.orders", &[("place", "eeee")]), LEDGER);
        let by: Vec<_> = m
            .services
            .iter()
            .map(|r| (r.status, r.context.as_str(), r.service.as_str()))
            .collect();
        assert_eq!(
            by,
            vec![
                ("removed", "shop-billing", "charge"),
                ("removed", "shop-billing", "refund")
            ]
        );
    }

    #[test]
    fn a_context_with_no_live_record_yields_nothing() {
        // `shop.orders` has no Worker in the ledger; `shop.billing` matches.
        let mut diff = diff_with("shop.billing", &[("charge", "aaaa"), ("refund", "bbbb")]);
        diff.services.insert(
            "shop.orders".to_string(),
            ProvidedContracts {
                worker: "shop-orders".to_string(),
                hashes: BTreeMap::from([("place".to_string(), "eeee".to_string())]),
                shapes: BTreeMap::new(),
            },
        );
        let m = model(&diff, LEDGER);
        assert!(m.services.is_empty(), "silence is not a match");
    }

    #[test]
    fn an_unparseable_ledger_is_reported_not_guessed() {
        let m = model(
            &diff_with("shop.billing", &[("charge", "cccc")]),
            "not toml [",
        );
        assert_eq!(m.ledger, LedgerState::Unreadable);
        assert!(m.services.is_empty());
    }

    /// A diff whose contexts all deploy to Worker `core` (a `[deploy.workers.core]` group), each with
    /// its own services.
    fn group_diff(members: &[(&str, &[(&str, &str)])]) -> ContractDiff {
        let mut diff = diff_with("shop.cart", &[]);
        diff.services.clear();
        for (context, services) in members {
            diff.services.insert(
                (*context).to_string(),
                ProvidedContracts {
                    worker: "core".to_string(),
                    hashes: services
                        .iter()
                        .map(|(s, h)| (s.to_string(), h.to_string()))
                        .collect(),
                    shapes: BTreeMap::new(),
                },
            );
        }
        diff
    }

    const GROUP_LEDGER: &str = r#"
version = 1
[environments.default.workers.core]
deployed = true
[environments.default.workers.core.contracts]
charge = "aaaa"
price = "bbbb"
"#;

    /// #5025: the Worker's record holds every member's services, so a group with no change shows no
    /// rows, rather than each member's services as removed from the other.
    #[test]
    fn a_worker_group_with_no_change_has_no_removed_rows() {
        let diff = group_diff(&[
            ("shop.billing", &[("charge", "aaaa")]),
            ("shop.pricing", &[("price", "bbbb")]),
        ]);
        let m = model(&diff, GROUP_LEDGER);
        assert!(m.services.is_empty(), "{:?}", m.services);
    }

    /// #5025: a service really removed from one member is one row, not one per member, and a
    /// changed or added one is attributed to the member that provides it.
    #[test]
    fn a_real_removal_in_a_worker_group_is_one_row() {
        let diff = group_diff(&[
            ("shop.billing", &[("charge", "aaaa")]),
            ("shop.pricing", &[]),
        ]);
        let m = model(&diff, GROUP_LEDGER);
        assert_eq!(m.services.len(), 1, "{:?}", m.services);
        assert_eq!(
            (m.services[0].service.as_str(), m.services[0].status),
            ("price", "removed")
        );
        // The group's record does not say which member owned it: the row names the Worker.
        assert_eq!(m.services[0].context, "core");

        let diff = group_diff(&[
            ("shop.billing", &[("charge", "cccc"), ("refund", "dddd")]),
            ("shop.pricing", &[("price", "bbbb")]),
        ]);
        let m = model(&diff, GROUP_LEDGER);
        let rows: Vec<_> = m
            .services
            .iter()
            .map(|s| (s.context.as_str(), s.service.as_str(), s.status))
            .collect();
        assert_eq!(
            rows,
            [
                ("shop.billing", "charge", "changed"),
                ("shop.billing", "refund", "added"),
            ]
        );
    }

    /// #5025: a ledger that records which member provided each service attributes the removal to it,
    /// and a service another member still provides is not removed at all.
    #[test]
    fn a_removal_in_a_worker_group_is_attributed_when_the_ledger_records_the_owner() {
        let owned = r#"
version = 1
[environments.default.workers.core]
deployed = true
[environments.default.workers.core.contracts]
charge = "aaaa"
price = "bbbb"
[environments.default.workers.core.contract_owners]
charge = "shop.billing"
price = "shop.pricing"
"#;
        let diff = group_diff(&[
            ("shop.billing", &[("charge", "aaaa")]),
            ("shop.pricing", &[]),
        ]);
        let m = model(&diff, owned);
        assert_eq!(m.services.len(), 1, "{:?}", m.services);
        assert_eq!(
            (
                m.services[0].context.as_str(),
                m.services[0].service.as_str(),
                m.services[0].status
            ),
            ("shop.pricing", "price", "removed")
        );
        // No change: no rows, owners or not.
        let diff = group_diff(&[
            ("shop.billing", &[("charge", "aaaa")]),
            ("shop.pricing", &[("price", "bbbb")]),
        ]);
        assert!(model(&diff, owned).services.is_empty());
    }

    /// #5025: a group that deployed as one Worker and lost a member from the source is still a
    /// group's record: the one removed service is the Worker's, not the remaining member's.
    #[test]
    fn a_group_that_lost_a_member_does_not_blame_the_remaining_one() {
        let grouped = r#"
version = 1
[environments.default.workers.core]
deployed = true
contexts = ["shop.billing", "shop.pricing"]
[environments.default.workers.core.contracts]
charge = "aaaa"
price = "bbbb"
"#;
        // `shop.pricing` is gone from the source; only `shop.billing` maps to `core` now.
        let diff = group_diff(&[("shop.billing", &[("charge", "aaaa")])]);
        let m = model(&diff, grouped);
        assert_eq!(m.services.len(), 1, "{:?}", m.services);
        assert_eq!(
            (
                m.services[0].context.as_str(),
                m.services[0].service.as_str()
            ),
            ("core", "price")
        );
        // A Worker of one context (no members listed) still names that context.
        let single = grouped.replace("contexts = [\"shop.billing\", \"shop.pricing\"]\n", "");
        let m = model(&diff, &single);
        assert_eq!(m.services[0].context, "shop.billing");
    }

    /// An unparsed declaration of `service` in `unit`.
    fn unparsed_in(unit: &str, service: &str) -> bynk_check::unparsed::UnparsedAttribution {
        let broken = HashMap::from([(unit.to_string(), vec![service.to_string()])]);
        bynk_check::unparsed::UnparsedAttribution::new(&[], &broken, &[], &[])
    }

    /// #5025 with #5022: when the ledger names the member that provided a service, only that
    /// member's own parse failure can hide its removal; without owners any member's can.
    #[test]
    fn an_unparsed_declaration_hides_a_removal_only_in_the_owner_when_the_owner_is_recorded() {
        let owned = r#"
version = 1
[environments.default.workers.core]
deployed = true
contexts = ["shop.billing", "shop.pricing"]
[environments.default.workers.core.contracts]
charge = "aaaa"
price = "bbbb"
[environments.default.workers.core.contract_owners]
charge = "shop.billing"
price = "shop.pricing"
"#;
        let unowned = owned
            .lines()
            .filter(|l| {
                !l.contains("contract_owners")
                    && !l.starts_with("charge = \"shop")
                    && !l.starts_with("price = \"shop")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let row = |diff: &ContractDiff, ledger: &str| {
            let m = model(diff, ledger);
            assert_eq!(m.services.len(), 1, "{:?}", m.services);
            (m.services[0].context.clone(), m.services[0].status)
        };
        let mut diff = group_diff(&[
            ("shop.billing", &[("charge", "aaaa")]),
            ("shop.pricing", &[]),
        ]);
        // A declaration named `price` that did not parse in `shop.billing`, which does not own it.
        diff.unparsed = unparsed_in("shop.billing", "price");
        assert_eq!(row(&diff, owned), ("shop.pricing".to_string(), "removed"));
        // Without owners the record cannot say it is not billing's: not known to be removed.
        assert_eq!(row(&diff, &unowned), ("core".to_string(), "unknown"));
        // In the owner: unknown, and attributed to it.
        diff.unparsed = unparsed_in("shop.pricing", "price");
        assert_eq!(row(&diff, owned), ("shop.pricing".to_string(), "unknown"));
    }

    /// #5021, #5022: the editor contract's `lspWire` section records the closed sets of strings the
    /// requests put on the wire, in wire order; they are the constants the rows are built from.
    #[test]
    fn the_editor_contract_records_the_wire_enums() {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("editor-contract.json"),
        )
        .unwrap();
        let contract: serde_json::Value = serde_json::from_str(&text).unwrap();
        let wire = &contract["lspWire"];
        assert_eq!(
            wire["contractDiff"]["changeClass"],
            serde_json::json!(CHANGE_CLASSES)
        );
        assert_eq!(
            wire["contractDiff"]["serviceStatus"],
            serde_json::json!(SERVICE_STATUSES)
        );
        assert_eq!(
            wire["agentShape"]["declaredStatus"],
            serde_json::json!(crate::agent_shape_request::DECLARED_STATUSES)
        );
    }
}
