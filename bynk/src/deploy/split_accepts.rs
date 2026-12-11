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

/// Every contract of `accepts` as `(context, service, hash)`.
pub(crate) fn hashes(accepts: &Accepts) -> Vec<(String, String, String)> {
    accepts
        .iter()
        .flat_map(|(context, services)| {
            services.iter().flat_map(move |(service, hashes)| {
                hashes
                    .iter()
                    .map(move |hash| (context.clone(), service.clone(), hash.clone()))
            })
        })
        .collect()
}

/// `bynk.contracts.lock` as the project holds it.
fn read_lock(project_root: &Path) -> Result<bynk_project::contracts_lock::ContractsLock, String> {
    let existing = bynk_driver::contracts_lock::read(project_root).map_err(|e| e.to_string())?;
    bynk_project::contracts_lock::parse(existing.as_deref(), project_root)
}

/// The text the lock holds for `hash` under `context`'s `service`, matched **by hash**: the
/// ledger records hashes, and two texts of one contract can differ (the `D()` default marker is not
/// hashed, #2689), so the text the split wrote and the one the ledger files now need not be equal.
fn text_for<'a>(
    lock: &'a bynk_project::contracts_lock::ContractsLock,
    (context, service, hash): (&str, &str, &str),
) -> Option<&'a String> {
    lock.accepted(context, service).iter().find(|text| {
        bynk_check::contract_compat::ServiceShape::from_text(text).is_some_and(|s| s.hash() == hash)
    })
}

/// The contracts of `accepts` (context, service, hash) that the project's `bynk.contracts.lock` does
/// not hold: what a promote re-reports, since a split started from a checkout that never committed
/// the lock leaves the promoted callee carrying accepts its source does not. An unreadable or
/// corrupt lock is an `Err`, never an empty answer: the caller says the lock may lack them.
pub(crate) fn missing_from_lock(
    project_root: &Path,
    accepts: &Accepts,
) -> Result<Vec<(String, String, String)>, String> {
    let held = read_lock(project_root)?;
    Ok(hashes(accepts)
        .into_iter()
        .filter(|(context, service, hash)| text_for(&held, (context, service, hash)).is_none())
        .collect())
}

/// What a removal did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Removal {
    /// How many entries it took out of the lock.
    pub(crate) removed: usize,
    /// The contracts the split recorded that the lock did not hold, by `(context, service, hash)`:
    /// reported, never skipped silently.
    pub(crate) absent: Vec<(String, String, String)>,
}

/// Remove from `bynk.contracts.lock` the contracts `wanted` names, **by hash**, and only these: an
/// entry that pre-dates the split is not named, and one already gone is `absent`.
pub(crate) fn remove_from_lock(
    project_root: &Path,
    wanted: &[(String, String, String)],
) -> Result<Removal, String> {
    let mut lock = read_lock(project_root)?;
    let mut done = Removal::default();
    for (context, service, hash) in wanted {
        let Some(text) = text_for(&lock, (context, service, hash)).cloned() else {
            done.absent
                .push((context.clone(), service.clone(), hash.clone()));
            continue;
        };
        if lock.unaccept(context, service, &text) {
            done.removed += 1;
        }
    }
    if done.removed > 0 {
        // A lock with nothing left in it is a file that says nothing: it is deleted, not left as a
        // `version = 1` (#5393). One that still holds an entry is written back, with no empty table.
        let written = if lock.is_empty() {
            bynk_driver::contracts_lock::remove(project_root)
        } else {
            bynk_driver::contracts_lock::write(
                project_root,
                &bynk_project::contracts_lock::serialize(&lock),
            )
        };
        written.map_err(|e| e.to_string())?;
    }
    Ok(done)
}

