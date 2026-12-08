//! §7.3: the account is the truth, the ledger is the record. Before a step acts, the Worker's
//! newest deployment is compared with every state the ledger can be in after a stop.

use crate::deploy::ledger::SplitRecord;
use crate::deploy::plan::Entry;

use super::{AccountState, Findings, code};

/// What the account and the ledger agree on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reconciled {
    /// No split anywhere: the stable serves alone at 100%.
    Clear,
    /// The ledger has the candidate uploaded, not routed (`percentage = 0`) and the account has
    /// the stable alone: route, without uploading again.
    ResumeRoute,
    /// The recorded stable and candidate are on the account at `percentage` (the account's, which
    /// may be one step ahead of the ledger's record).
    Open { percentage: u8 },
    /// The recorded candidate serves alone at 100%: a promotion landed and its record did not
    /// (#5132). Only `--promote` goes on from here, recording it; a start refuses it as stale.
    Promoted,
    /// Refused: the findings say why.
    Refused,
}

/// Compare `account`'s newest deployment with `ledger`'s record of the Worker's split.
pub(crate) fn reconcile(
    worker: &str,
    account: AccountState<'_>,
    ledger: Option<&SplitRecord>,
) -> (Reconciled, Findings) {
    let mut findings = Findings::default();
    let deployment = match account {
        AccountState::NotDeployed => {
            findings.refuse(
                Entry::new(
                    code::NO_STABLE,
                    "the Worker is not on the account, so there is nothing to split: run an ordinary `bynk deploy`",
                )
                .with("worker", worker),
            );
            return (Reconciled::Refused, findings);
        }
        AccountState::Newest(deployment) => deployment,
    };
    let versions: Vec<(&str, u32)> = deployment
        .versions
        .iter()
        .map(|(id, pct)| (id.as_str(), *pct))
        .collect();
    let stale = |why: String, findings: &mut Findings| {
        findings.refuse(
            Entry::new(
                code::LEDGER_STALE,
                format!(
                    "{why}: nothing has changed; `bynk revert` or `bynk deploy --promote` settle it from the account"
                ),
            )
            .with("worker", worker),
        );
        Reconciled::Refused
    };
    let reconciled = match (ledger, versions.as_slice()) {
        (None, [(_, 100)]) => Reconciled::Clear,
        (None, [_, _]) => {
            findings.refuse(
                Entry::new(
                    code::UNRECORDED,
                    "the account has a gradual deployment the ledger does not record: nothing has changed; `bynk revert` or `bynk deploy --promote` settle it from the account",
                )
                .with("worker", worker),
            );
            Reconciled::Refused
        }
        (Some(split), [(only, 100)]) if split.percentage == 0 && *only == split.stable => {
            Reconciled::ResumeRoute
        }
        (Some(split), [(only, 100)]) if *only == split.candidate => Reconciled::Promoted,
        (Some(_), [_]) => stale(
            "the ledger records a gradual deployment the account does not have (it was ended outside `bynk`)".into(),
            &mut findings,
        ),
        (Some(split), [(a, pa), (b, pb)]) => {
            let at = |id: &str| {
                [(*a, *pa), (*b, *pb)]
                    .into_iter()
                    .find(|(v, _)| *v == id)
                    .map(|(_, p)| p)
            };
            match (at(&split.stable), at(&split.candidate)) {
                // A known pair at any percentage is a resume or a no-op, never a refusal.
                (Some(_), Some(q)) => Reconciled::Open {
                    percentage: u8::try_from(q).unwrap_or(0),
                },
                _ => stale(
                    "the account's newest deployment holds a version the ledger does not know (someone deployed, rolled back or changed a secret)".into(),
                    &mut findings,
                ),
            }
        }
        // `Deployment` is unreadable outside one or two versions at 100 in total, and the
        // reader refuses such an answer; anything else here is a shape this code does not know.
        _ => stale(
            "the account's newest deployment has a shape the ledger cannot be compared with".into(),
            &mut findings,
        ),
    };
    (reconciled, findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy::Deployment;

    fn deployment(versions: &[(&str, u32)]) -> Deployment {
        Deployment {
            id: "d".into(),
            created_on: "t".into(),
            trigger: None,
            message: None,
            versions: versions.iter().map(|(v, p)| (v.to_string(), *p)).collect(),
        }
    }

    fn split(percentage: u8) -> SplitRecord {
        SplitRecord {
            stable: "s".into(),
            candidate: "c".into(),
            percentage,
            ..SplitRecord::default()
        }
    }

    fn run(ledger: Option<&SplitRecord>, versions: &[(&str, u32)]) -> (Reconciled, Vec<String>) {
        let d = deployment(versions);
        let (r, f) = reconcile("shop", AccountState::Newest(&d), ledger);
        (r, f.refusals.iter().map(|e| e.code.clone()).collect())
    }

    /// Every row of §7.3's table, and the neighbours of each.
    #[test]
    fn each_row_of_the_reconciliation_table() {
        // No split on either side: nothing is open.
        assert_eq!(run(None, &[("s", 100)]), (Reconciled::Clear, vec![]));
        // Uploaded, not routed, the stable alone on the account: route, no re-upload.
        assert_eq!(
            run(Some(&split(0)), &[("s", 100)]),
            (Reconciled::ResumeRoute, vec![])
        );
        // The recorded pair on the account at the recorded percentage, or at another one (step 4
        // landed and the record did not, or a lost adjustment): a resume, never a refusal.
        assert_eq!(
            run(Some(&split(10)), &[("s", 90), ("c", 10)]),
            (Reconciled::Open { percentage: 10 }, vec![])
        );
        assert_eq!(
            run(Some(&split(10)), &[("c", 25), ("s", 75)]),
            (Reconciled::Open { percentage: 25 }, vec![])
        );
        assert_eq!(
            run(Some(&split(0)), &[("s", 50), ("c", 50)]),
            (Reconciled::Open { percentage: 50 }, vec![])
        );
        // A version the ledger does not know: stale, nothing changes.
        assert_eq!(
            run(Some(&split(10)), &[("s", 90), ("x", 10)]).1,
            ["bynk.split.ledger_stale"]
        );
        assert_eq!(
            run(Some(&split(10)), &[("x", 100)]).1,
            ["bynk.split.ledger_stale"]
        );
        // The ledger records a split the account no longer has (rolled back or deployed outside
        // bynk), and one made by a promote outside bynk: stale.
        assert_eq!(
            run(Some(&split(10)), &[("s", 100)]).1,
            ["bynk.split.ledger_stale"]
        );
        // The candidate alone at 100%: a promotion landed and its record did not (#5132).
        assert_eq!(
            run(Some(&split(10)), &[("c", 100)]),
            (Reconciled::Promoted, vec![])
        );
        // A split on the account the ledger does not record: unrecorded.
        assert_eq!(
            run(None, &[("s", 90), ("c", 10)]).1,
            ["bynk.split.unrecorded"]
        );
    }

    #[test]
    fn a_worker_not_on_the_account_has_no_stable() {
        let (r, f) = reconcile("shop", AccountState::NotDeployed, None);
        assert_eq!(r, Reconciled::Refused);
        assert_eq!(f.refusal_codes(), ["bynk.split.no_stable"]);
        assert_eq!(f.refusals[0].subject["worker"], "shop");
    }
}
