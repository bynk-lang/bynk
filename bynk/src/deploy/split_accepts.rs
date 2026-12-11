//! D11(a) (`design/tracks/gradual-deployments.md` §12, bynk-lang/bynk#5315): a candidate callee is
//! built accepting the older contracts its **stable callers** were compiled against, so the stable
//! caller meeting the candidate callee is not refused at run time with `409 ContractMismatch`.
//!
//! The entries go to `bynk.contracts.lock`, which is the build's input, exactly as
//! `--accept-compatible-skew` writes them. What the lock cannot say is *which entries a split
//! added*, so the split's ledger entry records them (`SplitRecord::accepts`, by hash) **before** the
//! lock is written. A revert removes those and nothing else; a promote leaves the lock alone.
//!
//! This module is the pure part: which contracts a candidate needs to accept, how the ledger's
//! hashes map back to the lock's shape texts, and the reads and writes of the lock file.

use std::path::Path;

use super::*;
use crate::deploy::ledger::Accepts;

/// One older contract a split adds: `(context, service, hash, shape text)`, as `shapes_to_accept`
/// returns them.
pub(crate) type Wanted = (String, String, String, String);

/// The file a split changes, as the report names it.
pub(crate) const LOCK_FILE_NAME: &str = bynk_project::contracts_lock::LOCK_FILE;

/// The older contracts `worker`'s candidate must accept to answer its stable callers (the ledger's
/// recorded `expects`): each compatible skew the candidate does not already accept and whose shape
/// is on record. A breaking skew, or one with no shape on record, adds nothing: the plan refuses
/// those (`bynk.split.contract_breaking`, `bynk.split.contract_unknown`). `members` are the
/// contexts the Worker hosts, as a caller's `expects` names them.
pub(crate) fn wanted(
    worker: &str,
    members: &[String],
    manifest: &ContractsManifest,
    lock: &DeployLock,
    environment: &str,
) -> Vec<Wanted> {
    let mut skews = callee_contract_skews(
        worker,
        &manifest.provides,
        lock,
        |dependency: &str| {
            if members.iter().any(|m| m == dependency) {
                worker.to_string()
            } else {
                dependency.to_string()
            }
        },
        environment,
    );
    classify_callee_skews(&mut skews, &manifest.provides_shapes, lock, environment);
    shapes_to_accept(&skews, &manifest.accepts, lock, environment)
}

/// What the ledger records of `wanted`: context → service → hashes.
pub(crate) fn recorded(wanted: &[Wanted]) -> Accepts {
    let mut out = Accepts::new();
    for (context, service, hash, _) in wanted {
        let hashes = out
            .entry(context.clone())
            .or_default()
            .entry(service.clone())
            .or_default();
        if !hashes.contains(hash) {
            hashes.push(hash.clone());
        }
    }
    out
}

/// `existing` and `added` together, `existing` first, with no hash twice.
pub(crate) fn merged(existing: &Accepts, added: &Accepts) -> Accepts {
    let mut out = existing.clone();
    for (context, services) in added {
        for (service, hashes) in services {
            let entry = out
                .entry(context.clone())
                .or_default()
                .entry(service.clone())
                .or_default();
            for hash in hashes {
                if !entry.contains(hash) {
                    entry.push(hash.clone());
                }
            }
        }
    }
    out
}

/// How many contracts `accepts` holds.
pub(crate) fn count(accepts: &Accepts) -> usize {
    accepts
        .values()
        .flat_map(|services| services.values())
        .map(Vec::len)
        .sum()
}

/// One contract of `accepts` as the lock holds it: `(context, service, shape text)`, and the hashes
/// the ledger's filed shapes can no longer give back a shape for.
pub(crate) struct Entries {
    pub(crate) found: Vec<(String, String, String)>,
    pub(crate) unresolved: Vec<(String, String, String)>,
}

/// Look each hash of `accepts` up in the ledger's filed shapes: the text the lock holds is the
/// shape's own (`ServiceShape::to_text`), which is what `record_accepted` wrote.
pub(crate) fn entries(lock: &DeployLock, accepts: &Accepts) -> Entries {
    let mut out = Entries {
        found: Vec::new(),
        unresolved: Vec::new(),
    };
    for (context, services) in accepts {
        for (service, hashes) in services {
            for hash in hashes {
                match lock.shape_of(hash) {
                    Some(shape) => {
                        out.found
                            .push((context.clone(), service.clone(), shape.to_text()));
                    }
                    None => out
                        .unresolved
                        .push((context.clone(), service.clone(), hash.clone())),
                }
            }
        }
    }
    out
}

/// `bynk.contracts.lock` as the project holds it.
fn read_lock(project_root: &Path) -> Result<bynk_project::contracts_lock::ContractsLock, String> {
    let existing = bynk_driver::contracts_lock::read(project_root).map_err(|e| e.to_string())?;
    bynk_project::contracts_lock::parse(existing.as_deref(), project_root)
}

