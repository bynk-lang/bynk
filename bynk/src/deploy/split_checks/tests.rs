//! One test per `bynk.split.*` code of §6.3 (and the two of §6.1), the cron warning, and the
//! four-way contract table.

use std::collections::{BTreeMap, BTreeSet};

use bynk_check::contract_compat::{ServiceShape, Shape};

use super::*;
use crate::deploy::config::{ContainerDecl, Resources};
use crate::deploy::ledger::Expects;

fn deployment(versions: &[(&str, u32)]) -> Deployment {
    Deployment {
        id: "d".into(),
        created_on: "t".into(),
        trigger: None,
        message: None,
        versions: versions.iter().map(|(v, p)| (v.to_string(), *p)).collect(),
    }
}

/// Facts for a Worker with one agent, one database and no crons (`Some([])`).
fn facts() -> Facts {
    Facts {
        v: 1,
        migrations: BTreeMap::from([("DB".into(), vec!["0001.sql".into()])]),
        agents: BTreeMap::from([("shop.Cart".into(), 3)]),
        agent_shapes: BTreeMap::from([("shop.Cart".into(), "aaaa".into())]),
        crons: Some(vec![]),
        routes: Some(vec![]),
        custom_domains: Some(vec![]),
        classes: vec!["Cart".into()],
        ids: BTreeMap::from([("DB".into(), "db-1".into())]),
        build: Some("b-2".into()),
        ..Facts::default()
    }
}

struct Case {
    secrets: Vec<String>,
    secrets_unreadable: bool,
    create: Vec<String>,
    accepted: BTreeSet<String>,
    applied: BTreeMap<String, Vec<String>>,
    credentials: bool,
    wrangler_ok: bool,
    move_open: bool,
    declared: Resources,
    stable: Option<Facts>,
    candidate: Option<Facts>,
    ledger: Option<SplitRecord>,
}

impl Case {
    /// A clean start: the stable is on the account alone, every check passes.
    fn clean() -> Case {
        Case {
            secrets: vec![],
            secrets_unreadable: false,
            create: vec![],
            accepted: BTreeSet::new(),
            applied: BTreeMap::from([("DB".into(), vec!["0001.sql".into()])]),
            credentials: true,
            wrangler_ok: true,
            move_open: false,
            declared: Resources::default(),
            stable: Some(Facts {
                build: Some("b-1".into()),
                ..facts()
            }),
            candidate: Some(facts()),
            ledger: None,
        }
    }

    fn start(&self, account: AccountState<'_>) -> StartVerdict {
        let run = Run {
            worker: "shop-orders",
            credentials: self.credentials,
            wrangler_ok: self.wrangler_ok,
            secret_changes: &self.secrets,
            secrets_unreadable: self.secrets_unreadable,
            would_create: &self.create,
            agent_move_open: self.move_open,
            accepted_schema_ahead: &self.accepted,
            applied: &self.applied,
        };
        check_start(
            &run,
            10,
            &self.declared,
            Sides {
                stable: self.stable.as_ref(),
                candidate: self.candidate.as_ref(),
            },
            account,
            self.ledger.as_ref(),
        )
    }

    fn codes(&self) -> Vec<String> {
        let d = deployment(&[("s", 100)]);
        self.start(AccountState::Newest(&d))
            .findings
            .refusals
            .into_iter()
            .map(|e| e.code)
            .collect()
    }
}

#[test]
fn a_clean_start_passes_every_check() {
    let case = Case::clean();
    let d = deployment(&[("s", 100)]);
    let v = case.start(AccountState::Newest(&d));
    assert_eq!(v.findings, Findings::default());
    assert_eq!(v.disposition, Disposition::WouldStart);
}

#[test]
fn credentials_missing() {
    let mut case = Case::clean();
    case.credentials = false;
    assert_eq!(case.codes(), ["bynk.split.credentials_missing"]);
}

#[test]
fn wrangler_old() {
    let mut case = Case::clean();
    case.wrangler_ok = false;
    assert_eq!(case.codes(), ["bynk.split.wrangler_old"]);
}

#[test]
fn move_open() {
    let mut case = Case::clean();
    case.move_open = true;
    assert_eq!(case.codes(), ["bynk.split.move_open"]);
}

#[test]
fn no_stable() {
    let v = Case::clean().start(AccountState::NotDeployed);
    assert_eq!(v.disposition, Disposition::Refused);
    assert_eq!(v.findings.refusal_codes(), ["bynk.split.no_stable"]);
}

fn recorded(percentage: u8, build: Option<&str>) -> SplitRecord {
    SplitRecord {
        stable: "s".into(),
        candidate: "c".into(),
        percentage,
        build: build.map(str::to_string),
        ..SplitRecord::default()
    }
}

#[test]
fn open_for_a_different_build_or_one_that_cannot_be_told_apart() {
    let d = deployment(&[("s", 90), ("c", 10)]);
    let mut case = Case::clean();
    // The candidate's build is `b-2`; the open split was another.
    case.ledger = Some(recorded(10, Some("b-1")));
    let v = case.start(AccountState::Newest(&d));
    assert_eq!(v.findings.refusal_codes(), ["bynk.split.open"]);
    // No build identity on the record to compare: an unknown, so refused too.
    case.ledger = Some(recorded(10, None));
    assert_eq!(
        case.start(AccountState::Newest(&d))
            .findings
            .refusal_codes(),
        ["bynk.split.open"]
    );
}

