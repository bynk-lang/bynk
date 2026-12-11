//! The per-Worker apply of a gradual deployment (slice 4a): every step boundary is killed in turn
//! and the run repeated, against a model of the account that keeps its deployments and a ledger
//! whose writes can fail. `design/tracks/gradual-deployments.md` §5.2, §5.4, §7.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use super::*;
use crate::cloudflare::error::Exit;
use crate::cloudflare::fake::{Recording, failed};
use crate::cloudflare::{Op, WranglerError};
use crate::deploy::Deployment;
use crate::deploy::ledger::SplitRecord;

const SCRIPT: &str = "shop-orders";

/// What goes wrong, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kill {
    None,
    /// `deployments status` fails on its `n`th call (1-based).
    Status(usize),
    /// `versions upload` fails and nothing is made.
    Upload,
    /// `versions deploy` fails and nothing lands.
    DeployRefused,
    /// `versions deploy` lands, and its reply is lost (the exit says it failed).
    DeployLandsReplyLost,
    /// `versions deploy` is interrupted by Ctrl-C before it lands.
    DeployInterrupted,
    /// `versions deploy` lands and something else deployed on top before the read.
    SomeoneDeploysAfter,
}

/// The account: a Worker's deployments, newest first, and what was asked of it.
struct Model {
    deployments: Vec<Deployment>,
    uploads: u32,
    statuses: usize,
    kill: Kill,
    log: Vec<String>,
}

impl Model {
    fn new(stable: &str) -> Rc<RefCell<Model>> {
        Rc::new(RefCell::new(Model {
            deployments: vec![dep("d0", &[(stable, 100)])],
            uploads: 0,
            statuses: 0,
            kill: Kill::None,
            log: Vec::new(),
        }))
    }
}

fn dep(id: &str, versions: &[(&str, u32)]) -> Deployment {
    Deployment {
        id: id.into(),
        created_on: "t".into(),
        trigger: Some("deployment".into()),
        message: None,
        versions: versions.iter().map(|(v, p)| (v.to_string(), *p)).collect(),
    }
}

fn status_json(d: &Deployment) -> String {
    serde_json::json!({
        "id": d.id,
        "created_on": d.created_on,
        "annotations": { "workers/triggered_by": "deployment" },
        "versions": d.versions.iter()
            .map(|(v, p)| serde_json::json!({ "version_id": v, "percentage": p }))
            .collect::<Vec<_>>(),
    })
    .to_string()
}

/// A `CloudflareApi` over the model.
fn api(model: &Rc<RefCell<Model>>) -> Recording {
    let model = Rc::clone(model);
    Recording::new(move |op: &Op<'_>| -> Result<String, WranglerError> {
        let mut m = model.borrow_mut();
        m.log.push(op.line());
        match op {
            Op::VersionsUpload { .. } => {
                if m.kill == Kill::Upload {
                    return Err(failed(op, "", "upload refused"));
                }
                m.uploads += 1;
                let id = format!("v{}", m.uploads);
                Ok(format!(
                    "{{\"type\":\"wrangler-session\"}}\n{{\"type\":\"version-upload\",\"version_id\":\"{id}\"}}\n"
                ))
            }
            Op::VersionsDeploy { versions, .. } => {
                let landed = dep(
                    &format!("d{}", m.deployments.len()),
                    &versions
                        .iter()
                        .map(|(v, p)| (*v, *p))
                        .collect::<Vec<(&str, u32)>>(),
                );
                match m.kill {
                    Kill::DeployRefused => Err(failed(op, "", "the percentages did not add up")),
                    Kill::DeployInterrupted => {
                        Err(WranglerError::exit(op, Exit::Signal(2), "", ""))
                    }
                    Kill::DeployLandsReplyLost => {
                        m.deployments.insert(0, landed);
                        Err(failed(op, "", "connection reset"))
                    }
                    Kill::SomeoneDeploysAfter => {
                        m.deployments.insert(0, landed);
                        let other = dep("dX", &[("outside", 100)]);
                        m.deployments.insert(0, other);
                        Ok(String::new())
                    }
                    _ => {
                        m.deployments.insert(0, landed);
                        Ok(String::new())
                    }
                }
            }
            Op::DeploymentsStatus { .. } => {
                m.statuses += 1;
                if m.kill == Kill::Status(m.statuses) {
                    return Err(failed(op, "", "network down"));
                }
                Ok(status_json(&m.deployments[0]))
            }
            other => panic!("the apply asked for {}", other.line()),
        }
    })
}