/// The contracts of `accepts` (context, service, hash) that the project's `bynk.contracts.lock` does
/// not hold: what a promote re-reports, since a split started from a checkout that never committed
/// the lock leaves the promoted callee carrying accepts its source does not. A hash whose shape the
/// ledger no longer files cannot be looked up, so it is left out rather than guessed at.
pub(crate) fn missing_from_lock(
    project_root: &Path,
    lock: &DeployLock,
    accepts: &Accepts,
) -> Result<Vec<(String, String, String)>, String> {
    let held = read_lock(project_root)?;
    let mut out = Vec::new();
    for (context, services) in accepts {
        for (service, hashes) in services {
            for hash in hashes {
                if let Some(shape) = lock.shape_of(hash)
                    && !held
                        .accepted(context, service)
                        .iter()
                        .any(|s| *s == shape.to_text())
                {
                    out.push((context.clone(), service.clone(), hash.clone()));
                }
            }
        }
    }
    Ok(out)
}

/// Remove `found` from `bynk.contracts.lock`, and only these: an entry that pre-dates the split is
/// not in `found`, and one already gone is left gone. Returns how many were removed.
pub(crate) fn remove_from_lock(
    project_root: &Path,
    found: &[(String, String, String)],
) -> Result<usize, String> {
    let mut lock = read_lock(project_root)?;
    let removed = found
        .iter()
        .filter(|(context, service, shape)| lock.unaccept(context, service, shape))
        .count();
    if removed > 0 {
        bynk_driver::contracts_lock::write(
            project_root,
            &bynk_project::contracts_lock::serialize(&lock),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(removed)
}

/// What each split Worker's entry recorded it added to `bynk.contracts.lock`, by Worker key: read
/// before a revert removes the entries.
pub(crate) fn recorded_by_worker<'a>(
    lock: &DeployLock,
    environment: &str,
    workers: impl IntoIterator<Item = &'a str>,
) -> Vec<(String, Accepts)> {
    workers
        .into_iter()
        .filter_map(|worker| {
            let record = lock.splits(environment).get(worker)?;
            (!record.accepts.is_empty()).then(|| (worker.to_string(), record.accepts.clone()))
        })
        .collect()
}

/// D11(a): after a revert, take out of `bynk.contracts.lock` what each reverted split added, and
/// nothing else. A Worker whose split is still in the ledger (its revert did not land, or its
/// record did not) keeps its entries, so a re-run, which clears the record, finds them. Returns the
/// lines to report: the change made, or, when the lock cannot be written or a shape cannot be
/// looked up, which entries to remove by hand (the entries are inert: they accept contracts no
/// live caller sends).
pub(crate) fn release(
    project_root: &Path,
    lock: &DeployLock,
    environment: &str,
    added: &[(String, Accepts)],
) -> Vec<String> {
    let mut lines = Vec::new();
    for (worker, accepts) in added {
        if lock.splits(environment).contains_key(worker) {
            continue;
        }
        let script = deployed_worker_name(environment, worker);
        let found = entries(lock, accepts);
        match remove_from_lock(project_root, &found.found) {
            Ok(0) => {}
            Ok(removed) => lines.push(removed_line(&script, removed)),
            Err(e) => lines.push(format!(
                "{LOCK_FILE_NAME} could not be changed ({e}); remove these accepted contracts the split of {script} added: {}",
                describe(&found.found)
            )),
        }
        if !found.unresolved.is_empty() {
            lines.push(format!(
                "{LOCK_FILE_NAME}: the split of {script} added {} accepted contract(s) whose shape the ledger no longer files, so they cannot be removed for you: {}",
                found.unresolved.len(),
                found
                    .unresolved
                    .iter()
                    .map(|(context, service, hash)| format!("{context}.{service} ({hash})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    lines
}

fn describe(found: &[(String, String, String)]) -> String {
    found
        .iter()
        .map(|(context, service, _)| format!("{context}.{service}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The report line for a split that added contracts: the file changed is one the user commits.
pub(crate) fn added_line(worker: &str, added: usize) -> String {
    format!("{LOCK_FILE_NAME} changed: {added} accepted contract(s) added for {worker}; commit it")
}

/// The report line for a revert that removed contracts.
pub(crate) fn removed_line(worker: &str, removed: usize) -> String {
    format!(
        "{LOCK_FILE_NAME} changed: {removed} accepted contract(s) removed for {worker}; commit it"
    )
}

/// The report line for a promote that finds the lock lacking entries the ledger recorded.
pub(crate) fn missing_line(worker: &str, missing: usize) -> String {
    format!(
        "{LOCK_FILE_NAME} lacks {missing} accepted contract(s) the split of {worker} recorded: the promoted Worker answers its callers with them, but a build from this checkout would not; commit the lock the split changed"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_groups_by_context_and_service_without_repeating_a_hash() {
        let wanted = vec![
            (
                "shop.orders".into(),
                "price".into(),
                "h1".into(),
                "s1".into(),
            ),
            (
                "shop.orders".into(),
                "price".into(),
                "h1".into(),
                "s1".into(),
            ),
            (
                "shop.orders".into(),
                "price".into(),
                "h2".into(),
                "s2".into(),
            ),
            (
                "shop.orders".into(),
                "ping".into(),
                "h3".into(),
                "s3".into(),
            ),
        ];
        let accepts = recorded(&wanted);
        assert_eq!(accepts["shop.orders"]["price"], ["h1", "h2"]);
        assert_eq!(accepts["shop.orders"]["ping"], ["h3"]);
        assert_eq!(count(&accepts), 3);
    }

    #[test]
    fn merged_keeps_what_was_there_and_adds_the_rest_once() {
        let a = recorded(&[("c".into(), "s".into(), "h1".into(), "x".into())]);
        let b = recorded(&[
            ("c".into(), "s".into(), "h1".into(), "x".into()),
            ("c".into(), "s".into(), "h2".into(), "y".into()),
        ]);
        assert_eq!(merged(&a, &b)["c"]["s"], ["h1", "h2"]);
        assert_eq!(merged(&Accepts::new(), &Accepts::new()), Accepts::new());
    }

    const ADDED: &str = r#"Svc("price",P("sku",B("Text")),Ret(B("Int")))"#;
    const OLDER: &str = r#"Svc("price",P("sku",B("Text")),Ret(B("Bool")))"#;

    /// A project root holding `bynk.contracts.lock` with `OLDER` (there before the split) and
    /// `ADDED` (what the split added), and a ledger that files `ADDED`'s shape.
    fn project(label: &str) -> (std::path::PathBuf, DeployLock, Accepts) {
        let root = std::env::temp_dir().join(format!(
            "bynk-split-accepts-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut contracts = bynk_project::contracts_lock::ContractsLock::new();
        contracts.accept("shop.orders", "price", OLDER);
        contracts.accept("shop.orders", "price", ADDED);
        bynk_driver::contracts_lock::write(
            &root,
            &bynk_project::contracts_lock::serialize(&contracts),
        )
        .unwrap();
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_shapes(
            BTreeMap::from([("price".to_string(), ADDED.to_string())]),
            BTreeMap::new(),
        );
        let hash = bynk_check::contract_compat::ServiceShape::from_text(ADDED)
            .unwrap()
            .hash();
        let accepts = Accepts::from([(
            "shop.orders".to_string(),
            BTreeMap::from([("price".to_string(), vec![hash])]),
        )]);
        (root, lock, accepts)
    }

    fn held(root: &Path) -> Vec<String> {
        read_lock(root)
            .unwrap()
            .accepted("shop.orders", "price")
            .to_vec()
    }

    /// A revert removes exactly what the split added: the older entry stays, the added one goes,
    /// and the line says how many.
    #[test]
    fn release_removes_what_the_split_added_and_leaves_an_older_entry() {
        let (root, lock, accepts) = project("release");
        let added = vec![("shop-orders".to_string(), accepts)];
        let lines = release(&root, &lock, "default", &added);
        assert_eq!(
            lines,
            [
                "bynk.contracts.lock changed: 1 accepted contract(s) removed for shop-orders; commit it"
            ]
        );
        assert_eq!(held(&root), [OLDER]);
        // Again: nothing is left to remove, so nothing is reported.
        assert!(release(&root, &lock, "default", &added).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A Worker whose split is still in the ledger keeps its entries: the revert did not land, or
    /// its record did not, and a re-run which clears the record finds them.
    #[test]
    fn release_leaves_a_worker_whose_split_is_still_recorded() {
        let (root, mut lock, accepts) = project("recorded");
        lock.record_split(
            "default",
            "shop-orders",
            crate::deploy::ledger::SplitRecord::default(),
        );
        let added = vec![("shop-orders".to_string(), accepts)];
        assert!(release(&root, &lock, "default", &added).is_empty());
        assert_eq!(held(&root), [OLDER, ADDED]);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A shape the ledger no longer files cannot be looked up: it is named for removal by hand, and
    /// nothing else is touched.
    #[test]
    fn release_names_an_accept_it_cannot_look_up() {
        let (root, _, accepts) = project("unfiled");
        let empty: DeployLock = toml::from_str("version = 1\n").unwrap();
        let lines = release(
            &root,
            &empty,
            "default",
            &[("shop-orders".to_string(), accepts)],
        );
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("shop.orders.price"), "{lines:?}");
        assert_eq!(held(&root), [OLDER, ADDED]);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A promote reports what the lock on disk lacks of what the split recorded.
    #[test]
    fn missing_from_lock_names_what_the_checkout_lacks() {
        let (root, lock, accepts) = project("missing");
        assert!(
            missing_from_lock(&root, &lock, &accepts)
                .unwrap()
                .is_empty()
        );
        remove_from_lock(&root, &entries(&lock, &accepts).found).unwrap();
        let missing = missing_from_lock(&root, &lock, &accepts).unwrap();
        assert_eq!(missing.len(), 1);
        assert_eq!(
            (missing[0].0.as_str(), missing[0].1.as_str()),
            ("shop.orders", "price")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_report_lines_name_the_file_and_say_to_commit_it() {
        assert_eq!(
            added_line("shop-orders", 2),
            "bynk.contracts.lock changed: 2 accepted contract(s) added for shop-orders; commit it"
        );
        assert!(removed_line("shop-orders", 1).contains("removed for shop-orders; commit it"));
    }
}