/// §7.1: a candidate uploaded but not routed (`percentage = 0`) belongs to its build, so a run with
/// another build, or one that cannot be told apart, is refused rather than routed to it.
#[test]
fn a_different_build_is_not_routed_to_an_uploaded_candidate() {
    let d = deployment(&[("s", 100)]);
    let mut case = Case::clean();
    case.ledger = Some(recorded(0, Some("b-1")));
    let v = case.start(AccountState::Newest(&d));
    assert_eq!(v.findings.refusal_codes(), ["bynk.split.open"]);
    assert_eq!(v.disposition, Disposition::Refused);
    case.ledger = Some(recorded(0, None));
    assert_eq!(
        case.start(AccountState::Newest(&d))
            .findings
            .refusal_codes(),
        ["bynk.split.open"]
    );
}

#[test]
fn the_same_candidate_resumes_adjusts_or_is_left_alone() {
    let mut case = Case::clean();
    // Same build as the candidate's (`b-2`).
    let at = |pct: u32| deployment(&[("s", 100 - pct), ("c", pct)]);
    // Already at the requested 10%.
    case.ledger = Some(recorded(10, Some("b-2")));
    let d = at(10);
    assert_eq!(
        case.start(AccountState::Newest(&d)).disposition,
        Disposition::Unchanged
    );
    // At 25% on the account: an adjustment from there.
    let d = at(25);
    assert_eq!(
        case.start(AccountState::Newest(&d)).disposition,
        Disposition::WouldAdjust { from: 25 }
    );
    // Uploaded, not routed, the stable alone: route without uploading.
    case.ledger = Some(recorded(0, Some("b-2")));
    let d = deployment(&[("s", 100)]);
    assert_eq!(
        case.start(AccountState::Newest(&d)).disposition,
        Disposition::WouldResume
    );
}

#[test]
fn unrecorded_and_ledger_stale() {
    let case = Case::clean();
    let d = deployment(&[("s", 90), ("c", 10)]);
    assert_eq!(
        case.start(AccountState::Newest(&d))
            .findings
            .refusal_codes(),
        ["bynk.split.unrecorded"]
    );
    let mut stale = Case::clean();
    stale.ledger = Some(recorded(10, Some("b-2")));
    let d = deployment(&[("s", 90), ("x", 10)]);
    assert_eq!(
        stale
            .start(AccountState::Newest(&d))
            .findings
            .refusal_codes(),
        ["bynk.split.ledger_stale"]
    );
}

#[test]
fn facts_missing_on_either_side() {
    let mut case = Case::clean();
    case.stable = None;
    assert_eq!(case.codes(), ["bynk.split.facts_missing"]);
    let mut case = Case::clean();
    case.candidate = None;
    assert_eq!(case.codes(), ["bynk.split.facts_missing"]);
}

#[test]
fn agent_schema_and_layout() {
    let mut case = Case::clean();
    case.candidate
        .as_mut()
        .unwrap()
        .agents
        .insert("shop.Cart".into(), 4);
    assert_eq!(case.codes(), ["bynk.split.agent_schema"]);
    let mut case = Case::clean();
    case.candidate.as_mut().unwrap().layout = Some(2);
    assert_eq!(case.codes(), ["bynk.split.agent_schema"]);
}

#[test]
fn agent_surface_changed_and_unknown() {
    let mut case = Case::clean();
    case.candidate
        .as_mut()
        .unwrap()
        .agent_shapes
        .insert("shop.Cart".into(), "bbbb".into());
    assert_eq!(case.codes(), ["bynk.split.agent_surface_changed"]);
    // A stable deployed before surface hashes recorded none.
    let mut case = Case::clean();
    case.stable.as_mut().unwrap().agent_shapes.clear();
    assert_eq!(case.codes(), ["bynk.split.agent_surface_unknown"]);
    let mut case = Case::clean();
    case.candidate.as_mut().unwrap().agent_shapes.clear();
    assert_eq!(case.codes(), ["bynk.split.agent_surface_unknown"]);
}

#[test]
fn classes_changed() {
    let mut case = Case::clean();
    case.candidate
        .as_mut()
        .unwrap()
        .classes
        .push("Wishlist".into());
    assert_eq!(case.codes(), ["bynk.split.classes_changed"]);
}

#[test]
fn migrations_pending_until_applied_or_asserted() {
    let mut case = Case::clean();
    case.candidate
        .as_mut()
        .unwrap()
        .migrations
        .insert("DB".into(), vec!["0001.sql".into(), "0002.sql".into()]);
    assert_eq!(case.codes(), ["bynk.split.migrations_pending"]);
    let d = deployment(&[("s", 100)]);
    let found = case.start(AccountState::Newest(&d)).findings;
    assert_eq!(
        found.refusals[0].override_flag.as_deref(),
        Some("--accept-schema-ahead DB")
    );
    // Asserted additive for that binding: allowed.
    case.accepted.insert("DB".into());
    assert!(case.codes().is_empty());
    // Applied already (another Worker's deploy ran it): allowed.
    case.accepted.clear();
    case.applied
        .insert("DB".into(), vec!["0001.sql".into(), "0002.sql".into()]);
    assert!(case.codes().is_empty());
    // The applied list could not be read: an unknown, so pending.
    case.applied.clear();
    assert_eq!(case.codes(), ["bynk.split.migrations_pending"]);
}

#[test]
fn resource_changed_by_a_different_id_or_a_creation() {
    let mut case = Case::clean();
    case.candidate
        .as_mut()
        .unwrap()
        .ids
        .insert("DB".into(), "db-2".into());
    assert_eq!(case.codes(), ["bynk.split.resource_changed"]);
    let mut case = Case::clean();
    case.create.push("KV".into());
    assert_eq!(case.codes(), ["bynk.split.resource_changed"]);
}