/// A ledger in memory whose `n`th write can fail.
#[derive(Default)]
struct Mem {
    splits: BTreeMap<String, SplitRecord>,
    /// Every record written, in order.
    writes: Vec<SplitRecord>,
    fail_write: Option<usize>,
    attempts: usize,
    /// The Workers whose split was promoted, in order.
    promoted: Vec<String>,
    /// What each promoted Worker's record became: the candidate's.
    live: BTreeMap<String, SplitRecord>,
}

impl SplitLedger for Mem {
    fn split(&self, worker: &str) -> Option<SplitRecord> {
        self.splits.get(worker).cloned()
    }

    fn promote(&mut self, worker: &str) -> Result<(), String> {
        self.attempts += 1;
        if self.fail_write == Some(self.attempts) {
            return Err("disk full".into());
        }
        // The move: the candidate's record is the Worker's now, and the split is gone.
        if let Some(split) = self.splits.remove(worker) {
            self.live.insert(worker.to_string(), split);
        }
        self.promoted.push(worker.to_string());
        Ok(())
    }

    fn record(&mut self, worker: &str, record: SplitRecord) -> Result<(), String> {
        self.attempts += 1;
        if self.fail_write == Some(self.attempts) {
            return Err("disk full".into());
        }
        self.writes.push(record.clone());
        self.splits.insert(worker.to_string(), record);
        Ok(())
    }
}

fn recorded() -> Recorded {
    Recorded {
        build: Some("b-2".into()),
        contracts: BTreeMap::from([("Quote".into(), "ab12".into())]),
        expects: BTreeMap::new(),
        foreign: BTreeMap::from([(
            "partner".into(),
            BTreeMap::from([("Quote".into(), "ab12".into())]),
        )]),
        contract_owners: BTreeMap::from([("Quote".into(), "shop.pricing".into())]),
        trace_sample: Some(1000),
    }
}

fn start(
    api: &Recording,
    ledger: &mut Mem,
    percentage: u8,
    candidate: &Recorded,
) -> Result<Applied, Stopped> {
    apply_start(
        api,
        ledger,
        &Request {
            worker: SCRIPT,
            script: SCRIPT,
            worker_dir: Path::new("."),
            environment: "default",
            percentage,
            stable: "s1",
            upload_args: &["--tag".to_string(), "bynk-b-2".to_string()],
            candidate,
            pins: &BTreeMap::new(),
        },
    )
}

/// [`start`] for a candidate caller pinned to the callee candidates in `pins`.
fn start_pinned(
    api: &Recording,
    ledger: &mut Mem,
    percentage: u8,
    candidate: &Recorded,
    pins: &BTreeMap<String, String>,
) -> Result<Applied, Stopped> {
    apply_start(
        api,
        ledger,
        &Request {
            worker: SCRIPT,
            script: SCRIPT,
            worker_dir: Path::new("."),
            environment: "default",
            percentage,
            stable: "s1",
            upload_args: &["--tag".to_string(), "bynk-b-2".to_string()],
            candidate,
            pins,
        },
    )
}

fn calls(model: &Rc<RefCell<Model>>) -> Vec<String> {
    model.borrow().log.clone()
}

fn uploads(model: &Rc<RefCell<Model>>) -> usize {
    calls(model)
        .iter()
        .filter(|l| l.starts_with("versions upload"))
        .count()
}

fn newest(model: &Rc<RefCell<Model>>) -> Vec<(String, u32)> {
    model.borrow().deployments[0].versions.clone()
}

fn split(of: &[(&str, u32)]) -> Vec<(String, u32)> {
    of.iter().map(|(v, p)| (v.to_string(), *p)).collect()
}

// ---- the whole run -----------------------------------------------------------------------------