/// Everything a candidate callee was **built to accept** (context → service → hashes): what its
/// split added (`recorded`) and every contract the project's `bynk.contracts.lock` already held when
/// it was built (`--accept-compatible-skew`, an earlier split's promoted accepts), which the build
/// read just as it read the added ones. The split's entry records only what it added, so a check of
/// what the candidate accepts reads the lock for the rest. The lock changes only by a split's start
/// or revert, so what it holds now is what the build read. `None` when the lock cannot be read: the
/// candidate's accepts are then not known, and nothing is judged from them.
pub(crate) fn built_with(project_root: &Path, recorded: &Accepts) -> Option<Accepts> {
    let held = read_lock(project_root).ok()?;
    let mut out = recorded.clone();
    for (context, services) in held.contexts() {
        for (service, texts) in services {
            for text in texts {
                let Some(shape) = bynk_check::contract_compat::ServiceShape::from_text(text) else {
                    continue;
                };
                let hashes = out
                    .entry(context.clone())
                    .or_default()
                    .entry(service.clone())
                    .or_default();
                let hash = shape.hash();
                if !hashes.contains(&hash) {
                    hashes.push(hash);
                }
            }
        }
    }
    Some(out)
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
/// lines to report: the change made, an entry the split recorded that the lock did not hold, or,
/// when the lock cannot be written, which entries to remove by hand (the entries are inert: they
/// accept contracts no live caller sends).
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
        let wanted = hashes(accepts);
        match remove_from_lock(project_root, &wanted) {
            Ok(done) => {
                if done.removed > 0 {
                    lines.push(removed_line(&script, done.removed));
                }
                if !done.absent.is_empty() {
                    lines.push(format!(
                        "{LOCK_FILE_NAME} did not hold {} accepted contract(s) the split of {script} recorded (already removed?): {}",
                        done.absent.len(),
                        describe(&done.absent)
                    ));
                }
            }
            Err(e) => lines.push(format!(
                "{LOCK_FILE_NAME} could not be changed ({e}); remove these accepted contracts the split of {script} added: {}",
                describe(&wanted)
            )),
        }
    }
    lines
}