#[test]
fn secrets() {
    let mut case = Case::clean();
    case.secrets.push("STRIPE_KEY".into());
    assert_eq!(case.codes(), ["bynk.split.secrets"]);
    let d = deployment(&[("s", 100)]);
    let found = case.start(AccountState::Newest(&d)).findings;
    assert_eq!(
        found.refusals[0].subject["secrets"],
        serde_json::json!(["STRIPE_KEY"])
    );
    assert_eq!(found.refusals[0].subject["unreadable"], false);
}

/// Secrets that could not be listed are refused too, with a fact saying so: never a pass.
#[test]
fn secrets_that_could_not_be_listed_are_refused() {
    let mut case = Case::clean();
    case.secrets_unreadable = true;
    assert_eq!(case.codes(), ["bynk.split.secrets"]);
    let d = deployment(&[("s", 100)]);
    let found = case.start(AccountState::Newest(&d)).findings;
    assert_eq!(found.refusals[0].subject["unreadable"], true);
    assert!(found.refusals[0].message.contains("could not be read"));
}

#[test]
fn membership_changed() {
    let mut case = Case::clean();
    case.candidate.as_mut().unwrap().contexts = vec!["shop.orders".into(), "shop.cart".into()];
    assert_eq!(case.codes(), ["bynk.split.membership_changed"]);
}

/// Every construct outside the audited list is refused, naming it.
#[test]
fn unsupported_surface_names_each_construct() {
    let cases: Vec<(Resources, &str)> = vec![
        (
            Resources {
                queues: vec!["jobs".into()],
                ..Default::default()
            },
            "a queue consumer",
        ),
        (
            Resources {
                consumed_event_queues: BTreeSet::from(["bynk-ev-x".to_string()]),
                ..Default::default()
            },
            "an event subscriber (a queue consumer)",
        ),
        (
            Resources {
                producer_queues: vec!["jobs".into()],
                ..Default::default()
            },
            "a queue producer",
        ),
        (
            Resources {
                email_addresses: vec!["a@b.c".into()],
                ..Default::default()
            },
            "an email handler",
        ),
        (
            Resources {
                containers: vec![ContainerDecl {
                    capability: "Renderer".into(),
                    class: "Renderer".into(),
                    build: "docker".into(),
                    instance_type: None,
                    adopt: None,
                }],
                ..Default::default()
            },
            "a container",
        ),
        (
            Resources {
                static_assets: true,
                ..Default::default()
            },
            "a static-assets binding",
        ),
    ];
    for (declared, construct) in cases {
        let mut case = Case::clean();
        case.declared = declared;
        let d = deployment(&[("s", 100)]);
        let found = case.start(AccountState::Newest(&d)).findings;
        assert_eq!(
            found.refusal_codes(),
            ["bynk.split.unsupported_surface"],
            "{construct}"
        );
        assert_eq!(found.refusals[0].subject["construct"], construct);
    }
    // What the audited list allows: no refusal.
    assert!(Case::clean().codes().is_empty());
    assert!(AUDITED_SURFACE.contains(&"cron triggers (set unchanged)"));
}

/// #5733: a timer on either side, whichever version would run its alarm.
#[test]
fn an_agent_with_timers_is_unsupported_surface() {
    let timed = |side: &mut Option<Facts>| {
        side.as_mut().unwrap().agent_timers = vec!["shop.Cart".into()];
    };
    let mut case = Case::clean();
    timed(&mut case.stable);
    assert_eq!(case.codes(), ["bynk.split.unsupported_surface"]);
    let mut case = Case::clean();
    timed(&mut case.stable);
    timed(&mut case.candidate);
    assert_eq!(case.codes(), ["bynk.split.unsupported_surface"]);
}

#[test]
fn a_changed_cron_set_is_unsupported_surface() {
    let mut case = Case::clean();
    case.stable.as_mut().unwrap().crons = Some(vec!["0 * * * *".into()]);
    case.candidate.as_mut().unwrap().crons = Some(vec!["*/5 * * * *".into()]);
    let d = deployment(&[("s", 100)]);
    let found = case.start(AccountState::Newest(&d)).findings;
    assert_eq!(found.refusal_codes(), ["bynk.split.unsupported_surface"]);
    assert_eq!(
        found.refusals[0].subject["construct"],
        "changed trigger set"
    );
}