/// Steps 3 to 5 in order, with the ledger written after the upload (0%) and after the routing
/// (p, with the candidate's facts and the deployment that made it).
#[test]
fn a_start_uploads_records_routes_confirms_and_records_again() {
    let model = Model::new("s1");
    let api = api(&model);
    let mut ledger = Mem::default();
    let applied = start(&api, &mut ledger, 10, &recorded()).unwrap();
    assert_eq!(applied.outcome, Outcome::Started { percentage: 10 });
    assert_eq!(applied.candidate, "v1");
    assert_eq!(
        calls(&model),
        [
            "deployments status --name shop-orders --json",
            "versions upload --tag bynk-b-2",
            "versions deploy s1@90% v1@10% --name shop-orders --message bynk split -y",
            "deployments status --name shop-orders --json",
        ]
    );
    assert_eq!(ledger.writes.len(), 2);
    assert_eq!(
        (
            ledger.writes[0].percentage,
            ledger.writes[0].candidate.as_str()
        ),
        (0, "v1")
    );
    // The uploaded record already names its build, so a resume can tell it is the same one.
    assert_eq!(ledger.writes[0].build.as_deref(), Some("b-2"));
    let done = &ledger.writes[1];
    assert_eq!((done.stable.as_str(), done.percentage), ("s1", 10));
    assert_eq!(done.deployment.as_deref(), Some("d1"));
    assert_eq!(done.build.as_deref(), Some("b-2"));
    assert_eq!(done.contracts["Quote"], "ab12");
    assert_eq!(done.trace_sample, Some(1000));
    assert_eq!(newest(&model), split(&[("s1", 90), ("v1", 10)]));
}

/// Re-running the same command after it finished changes nothing.
#[test]
fn a_finished_start_run_again_is_left_alone() {
    let model = Model::new("s1");
    let api = api(&model);
    let mut ledger = Mem::default();
    start(&api, &mut ledger, 10, &recorded()).unwrap();
    let before = (calls(&model).len(), ledger.writes.len());
    let again = start(&api, &mut ledger, 10, &recorded()).unwrap();
    assert_eq!(again.outcome, Outcome::Unchanged);
    assert_eq!(uploads(&model), 1);
    // One more read of the account, no upload, no route, no write.
    assert_eq!(calls(&model).len(), before.0 + 1);
    assert_eq!(ledger.writes.len(), before.1);
}

// ---- killed at each step -----------------------------------------------------------------------

/// Run once with `kill`, then once again with the account and ledger as the first run left them.
fn killed_then_rerun(kill: Kill, fail_write: Option<usize>) -> (Rc<RefCell<Model>>, Mem, Stopped) {
    let model = Model::new("s1");
    model.borrow_mut().kill = kill;
    let api = api(&model);
    let mut ledger = Mem {
        fail_write,
        ..Mem::default()
    };
    let stopped = start(&api, &mut ledger, 10, &recorded()).expect_err("the first run is stopped");
    (model, ledger, stopped)
}

fn rerun(model: &Rc<RefCell<Model>>, ledger: &mut Mem) -> Applied {
    {
        let mut m = model.borrow_mut();
        m.kill = Kill::None;
        m.log.clear();
    }
    ledger.fail_write = None;
    start(&api(model), ledger, 10, &recorded()).expect("the re-run finishes")
}

#[test]
fn killed_reading_the_account_nothing_happened_and_the_rerun_does_all_of_it() {
    let (model, mut ledger, stopped) = killed_then_rerun(Kill::Status(1), None);
    assert_eq!(stopped.step(), Some(Step::Read));
    assert_eq!(uploads(&model), 0);
    assert!(ledger.writes.is_empty());
    let applied = rerun(&model, &mut ledger);
    assert_eq!(applied.outcome, Outcome::Started { percentage: 10 });
    assert_eq!(uploads(&model), 1);
    assert_eq!(newest(&model), split(&[("s1", 90), ("v1", 10)]));
}

#[test]
fn killed_at_the_upload_nothing_is_recorded_and_the_rerun_uploads() {
    let (model, mut ledger, stopped) = killed_then_rerun(Kill::Upload, None);
    assert_eq!(stopped.step(), Some(Step::Upload));
    assert!(ledger.writes.is_empty());
    assert_eq!(newest(&model), split(&[("s1", 100)]));
    rerun(&model, &mut ledger);
    assert_eq!(newest(&model), split(&[("s1", 90), ("v1", 10)]));
}

/// The upload landed and its record did not: the candidate exists on the account but nothing says
/// so, so the message names it and a re-run uploads a second version (versions are kept 30 days).
#[test]
fn killed_recording_the_upload_the_candidate_is_named_and_the_rerun_uploads_again() {
    let (model, mut ledger, stopped) = killed_then_rerun(Kill::None, Some(1));
    assert_eq!(stopped.step(), Some(Step::RecordUploaded));
    assert!(stopped.to_string().contains("v1"), "{stopped}");
    assert!(ledger.splits.is_empty());
    assert_eq!(newest(&model), split(&[("s1", 100)]));
    let applied = rerun(&model, &mut ledger);
    assert_eq!(applied.candidate, "v2");
    assert_eq!(uploads(&model), 1, "the re-run uploads once more");
}

