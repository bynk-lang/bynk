//! #3688: `bynk/boundaryUses` — which locked and deployed boundary entries reach a type, changed
//! or not.
//!
//! Where `bynk/contractDiff` lists what differs from `bynk.schema.lock` and `bynk.deploy.lock`,
//! this lists, for one declared type, every event, agent class and `on call` service whose shape
//! reaches it, with its standing: unchanged, changed, or not yet locked or deployed. The walk is
//! over the current source ([`bynk_ide::boundary_uses`]); the standing comes from the round's lock
//! read and from the deploy ledger, read here above the driver boundary as `bynk/contractDiff`
//! reads it, read-only, on request, nothing cached. Nothing is read from an account.
//!
//! Only `on call` services: the ledger records contracts for those alone, and the routes that
//! carry a type are what `bynk/wireContract` reports.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bynk_check::analysis::{ContractDiff, LockState};
use bynk_check::index::{ProjectIndex, SymbolKind};
use bynk_ide::boundary_uses::{BoundaryUses, EntryUse, ServiceUse};
use serde::{Deserialize, Serialize};

use crate::contract_diff_request::{CdLoc, LEDGER_FILE, Ledger, LedgerState, LockWire, symbol_loc};

/// The `bynk/boundaryUses` request params: the type is named by a position in a document or,
/// instead, by its qualified name (`unit.Name`); a name wins when both are given.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundaryUsesParams {
    pub text_document: tower_lsp::lsp_types::TextDocumentIdentifier,
    #[serde(default)]
    pub position: Option<tower_lsp::lsp_types::Position>,
    #[serde(default, rename = "type")]
    pub type_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WireEntryUse {
    pub unit: String,
    /// The event's or the agent class's name.
    pub name: String,
    pub paths: Vec<String>,
    /// `unchanged`, `changed` or `notLocked`; absent when there is no readable lock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standing: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked_version: Option<i64>,
    pub loc: Option<CdLoc>,
}

/// A service's standing in one environment of the deploy ledger.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WireDeployed {
    pub environment: String,
    /// `unchanged` (the live contract hash is this source's), `changed`, or `notDeployed`.
    pub standing: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WireServiceUse {
    pub context: String,
    pub service: String,
    pub positions: Vec<String>,
    pub deployed: Vec<WireDeployed>,
    pub loc: Option<CdLoc>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WireBoundaryUses {
    #[serde(rename = "type")]
    pub type_name: String,
    pub lock: LockWire,
    pub ledger: LedgerState,
    pub events: Vec<WireEntryUse>,
    pub agents: Vec<WireEntryUse>,
    pub services: Vec<WireServiceUse>,
}

/// A service's standing in every environment the ledger records a contract set for. A Worker the
/// environment has no record of is `notDeployed`; one whose push recorded no contracts says
/// nothing (silence is not a match, ADR 0491), as `bynk/contractDiff` treats it. The hash alone
/// decides: a ledger from before structures were recorded (#3112, #2485) is read the same way.
fn deployed(use_: &ServiceUse, ledger: &Ledger) -> Vec<WireDeployed> {
    // A service the round has no hash or Worker for was never compared with anything: no standing.
    let Some(hash) = use_.hash.as_ref().filter(|_| !use_.worker.is_empty()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (environment, env) in &ledger.environments {
        let standing = match env.workers.get(&use_.worker) {
            None => "notDeployed",
            Some(worker) => {
                let Some(live) = worker.contracts.as_ref() else {
                    continue;
                };
                match live.get(&use_.service) {
                    Some(l) if l == hash => "unchanged",
                    Some(_) => "changed",
                    None => "notDeployed",
                }
            }
        };
        out.push(WireDeployed {
            environment: environment.clone(),
            standing,
        });
    }
    out
}

/// Lower [`BoundaryUses`] to the wire, joining the ledger. `ledger` is what
/// `contract_diff_request::read_ledger` gave.
pub fn to_wire(
    uses: &BoundaryUses,
    diff: &ContractDiff,
    ledger: (LedgerState, Option<&str>),
    project_root: &Path,
    index: &ProjectIndex,
    snapshots: &HashMap<PathBuf, String>,
) -> WireBoundaryUses {
    let (mut state, text) = ledger;
    let mut parsed = None;
    if let Some(text) = text {
        match toml::from_str::<Ledger>(text) {
            Ok(l) => parsed = Some(l),
            Err(e) => {
                tracing::warn!("could not parse {LEDGER_FILE}: {e}");
                state = LedgerState::Unreadable;
            }
        }
    }
    let loc = |unit: &str, kind: SymbolKind, name: &str| {
        symbol_loc(index, snapshots, project_root, unit, kind, name)
    };
    let entry = |e: &EntryUse, kind: SymbolKind| WireEntryUse {
        unit: e.unit.clone(),
        name: e.name.clone(),
        paths: e.paths.clone(),
        standing: e.standing.map(|s| s.name()),
        locked_version: e.locked_version,
        loc: loc(&e.unit, kind, &e.name),
    };
    WireBoundaryUses {
        type_name: uses.ty.clone(),
        lock: match diff.lock {
            LockState::Absent => LockWire::Absent,
            LockState::Unreadable => LockWire::Unreadable,
            LockState::Read => LockWire::Read,
        },
        ledger: state,
        events: uses
            .events
            .iter()
            .map(|e| entry(e, SymbolKind::Type))
            .collect(),
        agents: uses
            .agents
            .iter()
            .map(|e| entry(e, SymbolKind::Agent))
            .collect(),
        services: uses
            .services
            .iter()
            .map(|s| WireServiceUse {
                context: s.context.clone(),
                service: s.service.clone(),
                positions: s.positions.clone(),
                deployed: parsed.as_ref().map(|l| deployed(s, l)).unwrap_or_default(),
                loc: loc(&s.context, SymbolKind::Service, &s.service),
            })
            .collect(),
    }
}
