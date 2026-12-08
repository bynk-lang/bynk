//! #5133 (gradual deployments, slice 6a): `bynk revert` on a Worker whose split is open
//! (`design/tracks/gradual-deployments.md` §8.2). The candidate is what is live, the stable is the
//! target, and the way back is a `versions deploy` of the stable at 100%.
//!
//! The stable is read from the history, not taken from the ledger: it is the version that served
//! alone just before the split began. That is what lets a split the ledger lost (§7.3,
//! `bynk.split.unrecorded`) be reverted from the account, and a ledger that names the other
//! version is a disagreement the operator is shown, never guessed past.

use super::{Deployment, Located};
use crate::deploy::ledger::SplitRecord;

/// A Worker's open split as the account shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SplitFound {
    pub(crate) located: Located,
    pub(crate) stable: String,
    pub(crate) candidate: String,
    /// The candidate's share of the traffic.
    pub(crate) percentage: u8,
    /// Whether the ledger records this split at all.
    pub(crate) recorded: bool,
    /// Whether it records exactly this one: the same two versions and the same share.
    pub(crate) ledger_agrees: bool,
}

/// The split in `deployments` (newest first) when the newest deployment is one, `None` when it is
/// not (a Worker serving one version). `record` is the ledger's split for the Worker. `Err` is a
/// split that cannot be placed: the history does not say which version is the stable, or the
/// ledger names a different one or a different pair. `worker` and `environment` are named in the
/// command that settles a disagreement (`bynk lock forget-split`, #5210).
pub(crate) fn locate_split(
    deployments: &[Deployment],
    record: Option<&SplitRecord>,
    worker: &str,
    environment: &str,
) -> Result<Option<SplitFound>, String> {
    let Some(newest) = deployments.first() else {
        return Ok(None);
    };
    let [(a, pa), (b, pb)] = newest.versions.as_slice() else {
        return Ok(None);
    };
    let (stable, stable_at) = stable_before(deployments, (a, b), record.is_some())?;
    let (candidate, share) = if *a == stable { (b, *pb) } else { (a, *pa) };
    if let Some(record) = record {
        let pair = |x: &str, y: &str| {
            (x == record.stable && y == record.candidate)
                || (x == record.candidate && y == record.stable)
        };
        if !pair(a, b) {
            return Err(format!(
                "the account's split is `{a}` and `{b}`, but the ledger records `{}` and `{}`: nothing has changed. The ledger and the account disagree: check the account, and if the account is right run `{}`, which forgets this Worker's ledger record so that a revert reads the split from the account's history",
                record.stable,
                record.candidate,
                super::forget_split::command(worker, environment)
            ));
        }
        if record.stable != stable {
            return Err(format!(
                "the ledger records `{}` as the stable but the history shows `{stable}` (the version that served alone before the split): nothing has changed. The ledger and the account disagree: check the account, and if the history is right run `{}`, which forgets this Worker's ledger record so that a revert reads the split from the history",
                record.stable,
                super::forget_split::command(worker, environment)
            ));
        }
    }
    let percentage = u8::try_from(share).unwrap_or(0);
    let ledger_agrees = record.is_some_and(|r| {
        r.stable == stable && r.candidate == *candidate && r.percentage == percentage
    });
    Ok(Some(SplitFound {
        located: Located {
            live_version: candidate.clone(),
            live_deployment: newest.id.clone(),
            live_code_created: newest.created_on.clone(),
            target_version: stable.clone(),
            // Secret changes made since the stable went live.
            secret_changes: deployments[..stable_at]
                .iter()
                .filter(|d| d.is_secret())
                .count(),
        },
        stable,
        candidate: candidate.clone(),
        percentage,
        recorded: record.is_some(),
        ledger_agrees,
    }))
}