/// The upload is recorded at 0% and the routing is refused: the re-run resumes at the routing and
/// never uploads again.
#[test]
fn killed_at_the_routing_the_rerun_routes_without_uploading_again() {
    let (model, mut ledger, stopped) = killed_then_rerun(Kill::DeployRefused, None);
    assert_eq!(stopped.step(), Some(Step::Route));
    assert_eq!(ledger.splits[SCRIPT].percentage, 0);
    assert_eq!(ledger.splits[SCRIPT].candidate, "v1");
    assert_eq!(newest(&model), split(&[("s1", 100)]));
    let applied = rerun(&model, &mut ledger);
    assert_eq!(applied.outcome, Outcome::Started { percentage: 10 });
    assert_eq!(applied.candidate, "v1");
    assert_eq!(uploads(&model), 0, "no second upload after the record");
    assert!(
        calls(&model)
            .iter()
            .any(|l| l.starts_with("versions deploy")),
        "{:?}",
        calls(&model)
    );
    assert_eq!(newest(&model), split(&[("s1", 90), ("v1", 10)]));
}

/// Ctrl-C during the routing is an interrupted run: nothing landed, the record says 0%, and the
/// next run resumes from the account.
#[test]
fn an_interrupted_routing_is_resumed_from_the_account() {
    let (model, mut ledger, stopped) = killed_then_rerun(Kill::DeployInterrupted, None);
    assert_eq!(stopped.step(), Some(Step::Route));
    assert_eq!(ledger.splits[SCRIPT].percentage, 0);
    rerun(&model, &mut ledger);
    assert_eq!(uploads(&model), 0);
    assert_eq!(newest(&model), split(&[("s1", 90), ("v1", 10)]));
}

/// S4': the deploy landed and its reply was lost. Reading the account settles it in the same run:
/// the two versions are there at the right percentages, so it is recorded and finished.
#[test]
fn a_deploy_that_landed_with_its_reply_lost_is_settled_by_reading_the_account() {
    let model = Model::new("s1");
    model.borrow_mut().kill = Kill::DeployLandsReplyLost;
    let api = api(&model);
    let mut ledger = Mem::default();
    let applied = start(&api, &mut ledger, 10, &recorded()).unwrap();
    assert_eq!(applied.outcome, Outcome::Started { percentage: 10 });
    assert_eq!(ledger.splits[SCRIPT].percentage, 10);
    assert_eq!(uploads(&model), 1);
}

/// Killed reading back the routing: the account has the split, the ledger says 0%. The re-run
/// finds the recorded pair at the requested percentage and records it (§7.3 row 3), routing
/// nothing again.
#[test]
fn killed_confirming_the_routing_the_rerun_records_what_the_account_has() {
    // `status` call 1 is the read, call 2 the confirmation.
    let (model, mut ledger, stopped) = killed_then_rerun(Kill::Status(2), None);
    assert_eq!(stopped.step(), Some(Step::Confirm));
    assert_eq!(ledger.splits[SCRIPT].percentage, 0);
    assert_eq!(newest(&model), split(&[("s1", 90), ("v1", 10)]));
    let applied = rerun(&model, &mut ledger);
    assert_eq!(applied.outcome, Outcome::Started { percentage: 10 });
    assert_eq!(ledger.splits[SCRIPT].percentage, 10);
    assert_eq!(uploads(&model), 0);
    assert!(
        !calls(&model)
            .iter()
            .any(|l| l.starts_with("versions deploy")),
        "routing is not repeated: {:?}",
        calls(&model)
    );
}

/// Killed recording the routing: the account has the split and the ledger says 0%; the re-run
/// records it and is done, with no upload and no second routing.
#[test]
fn killed_recording_the_routing_the_rerun_records_it_without_routing_again() {
    let (model, mut ledger, stopped) = killed_then_rerun(Kill::None, Some(2));
    assert_eq!(stopped.step(), Some(Step::RecordRouted));
    assert_eq!(ledger.splits[SCRIPT].percentage, 0);
    let applied = rerun(&model, &mut ledger);
    assert_eq!(applied.outcome, Outcome::Started { percentage: 10 });
    assert_eq!(ledger.splits[SCRIPT].percentage, 10);
    assert_eq!(uploads(&model), 0);
    assert!(
        !calls(&model)
            .iter()
            .any(|l| l.starts_with("versions deploy"))
    );
}