/// #5130: routes and custom domains are part of the trigger set, compared as sorted sets.
#[test]
fn a_changed_route_or_custom_domain_is_a_changed_trigger_set() {
    let strings = |items: &[&str]| Some(items.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    for (kind, edit) in [
        (
            "routes",
            (|f: &mut Facts, v| f.routes = v) as fn(&mut Facts, Option<Vec<String>>),
        ),
        ("custom domains", |f, v| f.custom_domains = v),
    ] {
        let mut case = Case::clean();
        edit(case.stable.as_mut().unwrap(), strings(&["a.example.com"]));
        edit(
            case.candidate.as_mut().unwrap(),
            strings(&["b.example.com"]),
        );
        let d = deployment(&[("s", 100)]);
        let found = case.start(AccountState::Newest(&d)).findings;
        assert_eq!(
            found.refusal_codes(),
            ["bynk.split.unsupported_surface"],
            "{kind}"
        );
        assert_eq!(
            found.refusals[0].subject["construct"],
            "changed trigger set"
        );
        assert_eq!(
            found.refusals[0].subject["changed"],
            serde_json::json!([kind])
        );
        // The same set in another order is no change.
        let mut same = Case::clean();
        edit(
            same.stable.as_mut().unwrap(),
            strings(&["a.example.com", "b.example.com"]),
        );
        edit(
            same.candidate.as_mut().unwrap(),
            strings(&["b.example.com", "a.example.com"]),
        );
        assert!(same.codes().is_empty(), "{kind}");
        // One side with no record of it is unknown, not "unchanged".
        let mut unknown = Case::clean();
        edit(unknown.stable.as_mut().unwrap(), None);
        assert_eq!(
            unknown.codes(),
            ["bynk.split.trigger_set_unknown"],
            "{kind}"
        );
    }
}

#[test]
fn a_trigger_set_nobody_recorded_is_unknown() {
    let mut case = Case::clean();
    case.stable.as_mut().unwrap().crons = None;
    assert_eq!(case.codes(), ["bynk.split.trigger_set_unknown"]);
    let mut case = Case::clean();
    case.candidate.as_mut().unwrap().crons = None;
    assert_eq!(case.codes(), ["bynk.split.trigger_set_unknown"]);
    // Both sides unrecorded: one refusal that names both.
    case.stable.as_mut().unwrap().crons = None;
    let d = deployment(&[("s", 100)]);
    let found = case.start(AccountState::Newest(&d)).findings;
    assert_eq!(found.refusal_codes(), ["bynk.split.trigger_set_unknown"]);
    assert_eq!(
        found.refusals[0].subject["sides"],
        serde_json::json!(["stable", "candidate"])
    );
}

/// An unchanged cron set warns and does not refuse; no crons, no warning.
#[test]
fn an_unchanged_cron_set_warns_without_refusing() {
    let mut case = Case::clean();
    let crons = Some(vec!["*/5 * * * *".to_string()]);
    case.stable.as_mut().unwrap().crons.clone_from(&crons);
    case.candidate.as_mut().unwrap().crons = crons;
    let d = deployment(&[("s", 100)]);
    let v = case.start(AccountState::Newest(&d));
    assert!(!v.findings.refused(), "{:?}", v.findings.refusals);
    assert_eq!(v.disposition, Disposition::WouldStart);
    assert_eq!(v.findings.warnings.len(), 1);
    assert_eq!(v.findings.warnings[0].code, "bynk.split.cron_both_versions");
    let none = Case::clean().start(AccountState::Newest(&d));
    assert!(none.findings.warnings.is_empty());
}

// ---- the four-way contract check (§6.2) -------------------------------------------------------

fn shape(ret: &str) -> ServiceShape {
    ServiceShape {
        name: "price".into(),
        params: vec![("sku".into(), Shape::Base("Text".into()))],
        ret: Shape::Base(ret.into()),
    }
}

struct Contract {
    provides: BTreeMap<String, String>,
    expects: Expects,
}

/// A version providing / expecting `price` at the shape returning `ret`.
fn contract(ret: &str) -> Contract {
    let hash = shape(ret).hash();
    Contract {
        provides: BTreeMap::from([("price".into(), hash.clone())]),
        expects: BTreeMap::from([(
            "shop.pricing".into(),
            BTreeMap::from([("price".into(), hash)]),
        )]),
    }
}

fn lookup(hash: &str) -> Option<ServiceShape> {
    ["Int", "Bool"]
        .into_iter()
        .map(shape)
        .find(|s| s.hash() == hash)
}

fn version<'a>(label: &'static str, c: &'a Contract) -> Version<'a> {
    Version {
        label,
        provides: &c.provides,
        expects: &c.expects,
        accepts: None,
    }
}

/// Caller and callee, each either one version or two, each version `Int` or `Bool`, so
/// the pairs that meet are the 2x2 of `stable`/`candidate`, in each of the four topologies, and a
/// compatible or a breaking candidate. `Int` against `Bool` is breaking.
#[test]
fn the_four_way_check_passes_its_table_of_eight_cases() {
    let (int, boolean) = (contract("Int"), contract("Bool"));
    let edge = ContractCheck {
        caller: "shop-orders",
        callee: "shop-pricing",
        dependency: "shop.pricing",
    };
    // (callers, callees, breaking pairs expected)
    let compatible_candidate = contract("Int");
    let table: Vec<(&str, Vec<Version<'_>>, Vec<Version<'_>>, usize)> = vec![
        // Neither side splits: the one pair that meets.
        (
            "neither, compatible",
            vec![version("stable", &int)],
            vec![version("stable", &int)],
            0,
        ),
        (
            "neither, breaking",
            vec![version("stable", &int)],
            vec![version("stable", &boolean)],
            1,
        ),
        // Only the callee splits: every caller meets both callee versions.
        (
            "callee splits, compatible",
            vec![version("stable", &int)],
            vec![
                version("stable", &int),
                version("candidate", &compatible_candidate),
            ],
            0,
        ),
        (
            "callee splits, breaking",
            vec![version("stable", &int)],
            vec![version("stable", &int), version("candidate", &boolean)],
            1,
        ),
        // Only the caller splits: the candidate caller may call the stable callee.
        (
            "caller splits, compatible",
            vec![
                version("stable", &int),
                version("candidate", &compatible_candidate),
            ],
            vec![version("stable", &int)],
            0,
        ),
        (
            "caller splits, breaking",
            vec![version("stable", &int), version("candidate", &boolean)],
            vec![version("stable", &int)],
            1,
        ),
        // Both split: all four pairs meet.
        (
            "both split, compatible",
            vec![
                version("stable", &int),
                version("candidate", &compatible_candidate),
            ],
            vec![
                version("stable", &int),
                version("candidate", &compatible_candidate),
            ],
            0,
        ),
        (
            "both split, breaking",
            vec![version("stable", &int), version("candidate", &boolean)],
            vec![version("stable", &int), version("candidate", &boolean)],
            // stable x candidate is breaking; candidate x stable is pinned away (the candidate
            // caller is pinned to the candidate callee); the matched pairs agree.
            1,
        ),
    ];
    assert_eq!(table.len(), 8);
    for (name, callers, callees, breaking) in table {
        let found = check_pair(edge, &callers, &callees, &lookup);
        assert_eq!(
            found.refusals.len(),
            breaking,
            "{name}: {:?}",
            found.refusals
        );
        assert!(
            found
                .refusals
                .iter()
                .all(|e| e.code == "bynk.split.contract_breaking"),
            "{name}"
        );
    }
}

/// `price` returning a `Quote`, with `cents` and, when `note`, an optional `note` besides: the
/// change `bynk` classifies as compatible in both directions.
fn quote_shape(note: bool) -> ServiceShape {
    let field = |name: &str, ty: Shape| bynk_check::contract_compat::Field {
        name: name.into(),
        ty,
        preds: Vec::new(),
        defaulted: false,
        renamed_from: Vec::new(),
    };
    let mut fields = vec![field("cents", Shape::Base("Int".into()))];
    if note {
        fields.push(field(
            "note",
            Shape::Option(Box::new(Shape::Base("Text".into()))),
        ));
    }
    ServiceShape {
        name: "price".into(),
        params: vec![("sku".into(), Shape::Base("Text".into()))],
        ret: Shape::Record {
            name: "Quote".into(),
            fields,
        },
    }
}

fn quote_contract(note: bool) -> Contract {
    let hash = quote_shape(note).hash();
    Contract {
        provides: BTreeMap::from([("price".into(), hash.clone())]),
        expects: BTreeMap::from([(
            "shop.pricing".into(),
            BTreeMap::from([("price".into(), hash)]),
        )]),
    }
}

fn quote_lookup(hash: &str) -> Option<ServiceShape> {
    [false, true]
        .into_iter()
        .map(quote_shape)
        .find(|s| s.hash() == hash)
}

/// #5284, D11(a): a change `check_call` calls compatible still changes the hash, and a callee
/// checks a caller's hash exactly. The candidate callee is built accepting what its stable callers
/// were compiled against, so the pair (stable caller, candidate callee) passes; every other pair
/// that differs is refused (a stable callee cannot learn a hash, and a candidate caller needs the
/// pin of D11-2, #5316). An identical pair is allowed.
#[test]
fn a_compatible_but_changed_contract_is_refused_and_an_identical_one_is_allowed() {
    let (old, new) = (quote_contract(false), quote_contract(true));
    assert_eq!(
        bynk_check::contract_compat::check_call(&quote_shape(false), &quote_shape(true)).verdict,
        bynk_check::contract_compat::Verdict::Compatible,
        "the premise: this change is classified compatible"
    );
    let edge = ContractCheck {
        caller: "shop-orders",
        callee: "shop-pricing",
        dependency: "shop.pricing",
    };
    // (name, callers, callees, refusals expected)
    let table: Vec<(&str, Vec<Version<'_>>, Vec<Version<'_>>, usize)> = vec![
        // Only the callee splits: the stable caller meets the changed candidate callee, which is
        // built accepting the caller's hash (D11(a)).
        (
            "callee splits, changed",
            vec![version("stable", &old)],
            vec![version("stable", &old), version("candidate", &new)],
            0,
        ),
        // Only the caller splits: the candidate caller meets the stable callee, which cannot learn
        // its hash and has no candidate to pin the caller to (`contract_callee_fixed`).
        (
            "caller splits, changed",
            vec![version("stable", &old), version("candidate", &new)],
            vec![version("stable", &old)],
            1,
        ),
        // Both split: of the two cross pairs, the stable caller against the candidate callee
        // passes (D11(a)) and the candidate caller against the stable callee is pinned away
        // (D11(b)); the matched pairs agree.
        (
            "both split, changed",
            vec![version("stable", &old), version("candidate", &new)],
            vec![version("stable", &old), version("candidate", &new)],
            0,
        ),
        // Both split and the candidates change nothing: every pair is identical.
        (
            "both split, unchanged",
            vec![version("stable", &old), version("candidate", &old)],
            vec![version("stable", &old), version("candidate", &old)],
            0,
        ),
    ];
    for (name, callers, callees, refused) in table {
        let found = check_pair(edge, &callers, &callees, &quote_lookup);
        assert_eq!(
            found.refusals.len(),
            refused,
            "{name}: {:?}",
            found.refusals
        );
        assert!(
            found
                .refusals
                .iter()
                .all(|e| e.code == "bynk.split.contract_callee_fixed"),
            "{name}: {:?}",
            found.refusal_codes()
        );
    }
}

/// #5284 review: a callee deployed ahead of a lagging caller with `--accept-compatible-skew` meets
/// its stable caller at a hash pair that differs and works (the callee accepts the older hash).
/// A split that leaves every contract the same must not be refused for it: every pair then has the
/// hashes the account serves today. A split that changes the contract the candidate callee provides
/// is still refused.
#[test]
fn a_lagging_caller_the_callee_accepts_does_not_make_a_split_refused() {
    let (old, new) = (quote_contract(false), quote_contract(true));
    // The stable caller was compiled against the old `Quote`; the stable callee provides the new one
    // and (not visible here) accepts the old.
    let lagging_caller = Contract {
        provides: BTreeMap::new(),
        expects: old.expects.clone(),
    };
    let callee = Contract {
        provides: new.provides.clone(),
        expects: BTreeMap::new(),
    };
    let edge = ContractCheck {
        caller: "shop-orders",
        callee: "shop-pricing",
        dependency: "shop.pricing",
    };
    // Both sides split, no contract changed: the candidates equal the stables.
    let found = check_pair(
        edge,
        &[
            version("stable", &lagging_caller),
            version("candidate", &lagging_caller),
        ],
        &[version("stable", &callee), version("candidate", &callee)],
        &quote_lookup,
    );
    assert!(found.refusals.is_empty(), "{:?}", found.refusals);
    // Only the callee splits, with the same contract.
    let found = check_pair(
        edge,
        &[version("stable", &lagging_caller)],
        &[version("stable", &callee), version("candidate", &callee)],
        &quote_lookup,
    );
    assert!(found.refusals.is_empty(), "{:?}", found.refusals);
    // The candidate callee changes the contract again (a second optional field). The stable caller
    // meets it: the candidate is built accepting the caller's hash (D11(a)).
    let mut third = quote_shape(true);
    if let Shape::Record { fields, .. } = &mut third.ret {
        fields.push(bynk_check::contract_compat::Field {
            name: "memo".into(),
            ty: Shape::Option(Box::new(Shape::Base("Text".into()))),
            preds: Vec::new(),
            defaulted: false,
            renamed_from: Vec::new(),
        });
    }
    let changed_again = Contract {
        provides: BTreeMap::from([("price".into(), third.hash())]),
        expects: BTreeMap::new(),
    };
    let with_third =
        |hash: &str| quote_lookup(hash).or_else(|| (third.hash() == hash).then(|| third.clone()));
    let found = check_pair(
        edge,
        &[version("stable", &lagging_caller)],
        &[
            version("stable", &callee),
            version("candidate", &changed_again),
        ],
        &with_third,
    );
    assert!(found.refusals.is_empty(), "{:?}", found.refusals);
    // A candidate caller that keeps expecting the old hash meets the candidate callee, which
    // accepts it (a stable caller expects it too); the stable pair is pinned away.
    let found = check_pair(
        edge,
        &[
            version("stable", &lagging_caller),
            version("candidate", &lagging_caller),
        ],
        &[
            version("stable", &callee),
            version("candidate", &changed_again),
        ],
        &with_third,
    );
    assert!(found.refusals.is_empty(), "{:?}", found.refusals);
    // A candidate caller built against a contract no stable caller expects, meeting a candidate
    // callee that provides another: the callee does not accept it.
    let found = check_pair(
        edge,
        &[
            version("stable", &lagging_caller),
            version("candidate", &new),
        ],
        &[
            version("stable", &callee),
            version("candidate", &changed_again),
        ],
        &with_third,
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_not_accepted"]);
}

/// D11(a), #5317: a candidate callee already built (its split recorded what it accepts) must accept
/// the hash a stable caller expects. One built before that caller was deployed does not, and is
/// refused as `contract_not_accepted`; one whose split recorded the hash, or whose contract the
/// caller already meets at, passes.
#[test]
fn a_candidate_callee_built_without_a_stable_callers_hash_is_not_accepted() {
    use crate::deploy::ledger::Accepts;
    let (old, new) = (quote_contract(false), quote_contract(true));
    let edge = ContractCheck {
        caller: "shop-orders",
        callee: "shop-pricing",
        dependency: "shop.pricing",
    };
    let old_hash = old.provides["price"].clone();
    let recorded = |hashes: Vec<String>| -> Accepts {
        Accepts::from([(
            "shop.pricing".to_string(),
            BTreeMap::from([("price".to_string(), hashes)]),
        )])
    };
    let built = |accepts: Option<&'static Accepts>| Version {
        label: "candidate",
        provides: &new.provides,
        expects: &new.expects,
        accepts,
    };
    let nothing: &'static Accepts = Box::leak(Box::new(Accepts::new()));
    let names_old: &'static Accepts = Box::leak(Box::new(recorded(vec![old_hash])));
    let stable_callee = version("stable", &old);
    let caller = version("stable", &old);
    // Built before the caller expected `old`: the callee's own stable does provide `old`, but the
    // candidate was built without accepting it.
    let found = check_pair(
        edge,
        std::slice::from_ref(&caller),
        &[stable_callee, built(Some(nothing))],
        &quote_lookup,
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_not_accepted"]);
    // A caller meeting the stable callee at a different pair than the candidate would: the live
    // pair is the same two hashes, so nothing new is asked of the candidate.
    let lagging = Contract {
        provides: BTreeMap::new(),
        expects: old.expects.clone(),
    };
    let stable_new = version("stable", &new);
    let found = check_pair(
        edge,
        &[version("stable", &lagging)],
        &[stable_new, built(Some(nothing))],
        &quote_lookup,
    );
    assert!(found.refusals.is_empty(), "{:?}", found.refusals);
    // The split recorded the hash: accepted. A candidate a run is about to build (`None`) is too.
    for accepts in [Some(names_old), None] {
        let found = check_pair(
            edge,
            &[version("stable", &lagging)],
            &[version("stable", &old), built(accepts)],
            &quote_lookup,
        );
        assert!(
            found.refusals.is_empty(),
            "{accepts:?}: {:?}",
            found.refusals
        );
    }
}

/// A hash that pre-dates the split (it was already in the contracts lock when the candidate was
/// built, from `--accept-compatible-skew` or an earlier split's promoted accepts) is accepted at run
/// time though the split's own record does not name it. The planner hands `check_pair` what the
/// candidate was built to accept (the split's accepts and the lock's), so the pair passes; with
/// the hash absent from both it is refused.
#[test]
fn a_hash_the_lock_already_held_is_accepted_by_a_built_candidate() {
    use crate::deploy::ledger::Accepts;
    let (old, new) = (quote_contract(false), quote_contract(true));
    let edge = ContractCheck {
        caller: "shop-orders",
        callee: "shop-pricing",
        dependency: "shop.pricing",
    };
    // The stable callee already provides `new` and accepts `old` from an earlier promote; a second
    // split's candidate (providing `new` again) adds nothing, yet was built accepting `old`.
    let lagging = Contract {
        provides: BTreeMap::new(),
        expects: old.expects.clone(),
    };
    let built_accepting_old: Accepts = Accepts::from([(
        "shop.pricing".to_string(),
        BTreeMap::from([("price".to_string(), vec![old.provides["price"].clone()])]),
    )]);
    let candidate = Version {
        label: "candidate",
        provides: &new.provides,
        expects: &new.expects,
        accepts: Some(&built_accepting_old),
    };
    // A different live pair would otherwise excuse it: here the caller's `old` meets a stable
    // callee that provides `old`, so only the candidate's accepts decide.
    let found = check_pair(
        edge,
        &[version("stable", &lagging)],
        &[version("stable", &old), candidate],
        &quote_lookup,
    );
    assert!(found.refusals.is_empty(), "{:?}", found.refusals);
    let empty = Accepts::new();
    let candidate = Version {
        accepts: Some(&empty),
        ..candidate
    };
    let found = check_pair(
        edge,
        &[version("stable", &lagging)],
        &[version("stable", &old), candidate],
        &quote_lookup,
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_not_accepted"]);
}

/// The refusal of a candidate caller whose callee is not split says why (the run-time check is
/// exact) and what to do.
#[test]
fn a_changed_contract_refusal_says_why_and_what_to_do() {
    let (old, new) = (quote_contract(false), quote_contract(true));
    let edge = ContractCheck {
        caller: "shop-orders",
        callee: "shop-pricing",
        dependency: "shop.pricing",
    };
    let found = check_pair(
        edge,
        &[version("candidate", &old)],
        &[version("stable", &new)],
        &quote_lookup,
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_callee_fixed"]);
    let message = &found.refusals[0].message;
    assert!(
        message.contains("shop-orders candidate against shop-pricing stable"),
        "{message}"
    );
    assert!(message.contains("`price` differs"), "{message}");
    assert!(message.contains("the callee is not split"), "{message}");
    assert!(message.contains("run time is exact"), "{message}");
    assert!(message.contains("contract mismatch"), "{message}");
    assert!(message.contains("ordinary `bynk deploy`"), "{message}");
    assert!(message.contains("--accept-compatible-skew"), "{message}");
    assert_eq!(found.refusals[0].subject["service"], "price");
}

/// A breaking pair stays `contract_breaking` and one with no shape on record stays
/// `contract_unknown`, beside a compatible-but-changed one.
#[test]
fn breaking_and_unknown_keep_their_codes_beside_a_changed_one() {
    let (old, new, boolean) = (
        quote_contract(false),
        quote_contract(true),
        contract("Bool"),
    );
    let edge = ContractCheck {
        caller: "shop-orders",
        callee: "shop-pricing",
        dependency: "shop.pricing",
    };
    // `Bool` is neither Quote shape: against `old` it is breaking when its shape is on record.
    let both = |hash: &str| quote_lookup(hash).or_else(|| lookup(hash));
    let found = check_pair(
        edge,
        &[version("stable", &old)],
        &[version("candidate", &new), version("stable", &boolean)],
        &both,
    );
    let mut codes = found.refusal_codes();
    codes.sort_unstable();
    // The stable caller meets the candidate callee, which accepts it (D11(a)): only the breaking
    // pair is refused.
    assert_eq!(codes, ["bynk.split.contract_breaking"]);
    let none = |_: &str| None;
    let found = check_pair(
        edge,
        &[version("stable", &old)],
        &[version("candidate", &new)],
        &none,
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_unknown"]);
}

#[test]
fn a_pair_with_no_recorded_shape_is_unknown_and_a_removed_service_is_breaking() {
    let (int, boolean) = (contract("Int"), contract("Bool"));
    let edge = ContractCheck {
        caller: "shop-orders",
        callee: "shop-pricing",
        dependency: "shop.pricing",
    };
    let nothing = |_: &str| None;
    let found = check_pair(
        edge,
        &[version("stable", &int)],
        &[version("candidate", &boolean)],
        &nothing,
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_unknown"]);
    let removed = Contract {
        provides: BTreeMap::new(),
        expects: BTreeMap::new(),
    };
    let found = check_pair(
        edge,
        &[version("stable", &int)],
        &[version("candidate", &removed)],
        &lookup,
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_breaking"]);
}

#[test]
fn a_foreign_caller_is_checked_against_both_callee_versions() {
    let (int, boolean) = (contract("Int"), contract("Bool"));
    let foreign = BTreeMap::from([(
        "Billing".to_string(),
        BTreeMap::from([("price".to_string(), shape("Int").hash())]),
    )]);
    let found = check_foreign(
        "shop-pricing",
        &foreign,
        &[version("stable", &int), version("candidate", &boolean)],
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_unknown"]);
    assert!(found.refusals[0].message.contains("candidate"));
    assert!(
        check_foreign("shop-pricing", &foreign, &[version("stable", &int)])
            .refusals
            .is_empty()
    );
}

/// A pair whose hashes differ but whose shapes are compatible (a response gains a field the caller
/// does not read) is judged by who covers it (#5284, D11): a stable caller against the candidate
/// callee passes (the candidate is built accepting its hash), a candidate caller against the
/// candidate callee is `contract_not_accepted` and one against a stable callee with no candidate
/// to pin it to is `contract_callee_fixed`, since the callee's run-time check is exact.
#[test]
fn a_differing_but_compatible_pair_is_judged_by_who_covers_it() {
    use bynk_check::contract_compat::Field;
    let field = |name: &str, ty: Shape| Field {
        name: name.into(),
        ty,
        preds: vec![],
        defaulted: true,
        renamed_from: vec![],
    };
    let quote = |fields: Vec<Field>| ServiceShape {
        name: "price".into(),
        params: vec![("sku".into(), Shape::Base("Text".into()))],
        ret: Shape::Record {
            name: "Quote".into(),
            fields,
        },
    };
    let narrow = quote(vec![field("amount", Shape::Base("Int".into()))]);
    let wide = quote(vec![
        field("amount", Shape::Base("Int".into())),
        field("note", Shape::Option(Box::new(Shape::Base("Text".into())))),
    ]);
    assert_ne!(narrow.hash(), wide.hash());
    let lookup = |hash: &str| {
        [narrow.clone(), wide.clone()]
            .into_iter()
            .find(|s| s.hash() == hash)
    };
    let caller = Contract {
        provides: BTreeMap::new(),
        expects: BTreeMap::from([(
            "shop.pricing".into(),
            BTreeMap::from([("price".into(), narrow.hash())]),
        )]),
    };
    let callee = Contract {
        provides: BTreeMap::from([("price".into(), wide.hash())]),
        expects: BTreeMap::new(),
    };
    let edge = ContractCheck {
        caller: "shop-orders",
        callee: "shop-pricing",
        dependency: "shop.pricing",
    };
    let found = check_pair(
        edge,
        &[version("stable", &caller)],
        &[version("candidate", &callee)],
        &lookup,
    );
    assert!(found.refusals.is_empty(), "{:?}", found.refusals);
    let found = check_pair(
        edge,
        &[version("candidate", &caller)],
        &[version("candidate", &callee)],
        &lookup,
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_not_accepted"]);
    let found = check_pair(
        edge,
        &[version("candidate", &caller)],
        &[version("stable", &callee)],
        &lookup,
    );
    assert_eq!(found.refusal_codes(), ["bynk.split.contract_callee_fixed"]);
}

// ---- promote (§8.1) ----------------------------------------------------------------------------

fn promote(case: &Case, account: &Deployment, ledger: Option<&SplitRecord>) -> PromoteVerdict {
    let run = Run {
        worker: "shop-orders",
        credentials: case.credentials,
        wrangler_ok: true,
        secret_changes: &[],
        secrets_unreadable: false,
        would_create: &[],
        agent_move_open: false,
        accepted_schema_ahead: &case.accepted,
        applied: &case.applied,
    };
    check_promote(
        &run,
        Sides {
            stable: case.stable.as_ref(),
            candidate: case.candidate.as_ref(),
        },
        AccountState::Newest(account),
        ledger,
    )
}

#[test]
fn promoting_an_open_split_passes_and_anything_else_is_refused() {
    let case = Case::clean();
    let split = recorded(10, Some("b-2"));
    let open = deployment(&[("s", 90), ("c", 10)]);
    let ok = promote(&case, &open, Some(&split));
    assert!(ok.promotes, "{:?}", ok.findings.refusals);
    assert!(ok.findings.refusals.is_empty());
    // No split on either side, or one uploaded but not routed: bynk.split.none.
    let alone = deployment(&[("s", 100)]);
    for ledger in [None, Some(&recorded(0, Some("b-2")))] {
        let v = promote(&case, &alone, ledger);
        assert!(!v.promotes);
        assert_eq!(v.findings.refusal_codes(), ["bynk.split.none"]);
    }
    // A split the ledger does not record, or a version it does not know: the §7.3 refusals.
    assert_eq!(
        promote(&case, &open, None).findings.refusal_codes(),
        ["bynk.split.unrecorded"]
    );
    let other = deployment(&[("s", 90), ("x", 10)]);
    assert_eq!(
        promote(&case, &other, Some(&split))
            .findings
            .refusal_codes(),
        ["bynk.split.ledger_stale"]
    );
    // No credentials: nothing is read.
    let mut blind = Case::clean();
    blind.credentials = false;
    assert_eq!(
        promote(&blind, &open, Some(&split))
            .findings
            .refusal_codes(),
        ["bynk.split.credentials_missing"]
    );
}

/// With the stable leaving, the candidate's migrations are judged against what the account has
/// applied, its resource ids against the stable's, and unreadable facts are refused.
#[test]
fn a_promote_rejudges_migrations_resources_and_facts() {
    let split = recorded(10, Some("b-2"));
    let open = deployment(&[("s", 90), ("c", 10)]);
    let mut case = Case::clean();
    case.candidate
        .as_mut()
        .unwrap()
        .migrations
        .insert("DB".into(), vec!["0001.sql".into(), "0002.sql".into()]);
    let v = promote(&case, &open, Some(&split));
    assert_eq!(
        v.findings.refusal_codes(),
        ["bynk.split.migrations_pending"]
    );
    assert!(!v.promotes);
    case.applied
        .insert("DB".into(), vec!["0001.sql".into(), "0002.sql".into()]);
    assert!(promote(&case, &open, Some(&split)).promotes);
    let mut ids = Case::clean();
    ids.candidate
        .as_mut()
        .unwrap()
        .ids
        .insert("DB".into(), "db-2".into());
    assert_eq!(
        promote(&ids, &open, Some(&split)).findings.refusal_codes(),
        ["bynk.split.resource_changed"]
    );
    let mut none = Case::clean();
    none.stable = None;
    assert_eq!(
        promote(&none, &open, Some(&split)).findings.refusal_codes(),
        ["bynk.split.facts_missing"]
    );
}