/// The version that served alone just before the split of `pair` began, and where its deployment
/// is: the nearest older deployment that is neither a secret change nor another deployment of the
/// same two versions (an adjustment) must be one of the pair alone at 100%.
fn stable_before(
    deployments: &[Deployment],
    (a, b): (&String, &String),
    recorded: bool,
) -> Result<(String, usize), String> {
    // What can settle it: `--promote` finishes a recorded split without needing the stable; with
    // no record there is no bynk command, so say so rather than name one that would not work.
    let remedy = if recorded {
        "`bynk deploy --promote` finishes this split instead"
    } else {
        "the ledger records no split to say, and no bynk command settles it: check the account and put the stable back with `wrangler versions deploy`"
    };
    for (i, d) in deployments.iter().enumerate().skip(1) {
        if d.is_secret() {
            continue;
        }
        let versions: Vec<&str> = d.versions.iter().map(|(v, _)| v.as_str()).collect();
        if versions.len() == 2 && versions.contains(&a.as_str()) && versions.contains(&b.as_str()) {
            continue;
        }
        return match d.sole_version() {
            Some(v) if v == a => Ok((a.clone(), i)),
            Some(v) if v == b => Ok((b.clone(), i)),
            _ => Err(format!(
                "the deployment before the split of `{a}` and `{b}` does not hold either alone, so which is the stable cannot be told from the history: nothing has changed; {remedy}"
            )),
        };
    }
    Err(format!(
        "the history before the split of `{a}` and `{b}` is out of the listed deployments, so which is the stable cannot be told: nothing has changed; {remedy}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(id: &str, trigger: &str, versions: &[(&str, u32)]) -> Deployment {
        Deployment {
            id: id.into(),
            created_on: "2026-01-01T00:00:00Z".into(),
            trigger: Some(trigger.into()),
            message: None,
            versions: versions.iter().map(|(v, p)| (v.to_string(), *p)).collect(),
        }
    }

    /// `locate_split` for the Worker `w` in the default environment.
    fn locate(
        deployments: &[Deployment],
        record: Option<&SplitRecord>,
    ) -> Result<Option<SplitFound>, String> {
        locate_split(deployments, record, "w", "default")
    }

    fn record(stable: &str, candidate: &str, percentage: u8) -> SplitRecord {
        SplitRecord {
            stable: stable.into(),
            candidate: candidate.into(),
            percentage,
            ..SplitRecord::default()
        }
    }

    /// The history of a Worker split 10% to `c`, `s` having served alone before.
    fn split_history() -> Vec<Deployment> {
        vec![
            dep("d3", "deployment", &[("s", 90), ("c", 10)]),
            dep("d2", "upload", &[("s", 100)]),
            dep("d1", "upload", &[("old", 100)]),
        ]
    }

    #[test]
    fn a_worker_serving_one_version_has_no_split() {
        let h = [dep("d2", "upload", &[("s", 100)])];
        assert_eq!(locate(&h, None), Ok(None));
        assert_eq!(locate(&[], None), Ok(None));
    }

    /// The candidate is live and the stable is the target, whichever order the account lists them.
    #[test]
    fn a_split_goes_back_to_the_version_that_served_alone_before_it() {
        for versions in [[("s", 90), ("c", 10)], [("c", 10), ("s", 90)]] {
            let mut h = split_history();
            h[0] = dep("d3", "deployment", &versions);
            let found = locate(&h, Some(&record("s", "c", 10))).unwrap().unwrap();
            assert_eq!(found.located.live_version, "c");
            assert_eq!(found.located.target_version, "s");
            assert_eq!(found.located.live_deployment, "d3");
            assert_eq!(
                (found.stable.as_str(), found.candidate.as_str()),
                ("s", "c")
            );
            assert_eq!(found.percentage, 10);
            assert!(found.recorded && found.ledger_agrees);
        }
    }

    /// A split the ledger lost is still found, from the account alone (§7.3).
    #[test]
    fn an_unrecorded_split_is_read_from_the_history() {
        let found = locate(&split_history(), None).unwrap().unwrap();
        assert_eq!(found.located.target_version, "s");
        assert!(!found.recorded && !found.ledger_agrees);
    }

    /// An adjustment leaves two-version deployments of the same pair behind it; the stable is
    /// still the one that served alone before the first.
    #[test]
    fn adjustments_and_secret_changes_are_walked_past() {
        let h = vec![
            dep("d5", "deployment", &[("s", 50), ("c", 50)]),
            dep("d4", "secret", &[("s", 100)]),
            dep("d3", "deployment", &[("s", 90), ("c", 10)]),
            dep("d2", "upload", &[("s", 100)]),
        ];
        let found = locate(&h, Some(&record("s", "c", 10))).unwrap().unwrap();
        assert_eq!(found.located.target_version, "s");
        assert_eq!(found.percentage, 50);
        assert!(
            !found.ledger_agrees,
            "the ledger lags the account by a share"
        );
    }

    /// A ledger that names the other version as the stable is a disagreement the operator is
    /// shown: both versions are named, and nothing is guessed.
    #[test]
    fn a_ledger_that_disagrees_about_the_stable_is_refused_naming_both() {
        let err = locate(&split_history(), Some(&record("c", "s", 10))).unwrap_err();
        assert!(err.contains("`c` as the stable"), "{err}");
        assert!(err.contains("`s`"), "{err}");
        assert!(
            err.contains("`bynk lock forget-split --worker w`"),
            "the remedy is a bynk command: {err}"
        );
        assert!(!err.contains("--to"), "{err}");
        assert!(!err.contains("bynk.deploy.lock"), "no hand edit: {err}");
    }

    #[test]
    fn a_ledger_split_of_other_versions_is_refused() {
        let err = locate(&split_history(), Some(&record("x", "y", 10))).unwrap_err();
        assert!(err.contains("`x` and `y`"), "{err}");
        assert!(
            err.contains("`bynk lock forget-split --worker w`"),
            "the remedy is a bynk command: {err}"
        );
        assert!(!err.contains("--to"), "{err}");
        assert!(!err.contains("bynk.deploy.lock"), "no hand edit: {err}");
    }

    /// Another environment is named in the command, the default one is not.
    #[test]
    fn the_remedy_names_a_non_default_environment() {
        let err = locate_split(
            &split_history(),
            Some(&record("c", "s", 10)),
            "w",
            "staging",
        )
        .unwrap_err();
        assert!(
            err.contains("`bynk lock forget-split --worker w --env staging`"),
            "{err}"
        );
    }

    /// No history to place the stable: refused, naming `--to`, never guessed.
    #[test]
    fn a_split_whose_stable_cannot_be_told_is_refused() {
        for h in [
            vec![dep("d1", "deployment", &[("s", 90), ("c", 10)])],
            vec![
                dep("d2", "deployment", &[("s", 90), ("c", 10)]),
                dep("d1", "upload", &[("other", 100)]),
            ],
            vec![
                dep("d2", "deployment", &[("s", 90), ("c", 10)]),
                dep("d1", "deployment", &[("x", 50), ("y", 50)]),
            ],
        ] {
            // No record: no bynk command settles it, and the message says so, never `--to`.
            let err = locate(&h, None).unwrap_err();
            assert!(err.contains("no bynk command settles it"), "{err}");
            assert!(!err.contains("--to"), "{err}");
            // A recorded split is finished by `--promote`.
            let err = locate(&h, Some(&record("s", "c", 10))).unwrap_err();
            assert!(err.contains("`bynk deploy --promote` finishes"), "{err}");
            assert!(!err.contains("--to"), "{err}");
        }
    }

    /// Secret changes between the stable going live and the split are counted, as for any revert.
    #[test]
    fn secret_changes_since_the_stable_went_live_are_counted() {
        let h = vec![
            dep("d4", "deployment", &[("s", 90), ("c", 10)]),
            dep("d3", "secret", &[("s", 100)]),
            dep("d2", "upload", &[("s", 100)]),
        ];
        let found = locate(&h, None).unwrap().unwrap();
        assert_eq!(found.located.secret_changes, 1);
    }
}