/// Something deployed on top between the routing and the read: unconfirmed, and the record stays
/// as the upload left it.
#[test]
fn a_newest_deployment_that_is_not_the_split_is_unconfirmed() {
    let (model, ledger, stopped) = killed_then_rerun(Kill::SomeoneDeploysAfter, None);
    assert_eq!(stopped.step(), Some(Step::Confirm));
    assert!(matches!(stopped, Stopped::Unconfirmed(_)), "{stopped}");
    assert_eq!(
        ledger.splits[SCRIPT].percentage, 0,
        "the record stays as written"
    );
    assert_eq!(newest(&model), split(&[("outside", 100)]));
}

/// Re-running after something deployed on top: the account is `outside` at 100%, the ledger holds
/// the 0% record, so the re-run is refused stale with no upload and no routing.
#[test]
fn a_rerun_after_unconfirmed_is_refused_stale_and_touches_nothing() {
    let (model, mut ledger, _) = killed_then_rerun(Kill::SomeoneDeploysAfter, None);
    {
        let mut m = model.borrow_mut();
        m.kill = Kill::None;
        m.log.clear();
    }
    let stopped = start(&api(&model), &mut ledger, 10, &recorded()).expect_err("refused");
    assert_eq!(stopped.codes(), vec![code::LEDGER_STALE]);
    assert_eq!(uploads(&model), 0, "no second upload");
    assert!(!calls(&model).iter().any(|c| c.contains("versions deploy")));
}

/// A percentage outside 1 to 99 is refused before anything is called.
#[test]
fn a_percentage_outside_one_to_ninety_nine_is_refused_before_any_call() {
    for p in [0u8, 100, 101, 255] {
        let model = Model::new("s1");
        let mut ledger = Mem::default();
        let stopped = start(&api(&model), &mut ledger, p, &recorded()).expect_err("refused");
        assert_eq!(stopped.step(), Some(Step::Read), "{p}");
        assert!(calls(&model).is_empty(), "{p}");
        assert!(ledger.writes.is_empty(), "{p}");
    }
}

// ---- adjusting and resuming --------------------------------------------------------------------

fn open_at(percentage: u32) -> (Rc<RefCell<Model>>, Mem) {
    let model = Model::new("s1");
    model.borrow_mut().deployments =
        vec![dep("d1", &[("s1", 100 - percentage), ("v1", percentage)])];
    let mut ledger = Mem::default();
    ledger.splits.insert(
        SCRIPT.into(),
        SplitRecord {
            stable: "s1".into(),
            candidate: "v1".into(),
            percentage: percentage as u8,
            build: Some("b-2".into()),
            ..SplitRecord::default()
        },
    );
    (model, ledger)
}

/// The same build at another percentage: route and confirm only. No upload.
#[test]
fn an_adjustment_routes_and_records_without_uploading() {
    let (model, mut ledger) = open_at(10);
    let applied = start(&api(&model), &mut ledger, 50, &recorded()).unwrap();
    assert_eq!(applied.outcome, Outcome::Adjusted { from: 10, to: 50 });
    assert_eq!(uploads(&model), 0);
    assert_eq!(newest(&model), split(&[("s1", 50), ("v1", 50)]));
    assert_eq!(ledger.splits[SCRIPT].percentage, 50);
    assert_eq!(ledger.splits[SCRIPT].candidate, "v1");
}

/// D11(b): a candidate caller's pins are recorded when its upload is, and again when it is routed.
#[test]
fn a_candidate_callers_pins_are_recorded_with_its_upload_and_its_routing() {
    let model = Model::new("s1");
    let api = api(&model);
    let mut ledger = Mem::default();
    let pins = BTreeMap::from([("shop-pricing".to_string(), "c-9".to_string())]);
    start_pinned(&api, &mut ledger, 10, &recorded(), &pins).unwrap();
    assert_eq!(ledger.writes.len(), 2);
    assert_eq!(ledger.writes[0].pins, pins, "recorded with the upload");
    assert_eq!(ledger.writes[1].pins, pins, "and with the routing");
    // A caller that pins nothing records none.
    let model = Model::new("s1");
    let mut plain = Mem::default();
    start(&self::api(&model), &mut plain, 10, &recorded()).unwrap();
    assert!(plain.writes.iter().all(|w| w.pins.is_empty()));
}