fn describe(found: &[(String, String, String)]) -> String {
    found
        .iter()
        .map(|(context, service, hash)| format!("{context}.{service} ({hash})"))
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
        // Again: what the split recorded is no longer there, which is said, not skipped.
        let again = release(&root, &lock, "default", &added);
        assert_eq!(again.len(), 1, "{again:?}");
        assert!(
            again[0].contains("did not hold 1 accepted contract(s)"),
            "{again:?}"
        );
        assert_eq!(held(&root), [OLDER]);
        let _ = std::fs::remove_dir_all(root);
    }

    /// #5393: removing the last accepted contract deletes `bynk.contracts.lock` (a file holding
    /// nothing is a diff for nothing); removing one of two leaves the other, with no empty table.
    #[test]
    fn removing_the_last_accepted_contract_deletes_the_lock_file() {
        let (root, _lock, accepts) = project("last");
        let path = root.join("bynk.contracts.lock");
        // `OLDER` stays beside what the split added: the file stays, tidy.
        let done = remove_from_lock(&root, &hashes(&accepts)).unwrap();
        assert_eq!(done.removed, 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("older") || text.contains("Bool"), "{text}");
        assert!(!text.contains("Int"), "{text}");
        // Remove what remains: the file goes.
        let older = Accepts::from([(
            "shop.orders".to_string(),
            BTreeMap::from([(
                "price".to_string(),
                vec![
                    bynk_check::contract_compat::ServiceShape::from_text(OLDER)
                        .unwrap()
                        .hash(),
                ],
            )]),
        )]);
        let done = remove_from_lock(&root, &hashes(&older)).unwrap();
        assert_eq!(done.removed, 1);
        assert!(!path.exists(), "an emptied lock is deleted, not left empty");
        // Removing from a project with no lock at all is not an error.
        assert_eq!(remove_from_lock(&root, &hashes(&older)).unwrap().removed, 0);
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

    /// An entry the split recorded that the lock does not hold is reported, never skipped silently.
    #[test]
    fn release_reports_an_entry_the_lock_did_not_hold() {
        let (root, lock, accepts) = project("absent");
        remove_from_lock(&root, &hashes(&accepts)).unwrap();
        let gone = vec![("shop-orders".to_string(), accepts)];
        let lines = release(&root, &lock, "default", &gone);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("did not hold 1 accepted contract(s)")
                && lines[0].contains("shop.orders.price"),
            "{lines:?}"
        );
        assert_eq!(held(&root), [OLDER]);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The ledger records hashes, and two texts of one contract can differ (the `D()` default
    /// marker is not hashed, #2689): the lock holds the text the split wrote, and a removal and a
    /// check of what is missing match it by hash, not by comparing text.
    #[test]
    fn the_lock_is_matched_by_hash_so_texts_that_differ_only_by_the_default_marker_match() {
        let plain = r#"Svc("price",P("sku",B("Text")),Ret(Rec("Q",F("a",B("Int")))))"#;
        let marked = r#"Svc("price",P("sku",B("Text")),Ret(Rec("Q",F("a",B("Int"),D()))))"#;
        let hash = |text: &str| {
            bynk_check::contract_compat::ServiceShape::from_text(text)
                .unwrap()
                .hash()
        };
        assert_eq!(
            hash(plain),
            hash(marked),
            "the premise: one contract, two texts"
        );
        assert_ne!(plain, marked);
        let root = std::env::temp_dir().join(format!(
            "bynk-split-accepts-marker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        // The lock holds the marked text; the ledger knows the hash only.
        let mut contracts = bynk_project::contracts_lock::ContractsLock::new();
        contracts.accept("shop.orders", "price", marked);
        bynk_driver::contracts_lock::write(
            &root,
            &bynk_project::contracts_lock::serialize(&contracts),
        )
        .unwrap();
        let accepts = Accepts::from([(
            "shop.orders".to_string(),
            BTreeMap::from([("price".to_string(), vec![hash(plain)])]),
        )]);
        assert!(missing_from_lock(&root, &accepts).unwrap().is_empty());
        let done = remove_from_lock(&root, &hashes(&accepts)).unwrap();
        assert_eq!((done.removed, done.absent.len()), (1, 0));
        assert!(held(&root).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// What a candidate was **built** to accept is what its split added and every contract the lock
    /// already held: a hash that pre-dates the split is accepted at run time though the split's
    /// entry (which records only what it added) does not name it. An unreadable lock is `None`.
    #[test]
    fn built_with_adds_what_the_lock_already_held_to_what_the_split_recorded() {
        let (root, lock, added) = project("built-with");
        // The split recorded `ADDED`; the lock also holds `OLDER`, which pre-dates it.
        let hash = |text: &str| {
            bynk_check::contract_compat::ServiceShape::from_text(text)
                .unwrap()
                .hash()
        };
        let built = built_with(&root, &added).unwrap();
        let hashes = &built["shop.orders"]["price"];
        assert!(
            hashes.contains(&hash(ADDED)) && hashes.contains(&hash(OLDER)),
            "{hashes:?}"
        );
        assert_eq!(hashes.len(), 2);
        // With nothing recorded by the split, the lock's own entries are still what it accepts.
        let none = built_with(&root, &Accepts::new()).unwrap();
        assert!(none["shop.orders"]["price"].contains(&hash(OLDER)));
        drop(lock);
        bynk_driver::contracts_lock::write(&root, "this is not a lock").unwrap();
        assert!(built_with(&root, &added).is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A promote reports what the lock on disk lacks of what the split recorded; an unreadable
    /// lock is an error, not an empty answer.
    #[test]
    fn missing_from_lock_names_what_the_checkout_lacks_and_an_unreadable_lock_is_an_error() {
        let (root, _, accepts) = project("missing");
        assert!(missing_from_lock(&root, &accepts).unwrap().is_empty());
        remove_from_lock(&root, &hashes(&accepts)).unwrap();
        let missing = missing_from_lock(&root, &accepts).unwrap();
        assert_eq!(missing.len(), 1);
        assert_eq!(
            (missing[0].0.as_str(), missing[0].1.as_str()),
            ("shop.orders", "price")
        );
        bynk_driver::contracts_lock::write(&root, "this is not a lock").unwrap();
        assert!(missing_from_lock(&root, &accepts).is_err());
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