/// D11(b): a resume or an adjustment of a candidate caller refuses when the callee's candidate it
/// was pinned to is another version now, and changes nothing.
#[test]
fn a_candidate_caller_pinned_to_another_callee_candidate_is_refused_stale() {
    let (model, mut ledger) = open_at(10);
    let baked = BTreeMap::from([("shop-pricing".to_string(), "c-1".to_string())]);
    ledger.splits.get_mut(SCRIPT).unwrap().pins = baked.clone();
    let now = BTreeMap::from([("shop-pricing".to_string(), "c-2".to_string())]);
    let stopped = start_pinned(&api(&model), &mut ledger, 50, &recorded(), &now).unwrap_err();
    assert_eq!(stopped.codes(), ["bynk.split.pin_stale"]);
    assert_eq!(uploads(&model), 0);
    assert!(
        !calls(&model)
            .iter()
            .any(|l| l.starts_with("versions deploy")),
        "{:?}",
        calls(&model)
    );
    // The same pins carry on: an adjustment.
    let applied = start_pinned(&api(&model), &mut ledger, 50, &recorded(), &baked).unwrap();
    assert_eq!(applied.outcome, Outcome::Adjusted { from: 10, to: 50 });
    assert_eq!(ledger.splits[SCRIPT].pins, baked);
    // No pins now where some were baked in is stale here; a callee *promoted* since keeps its pin
    // before the request is made (`keep_pins_of_promoted_callees` in `split_run`), so it does not
    // reach this.
    let (model, mut ledger) = open_at(10);
    ledger.splits.get_mut(SCRIPT).unwrap().pins = baked;
    let stopped =
        start_pinned(&api(&model), &mut ledger, 50, &recorded(), &BTreeMap::new()).unwrap_err();
    assert_eq!(stopped.codes(), ["bynk.split.pin_stale"]);
}

/// A lost write of 10% -> 50%: the account is at 50 and the ledger at 10. Asked again for 50, the
/// run records what the account has and routes nothing.
#[test]
fn a_lost_adjustment_record_is_found_from_the_account() {
    let (model, mut ledger) = open_at(10);
    model.borrow_mut().deployments = vec![dep("d2", &[("s1", 50), ("v1", 50)])];
    let applied = start(&api(&model), &mut ledger, 50, &recorded()).unwrap();
    assert_eq!(applied.outcome, Outcome::Adjusted { from: 10, to: 50 });
    assert_eq!(ledger.splits[SCRIPT].percentage, 50);
    assert!(
        !calls(&model)
            .iter()
            .any(|l| l.starts_with("versions deploy"))
    );
}

/// §7.1: a different build for a Worker that already has a candidate is refused, never routed.
#[test]
fn a_different_build_is_refused_open_and_nothing_is_called() {
    let (model, mut ledger) = open_at(10);
    let other = Recorded {
        build: Some("b-9".into()),
        ..recorded()
    };
    let stopped = start(&api(&model), &mut ledger, 50, &other).unwrap_err();
    assert_eq!(stopped.codes(), ["bynk.split.open"]);
    assert_eq!(uploads(&model), 0);
    assert!(
        !calls(&model)
            .iter()
            .any(|l| l.starts_with("versions deploy"))
    );
}

// ---- the account changed since the plan --------------------------------------------------------

/// Someone deployed between the plan and the apply: refused before anything is uploaded.
#[test]
fn a_stable_that_is_no_longer_live_is_refused_stale() {
    let model = Model::new("s1");
    model.borrow_mut().deployments = vec![dep("d9", &[("other", 100)])];
    let mut ledger = Mem::default();
    let stopped = start(&api(&model), &mut ledger, 10, &recorded()).unwrap_err();
    assert_eq!(stopped.codes(), ["bynk.split.ledger_stale"]);
    assert_eq!(uploads(&model), 0);
    assert!(ledger.writes.is_empty());
}

/// A split on the account the ledger does not record: refused, nothing changes.
#[test]
fn a_split_the_ledger_does_not_record_is_refused_unrecorded() {
    let model = Model::new("s1");
    model.borrow_mut().deployments = vec![dep("d1", &[("s1", 90), ("v1", 10)])];
    let mut ledger = Mem::default();
    let stopped = start(&api(&model), &mut ledger, 10, &recorded()).unwrap_err();
    assert_eq!(stopped.codes(), ["bynk.split.unrecorded"]);
    assert_eq!(model.borrow().log.len(), 1, "only the read");
}

// ---- the ledger writer -------------------------------------------------------------------------

/// The real sink writes through `LedgerWriter`, so each record is an atomic write of the lock.
#[test]
fn the_ledger_writer_records_a_split_in_the_lock_file() {
    let dir = std::env::temp_dir().join(format!("bynk-split-apply-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bynk.deploy.lock");
    let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
    let mut writer = crate::deploy::apply::LedgerWriter::new(&mut lock, &path);
    {
        let mut sink = WriterLedger::new(&mut writer, "default");
        assert!(sink.split(SCRIPT).is_none());
        sink.record(
            SCRIPT,
            SplitRecord {
                stable: "s1".into(),
                candidate: "v1".into(),
                percentage: 0,
                ..SplitRecord::default()
            },
        )
        .unwrap();
        assert_eq!(sink.split(SCRIPT).unwrap().candidate, "v1");
    }
    let read = crate::deploy::ledger::read_lock(&path).unwrap();
    assert_eq!(read.splits("default")[SCRIPT].percentage, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Something deployed on top of an adjustment: unconfirmed, and the ledger keeps the earlier
/// routed percentage (not a 0% record).
#[test]
fn an_unconfirmed_adjustment_keeps_the_earlier_routed_record() {
    let (model, mut ledger) = open_at(10);
    model.borrow_mut().kill = Kill::SomeoneDeploysAfter;
    let stopped = start(&api(&model), &mut ledger, 50, &recorded()).expect_err("unconfirmed");
    assert!(matches!(stopped, Stopped::Unconfirmed(_)), "{stopped}");
    assert_eq!(ledger.splits[SCRIPT].percentage, 10);
    assert_eq!(uploads(&model), 0);
}

/// A refused adjustment: the account is unchanged and so is the ledger.
#[test]
fn a_refused_adjustment_keeps_the_earlier_routed_record() {
    let (model, mut ledger) = open_at(10);
    model.borrow_mut().kill = Kill::DeployRefused;
    let stopped = start(&api(&model), &mut ledger, 50, &recorded()).expect_err("refused");
    assert_eq!(stopped.step(), Some(Step::Route));
    assert_eq!(ledger.splits[SCRIPT].percentage, 10);
    assert_eq!(newest(&model), split(&[("s1", 90), ("v1", 10)]));
}

// ---- promoting -----------------------------------------------------------------------------------

fn promote(model: &Rc<RefCell<Model>>, ledger: &mut Mem) -> Result<Promoted, Stopped> {
    apply_promote(&api(model), ledger, (SCRIPT, SCRIPT))
}

/// The run `kill` stops, then the account and ledger as it left them, with the log cleared.
fn promote_killed(kill: Kill, fail_write: Option<usize>) -> (Rc<RefCell<Model>>, Mem, Stopped) {
    let (model, mut ledger) = open_at(10);
    model.borrow_mut().kill = kill;
    ledger.fail_write = fail_write;
    let stopped = promote(&model, &mut ledger).expect_err("the first run is stopped");
    {
        let mut m = model.borrow_mut();
        m.kill = Kill::None;
        m.log.clear();
    }
    ledger.fail_write = None;
    (model, ledger, stopped)
}

fn deploys(model: &Rc<RefCell<Model>>) -> usize {
    calls(model)
        .iter()
        .filter(|l| l.starts_with("versions deploy"))
        .count()
}

/// §8.1: the candidate becomes the only version at 100%, with the message the revert reads, and
/// the ledger moves in one write: the split is gone and the Worker's record is replaced.
#[test]
fn a_promotion_makes_the_candidate_alone_and_moves_the_record() {
    let (model, mut ledger) = open_at(10);
    let promoted = promote(&model, &mut ledger).unwrap();
    assert_eq!(
        promoted,
        Promoted {
            candidate: "v1".into(),
            already: false
        }
    );
    assert_eq!(newest(&model), split(&[("v1", 100)]));
    assert_eq!(
        calls(&model)
            .iter()
            .filter(|l| l.starts_with("versions deploy"))
            .collect::<Vec<_>>(),
        ["versions deploy v1@100% --name shop-orders --message bynk split promote -y"]
    );
    assert!(ledger.splits.is_empty());
    assert_eq!(ledger.promoted, [SCRIPT]);
    // The Worker's record is now the candidate's, with everything the split carried.
    let live = &ledger.live[SCRIPT];
    assert_eq!(live.candidate, "v1");
    assert_eq!(live.build.as_deref(), Some("b-2"));
    assert_eq!(uploads(&model), 0);
}

/// A refused `versions deploy` changes nothing; the re-run promotes.
#[test]
fn a_refused_promotion_changes_nothing_and_the_rerun_promotes() {
    let (model, mut ledger, stopped) = promote_killed(Kill::DeployRefused, None);
    assert_eq!(stopped.step(), Some(Step::Route));
    assert_eq!(ledger.splits[SCRIPT].percentage, 10);
    assert!(ledger.promoted.is_empty());
    assert!(promote(&model, &mut ledger).is_ok());
    assert!(ledger.splits.is_empty());
}

/// A `versions deploy` that landed with its reply lost is settled by reading the account.
#[test]
fn a_promotion_that_landed_with_its_reply_lost_is_recorded() {
    let (model, mut ledger) = open_at(10);
    model.borrow_mut().kill = Kill::DeployLandsReplyLost;
    let promoted = promote(&model, &mut ledger).unwrap();
    assert!(!promoted.already);
    assert_eq!(newest(&model), split(&[("v1", 100)]));
    assert!(ledger.splits.is_empty());
}

/// The reading back fails after the deploy landed: the run stops at the confirmation, and the
/// re-run records it from the account without deploying again.
#[test]
fn a_promotion_killed_confirming_is_recorded_by_the_rerun_without_deploying_again() {
    // Status 1 is the read before the deploy, 2 the read after it.
    let (model, mut ledger, stopped) = promote_killed(Kill::Status(2), None);
    assert_eq!(stopped.step(), Some(Step::Confirm));
    assert_eq!(newest(&model), split(&[("v1", 100)]));
    assert_eq!(ledger.splits[SCRIPT].percentage, 10, "not recorded yet");
    let promoted = promote(&model, &mut ledger).unwrap();
    assert!(promoted.already);
    assert_eq!(deploys(&model), 0);
    assert!(ledger.splits.is_empty());
}

/// The record's write fails after the account moved: the re-run records it, deploying nothing.
#[test]
fn a_promotion_whose_record_failed_is_recorded_by_the_rerun() {
    let (model, mut ledger, stopped) = promote_killed(Kill::None, Some(1));
    assert_eq!(stopped.step(), Some(Step::RecordRouted));
    assert_eq!(newest(&model), split(&[("v1", 100)]));
    let promoted = promote(&model, &mut ledger).unwrap();
    assert!(promoted.already);
    assert_eq!(deploys(&model), 0);
    assert!(ledger.splits.is_empty());
}

/// Something deployed on top of the promotion: unconfirmed, the ledger keeps the split, and the
/// re-run is refused stale (the account has a version the ledger does not know).
#[test]
fn a_promotion_with_something_deployed_on_top_is_unconfirmed() {
    let (model, mut ledger, stopped) = promote_killed(Kill::SomeoneDeploysAfter, None);
    assert!(matches!(stopped, Stopped::Unconfirmed(_)), "{stopped}");
    assert_eq!(ledger.splits[SCRIPT].percentage, 10);
    let again = promote(&model, &mut ledger).expect_err("refused");
    assert_eq!(again.codes(), vec![code::LEDGER_STALE]);
    assert_eq!(deploys(&model), 0);
}

/// No split, or a candidate uploaded and not routed: there is nothing to promote, and nothing is
/// called beyond the read.
#[test]
fn there_is_nothing_to_promote_without_a_routed_split() {
    let model = Model::new("s1");
    let mut ledger = Mem::default();
    let none = promote(&model, &mut ledger).expect_err("no split");
    assert_eq!(none.codes(), vec![code::NONE]);
    let (model, mut ledger) = open_at(10);
    ledger.splits.get_mut(SCRIPT).unwrap().percentage = 0;
    model.borrow_mut().deployments = vec![dep("d0", &[("s1", 100)])];
    let none = promote(&model, &mut ledger).expect_err("not routed");
    assert_eq!(none.codes(), vec![code::NONE]);
    assert_eq!(deploys(&model), 0);
}

/// A start against a split whose promotion landed unrecorded is refused stale, naming `--promote`;
/// only a promotion goes on from there.
#[test]
fn a_start_against_an_unrecorded_promotion_is_refused_stale() {
    let (model, mut ledger, _) = promote_killed(Kill::Status(2), None);
    let refused = start(&api(&model), &mut ledger, 10, &recorded()).expect_err("refused");
    assert_eq!(refused.codes(), vec![code::LEDGER_STALE]);
    assert_eq!(uploads(&model), 0);
    assert_eq!(deploys(&model), 0);
}
