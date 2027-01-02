use super::keys::combine_presence;
use super::messages::wrangler_floor_refusal;
use super::model::{
    analytics_dataset_problem, confirm_address_removals, confirm_deletions,
    confirm_jurisdiction_changes, recreate_refusal,
};
use super::run::secrets_file_passthrough_refusal;
use super::skew::CONTRACT_SKEW;
use super::*;
use crate::deploy::config::tests::project;
use crate::deploy::graph::tests::graph;
use crate::deploy::ledger::tests::{lock_with_deployed, with_kv, with_queue};
use crate::deploy::*;
use bynk_driver::npm_install::PackageManager;

/// Two contexts that list the same `SignedCookie` key binding: a login service that issues
/// the cookie and an API that it guards (#3386).
fn shared_session_key() -> BTreeMap<String, Resources> {
    BTreeMap::from([
        (
            "login".to_string(),
            Resources::default().session_keys(&[("User", "SESSION_KEY")]),
        ),
        (
            "api".to_string(),
            Resources::default().session_keys(&[("User", "SESSION_KEY")]),
        ),
    ])
}

fn decide_sessions(
    resources: &BTreeMap<String, Resources>,
    order: &[&str],
    held: &[(&str, bool)],
    source: &SecretSource,
) -> Result<BTreeMap<(String, String), ForeignKey>, String> {
    let order = names(order);
    let listed: BTreeMap<String, Option<BTreeSet<String>>> = held
        .iter()
        .map(|(w, has)| {
            (
                w.to_string(),
                Some(if *has {
                    BTreeSet::from(["SESSION_KEY".to_string()])
                } else {
                    BTreeSet::new()
                }),
            )
        })
        .collect();
    let lock = lock_with_deployed(&[order[0].as_str(), order[order.len() - 1].as_str()]);
    let opts = DeployOptions {
        environment: "default".to_string(),
        ..DeployOptions::default()
    };
    ManagedKeys {
        order: &order,
        resources,
        listed: &listed,
    }
    .decide(&lock, &opts, source)
}

/// K1 (track §18, #3939; the maintainer's ruling on #4595): under `--force`, a held `ApiKey` pepper
/// is kept and the run says so, while a held signing key is still replaced; a supplied pepper is set.
#[test]
fn k1_force_keeps_a_held_pepper_says_so_and_still_replaces_a_signing_key() {
    let resources = BTreeMap::from([
        (
            "api".to_string(),
            Resources::default().api_key_peppers(&[("Client", "SESSION_KEY")]),
        ),
        (
            "login".to_string(),
            Resources::default().session_keys(&[("User", "OTHER_KEY")]),
        ),
    ]);
    let order = names(&["api", "login"]);
    let held = |b: &str| Some(BTreeSet::from([b.to_string()]));
    let listed = BTreeMap::from([
        ("api".to_string(), held("SESSION_KEY")),
        ("login".to_string(), held("OTHER_KEY")),
    ]);
    let lock = lock_with_deployed(&["api", "login"]);
    let opts = DeployOptions {
        environment: "default".to_string(),
        force: true,
        ..DeployOptions::default()
    };
    let managed = ManagedKeys {
        order: &order,
        resources: &resources,
        listed: &listed,
    };
    let none = SecretSource::of_values(&[]);
    let keys = managed.decide(&lock, &opts, &none).expect("decides");
    let at = |w: &str, b: &str| keys[&(w.to_string(), b.to_string())].clone();
    assert_eq!(
        at("api", "SESSION_KEY"),
        ForeignKey::Keep,
        "a held pepper is kept"
    );
    assert!(
        matches!(
            at("login", "OTHER_KEY"),
            ForeignKey::Set { minted: true, .. }
        ),
        "a held signing key is still replaced under --force"
    );
    let notes = managed.pepper_kept_under_force(&lock, &opts, &none);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("SESSION_KEY")
            && notes[0].contains("Client")
            && notes[0].contains("--force"),
        "{}",
        notes[0]
    );
    // Without `--force` there is nothing to say.
    let calm = DeployOptions {
        force: false,
        ..opts.clone()
    };
    assert!(
        managed
            .pepper_kept_under_force(&lock, &calm, &none)
            .is_empty()
    );
    // A supplied pepper is set, even over a held one, and has no note.
    let supplied =
        SecretSource::of_values(&[("SESSION_KEY", "q6urq6urq6urq6urq6urq6urq6urq6urq6urq6urq6s")]);
    let keys = managed.decide(&lock, &opts, &supplied).expect("decides");
    assert!(matches!(
        &keys[&("api".to_string(), "SESSION_KEY".to_string())],
        ForeignKey::Set { minted: false, .. }
    ));
    assert!(
        managed
            .pepper_kept_under_force(&lock, &opts, &supplied)
            .is_empty()
    );
}

#[test]
fn contexts_sharing_a_session_key_are_set_to_one_minted_value() {
    let keys = decide_sessions(
        &shared_session_key(),
        &["api", "login"],
        &[("api", false), ("login", false)],
        &SecretSource::of_values(&[]),
    )
    .expect("both are new: one key for both");
    let value = |w: &str| match &keys[&(w.to_string(), "SESSION_KEY".to_string())] {
        ForeignKey::Set {
            value,
            minted: true,
        } => value.clone(),
        other @ (ForeignKey::Keep | ForeignKey::Set { .. }) => {
            panic!("expected a minted key, got {other:?}")
        }
    };
    assert_eq!(value("api"), value("login"));
}

#[test]
fn a_session_key_one_sibling_holds_and_another_lacks_is_refused() {
    let err = decide_sessions(
        &shared_session_key(),
        &["api", "login"],
        &[("api", true), ("login", false)],
        &SecretSource::of_values(&[]),
    )
    .expect_err("different keys would break every cookie");
    assert!(
        err.contains("SESSION_KEY") && err.contains("api, login"),
        "{err}"
    );
}

#[test]
fn a_run_reaching_only_one_sharing_context_does_not_mint() {
    let err = decide_sessions(
        &shared_session_key(),
        &["login"],
        &[("login", false)],
        &SecretSource::of_values(&[]),
    )
    .expect_err("the sibling's key would differ");
    assert!(err.contains("not all of them are in this run"), "{err}");
}

#[test]
fn a_supplied_session_key_is_set_on_every_sharing_context() {
    let key = "Ynluay10ZXN0LXNlc3Npb24ta2V5LTAxMjM0NTY3ODk";
    let keys = decide_sessions(
        &shared_session_key(),
        &["login"],
        &[("login", false)],
        &SecretSource::of_values(&[("SESSION_KEY", key)]),
    )
    .expect("a supplied value is the same everywhere");
    assert_eq!(
        keys[&("login".to_string(), "SESSION_KEY".to_string())],
        ForeignKey::Set {
            value: key.to_string(),
            minted: false
        }
    );
}

/// #3477: the plan names each container's image source and instance type,
/// says whose it is to reconcile, shows a changed adoption, and states no
/// price.
#[test]
fn the_plan_names_a_containers_image_instance_and_owner() {
    use crate::deploy::containers::tests_support::decl;
    let order = names(&["shop"]);
    let image = "registry.cloudflare.com/abc123/renderer@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let mut declared = project(vec![(
        "shop",
        Resources {
            containers: vec![
                decl("Renderer", Some("standard-1"), None),
                decl("Thumbs", None, Some(image)),
            ],
            ..Resources::default()
        },
    )]);
    let text = plan_report(
        &plan_of(&order, &declared, &DeployLock::default()),
        DeployFormat::Short,
    );
    assert!(
        text.contains("container __Container_Renderer (image: build from containers/render; instance standard-1; reconciled by Cloudflare)\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "container __Container_Thumbs (image: adopted {image}; instance lite; reconciled by Cloudflare)\n"
        )),
        "{text}"
    );
    // A recorded adoption that is dropped shows beside the new line.
    let mut recorded = DeployLock::default();
    recorded.record::<ContainerImage>("default", "shop", "Renderer", image.to_string());
    declared.get_mut("shop").unwrap().containers[0].adopt = None;
    let again = plan_report(&plan_of(&order, &declared, &recorded), DeployFormat::Short);
    assert!(
        again.contains(&format!(
            "image: build from containers/render, was adopted {image};"
        )),
        "{again}"
    );
    // The JSON plan carries the same facts, and no rate or allowance.
    let json = plan_report(&plan_of(&order, &declared, &recorded), DeployFormat::Json);
    assert!(json.contains("\"containers\""), "{json}");
    assert!(json.contains("\"reconciled_by\": \"Cloudflare\""), "{json}");
    assert!(
        !text.contains('$') && !text.to_lowercase().contains("billed"),
        "{text}"
    );
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// `derive_plan` with no secret input and no `--force` — the shape every
/// test that predates slice 3 wants, so those tests keep saying what they
/// are about rather than restating two arguments they do not exercise.
pub(crate) fn plan_of<'a>(
    order: &'a [String],
    resources: &'a BTreeMap<String, Resources>,
    lock: &DeployLock,
) -> Plan<'a> {
    derive_plan(
        order,
        resources,
        lock,
        &SecretSource::default(),
        false,
        "default",
    )
}

// ---- #3479: Vectorize indexes ----

#[test]
fn the_plan_names_each_index_its_shape_and_its_orphans() {
    let order = names(&["shop"]);
    let declared = project(vec![(
        "shop",
        Resources::default().vectorize_indexes(&[(
            "VECTORIZE_DOCS",
            "shop-docs",
            768,
            "cosine",
            &["category:string"],
        )]),
    )]);
    let mut lock = DeployLock::default();
    lock.record::<Vectorize>(
        "default",
        "shop",
        "VECTORIZE_OLD",
        VectorizeRecord::of("shop-old", false),
    );
    let fresh = plan_report(&plan_of(&order, &declared, &lock), DeployFormat::Short);
    assert!(
        fresh.contains("vectorize create shop-docs (VECTORIZE_DOCS, 768, cosine; metadata indexes category:string)\n"),
        "{fresh}"
    );
    assert!(
        fresh.contains("orphan vectorize shop VECTORIZE_OLD (shop-old; deleted by --prune)\n"),
        "{fresh}"
    );
    lock.record::<Vectorize>(
        "default",
        "shop",
        "VECTORIZE_DOCS",
        VectorizeRecord::of("shop-docs", false),
    );
    let again = plan_report(&plan_of(&order, &declared, &lock), DeployFormat::Short);
    assert!(
        again.contains("vectorize reuse shop-docs (VECTORIZE_DOCS, 768, cosine; metadata indexes category:string)\n"),
        "{again}"
    );
    // An adopted index is named as it is on the account, and planned as an
    // `adopt` until the ledger records it.
    let mut adopted = project(vec![(
        "shop",
        Resources::default().vectorize_indexes(&[(
            "VECTORIZE_DOCS",
            "shop-docs",
            768,
            "cosine",
            &["category:string"],
        )]),
    )]);
    adopted.get_mut("shop").unwrap().vectorize_indexes[0].adopt = Some("docs-prod".into());
    let adopt = plan_report(
        &plan_of(&order, &adopted, &DeployLock::default()),
        DeployFormat::Short,
    );
    assert!(
        adopt.contains("vectorize adopt docs-prod (VECTORIZE_DOCS, 768, cosine"),
        "{adopt}"
    );
    // Once recorded, an adopted index is still planned as `adopt`.
    let mut recorded = DeployLock::default();
    recorded.record::<Vectorize>(
        "default",
        "shop",
        "VECTORIZE_DOCS",
        VectorizeRecord::of("docs-prod", true),
    );
    let again = plan_report(&plan_of(&order, &adopted, &recorded), DeployFormat::Short);
    assert!(
        again.contains("vectorize adopt docs-prod (VECTORIZE_DOCS, 768, cosine"),
        "{again}"
    );
    // A staging deploy names the qualified index.
    let staging = derive_plan(
        &order,
        &declared,
        &DeployLock::default(),
        &SecretSource::default(),
        false,
        "staging",
    );
    assert_eq!(staging.contexts[0].vectorize[0].index, "shop-docs-staging");
}

// ---- #3494: the plan checked against the account ----

/// An account holding `names` of each kind (R2 within the jurisdiction
/// given), counting what it was asked for.
struct Account {
    names: Vec<(KindId, Option<&'static str>, &'static str)>,
    asked: std::cell::RefCell<Vec<super::super::on_account::Listing>>,
    /// The kinds whose listing fails.
    failing: Vec<KindId>,
}

impl super::super::on_account::Listings for Account {
    fn names(
        &self,
        kind: KindId,
        jurisdiction: Option<&str>,
    ) -> Result<BTreeSet<String>, crate::cloudflare::CloudflareError> {
        self.asked
            .borrow_mut()
            .push((kind, jurisdiction.map(str::to_string)));
        if self.failing.contains(&kind) {
            return Err("Cloudflare answered 403".into());
        }
        Ok(self
            .names
            .iter()
            .filter(|(k, j, _)| *k == kind && *j == jurisdiction)
            .map(|(_, _, n)| n.to_string())
            .collect())
    }
}

fn checked<'a>(plan: Plan<'a>, account: &Account) -> Plan<'a> {
    let on = super::super::on_account::OnAccount::read(&plan.account_listings(), account);
    plan.checked_against(&on)
}

fn every_kind() -> BTreeMap<String, Resources> {
    project(vec![(
        "shop",
        Resources::default()
            .needs_kv()
            .r2_buckets(&[
                ("R2_FILES", "shop-files", None),
                ("R2_ARCHIVE", "shop-archive", Some("eu")),
            ])
            .d1_databases(&[("D1_ORDERS", "shop-orders")])
            .consumes(&["intake"])
            .produces(&["outbound"])
            .vectorize_indexes(&[("VECTORIZE_DOCS", "shop-docs", 768, "cosine", &[])]),
    )])
}

/// #3494: a resource the ledger does not record but the account already
/// holds by name is `reuse`, as the deploy will use it, for every kind
/// whose name the plan derives; KV, whose second namespace of a title
/// Cloudflare refuses, is named in a note instead.
#[test]
fn a_resource_already_on_the_account_is_planned_as_reuse() {
    let order = names(&["shop"]);
    let declared = every_kind();
    let account = Account {
        names: vec![
            (KindId::Kv, None, "shop"),
            (KindId::R2, None, "shop-files"),
            // The same name in the default jurisdiction is another bucket.
            (KindId::R2, None, "shop-archive"),
            (KindId::D1, None, "shop-orders"),
            (KindId::Queue, None, "intake"),
            (KindId::Queue, None, "outbound"),
            (KindId::Vectorize, None, "shop-docs"),
        ],
        asked: Default::default(),
        failing: Vec::new(),
    };
    let plan = checked(plan_of(&order, &declared, &DeployLock::default()), &account);
    let text = plan_report(&plan, DeployFormat::Short);
    for line in [
        "r2 reuse shop-files (R2_FILES)\n",
        "r2 create shop-archive (R2_ARCHIVE) in jurisdiction eu\n",
        "d1 reuse shop-orders (D1_ORDERS)\n",
        "queue reuse intake\n",
        "queue reuse outbound\n",
        "vectorize reuse shop-docs (VECTORIZE_DOCS, 768, cosine)\n",
        "kv create shop\n",
    ] {
        assert!(text.contains(line), "missing {line:?} in:\n{text}");
    }
    let notes = plan.account_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("`shop`") && notes[0].contains("already on the account"),
        "{}",
        notes[0]
    );
    // A queue only sent to, not on the account, is now known to be created.
    let empty = Account {
        names: Vec::new(),
        asked: Default::default(),
        failing: Vec::new(),
    };
    let plan = checked(plan_of(&order, &declared, &DeployLock::default()), &empty);
    let text = plan_report(&plan, DeployFormat::Short);
    assert!(text.contains("queue create outbound\n"), "{text}");
    assert!(plan.account_notes().is_empty());
}

/// #3494 review: a listing that fails leaves its kind as the ledger says it:
/// a queue only sent to stays `create or reuse`, never a confident `create`.
#[test]
fn a_failed_listing_leaves_its_kind_as_the_ledger_says() {
    let order = names(&["shop"]);
    let declared = every_kind();
    let account = Account {
        names: Vec::new(),
        asked: Default::default(),
        failing: vec![KindId::Queue],
    };
    let plan = checked(plan_of(&order, &declared, &DeployLock::default()), &account);
    let text = plan_report(&plan, DeployFormat::Short);
    assert!(text.contains("queue create or reuse outbound\n"), "{text}");
    assert!(text.contains("queue create intake\n"), "{text}");
    assert_eq!(plan.account_notes().len(), 1, "{:?}", plan.account_notes());
    assert!(plan.account_notes()[0].contains("queues"));
}

/// #3494: a plan with nothing to create asks the account nothing.
#[test]
fn a_plan_the_ledger_covers_asks_the_account_nothing() {
    let order = names(&["shop"]);
    let declared = project(vec![(
        "shop",
        Resources::default().vectorize_indexes(&[(
            "VECTORIZE_DOCS",
            "shop-docs",
            768,
            "cosine",
            &[],
        )]),
    )]);
    let mut lock = DeployLock::default();
    lock.record::<Vectorize>(
        "default",
        "shop",
        "VECTORIZE_DOCS",
        VectorizeRecord::of("shop-docs", false),
    );
    let account = Account {
        names: Vec::new(),
        asked: Default::default(),
        failing: Vec::new(),
    };
    let plan = checked(plan_of(&order, &declared, &lock), &account);
    assert!(account.asked.borrow().is_empty());
    assert!(plan_report(&plan, DeployFormat::Short).contains("vectorize reuse shop-docs"));
}

// ---- P5 (#2323): R2 buckets ----

// ---- P3 (#2342): rate limiters ----

#[test]
fn the_plan_allocates_each_rate_limiter_then_reuses_its_id() {
    let declared = project(vec![(
        "shop",
        Resources::default().ratelimits(&["RATELIMIT_LOGIN"]),
    )]);
    let order = names(&["shop"]);
    let fresh = plan_of(&order, &declared, &DeployLock::default());
    let report = plan_report(&fresh, DeployFormat::Short);
    assert!(
        report.contains("ratelimit allocate RATELIMIT_LOGIN\n"),
        "{report}"
    );
    assert_eq!(
        RateLimit::unrecordable_in_ci(&ProjectCx {
            ledger: LedgerView::of(&DeployLock::default(), "default"),
            resources: &declared,
            order: &order,
        })
        .as_deref(),
        Some(
            "bynk: error: the rate limiter `RATELIMIT_LOGIN` of `shop` is unrecorded; deploy locally first and commit bynk.deploy.lock"
        ),
        "what CI refuses to allocate"
    );
    let mut lock = DeployLock::default();
    allocate_in(&mut lock, "default", "shop", "RATELIMIT_LOGIN");
    let again = plan_of(&order, &declared, &lock);
    let report = plan_report(&again, DeployFormat::Short);
    let id = crate::deploy::ledger::ratelimit_seed("default", "shop", "RATELIMIT_LOGIN");
    assert!(
        report.contains(&format!(
            "ratelimit reuse RATELIMIT_LOGIN (namespace {id})\n"
        )),
        "{report}"
    );
    assert_eq!(
        RateLimit::unrecordable_in_ci(&ProjectCx {
            ledger: LedgerView::of(&lock, "default"),
            resources: &declared,
            order: &order,
        }),
        None
    );
}

fn shop_with_buckets() -> BTreeMap<String, Resources> {
    project(vec![(
        "shop",
        Resources::default().r2_buckets(&[
            ("R2_ARCHIVES", "shop-archives", None),
            ("R2_INDEXES", "shop-indexes", Some("eu")),
        ]),
    )])
}

#[test]
fn the_plan_creates_each_bucket_then_reuses_it() {
    let declared = shop_with_buckets();
    let order = names(&["shop"]);
    let fresh = plan_of(&order, &declared, &DeployLock::default());
    let r2: Vec<(&str, &str, &str)> = fresh.contexts[0]
        .r2
        .iter()
        .map(|b| (b.binding, b.action, b.bucket.as_str()))
        .collect();
    assert_eq!(
        r2,
        [
            ("R2_ARCHIVES", "create", "shop-archives"),
            ("R2_INDEXES", "create", "shop-indexes")
        ]
    );
    let mut lock = DeployLock::default();
    lock.record::<R2>(
        "default",
        "shop",
        "R2_ARCHIVES",
        R2Bucket::of("shop-archives", None),
    );
    lock.record::<R2>(
        "default",
        "shop",
        "R2_INDEXES",
        R2Bucket::of("shop-indexes", Some("eu")),
    );
    let again = plan_of(&order, &declared, &lock);
    assert!(again.contexts[0].r2.iter().all(|b| b.action == "reuse"));
}

#[test]
fn a_named_environment_plans_its_own_qualified_buckets() {
    let declared = shop_with_buckets();
    let order = names(&["shop"]);
    let plan = derive_plan(
        &order,
        &declared,
        &DeployLock::default(),
        &SecretSource::default(),
        false,
        "staging",
    );
    assert_eq!(plan.contexts[0].r2[0].bucket, "shop-archives-staging");
    let report = plan_report(&plan, DeployFormat::Short);
    assert!(
        report.contains("r2 create shop-archives-staging (R2_ARCHIVES)\n"),
        "{report}"
    );
    assert!(
        report.contains("r2 create shop-indexes-staging (R2_INDEXES) in jurisdiction eu\n"),
        "{report}"
    );
}

/// #3877: `bynk deploy --env staging` plans the dead-letter queue under its qualified name, as
/// `create or reuse` (it is recorded only when Bynk makes it), beside the consumer's own queue.
#[test]
fn a_named_environment_plans_a_qualified_dead_letter_queue() {
    let declared = project(vec![(
        "shop",
        Resources::default()
            .consumes(&["outbound-email"])
            .produces(&["outbound-email-dlq"]),
    )]);
    let order = names(&["shop"]);
    let plan = derive_plan(
        &order,
        &declared,
        &DeployLock::default(),
        &SecretSource::default(),
        false,
        "staging",
    );
    let report = plan_report(&plan, DeployFormat::Short);
    assert!(
        report.contains("queue create outbound-email-staging\n"),
        "{report}"
    );
    assert!(
        report.contains("queue create or reuse outbound-email-dlq-staging\n"),
        "{report}"
    );
}

#[test]
fn a_changed_jurisdiction_is_a_recreate_that_says_the_old_bucket_stays() {
    let declared = shop_with_buckets();
    let mut lock = DeployLock::default();
    lock.record::<R2>(
        "default",
        "shop",
        "R2_ARCHIVES",
        R2Bucket::of("shop-archives", None),
    );
    lock.record::<R2>(
        "default",
        "shop",
        "R2_INDEXES",
        R2Bucket::of("shop-indexes", Some("fedramp")),
    );
    let order = names(&["shop"]);
    let plan = plan_of(&order, &declared, &lock);
    assert_eq!(plan.contexts[0].r2[0].action, "reuse");
    assert_eq!(plan.contexts[0].r2[1].action, "recreate");
    let report = plan_report(&plan, DeployFormat::Short);
    assert!(
        report.contains("r2 recreate shop-indexes (R2_INDEXES) in jurisdiction eu — the old bucket and its objects stay where they are"),
        "{report}"
    );
}

// ---- P4a (#2602): D1 databases ----

#[test]
fn the_plan_creates_each_database_then_reuses_it_and_reports_an_orphan() {
    let declared = project(vec![(
        "shop",
        Resources::default().d1_databases(&[("D1_ORDERS", "shop-orders")]),
    )]);
    let order = names(&["shop"]);
    let fresh = plan_of(&order, &declared, &DeployLock::default());
    let report = plan_report(&fresh, DeployFormat::Short);
    assert!(
        report.contains("d1 create shop-orders (D1_ORDERS)\n"),
        "{report}"
    );
    let mut lock = DeployLock::default();
    lock.record::<D1>(
        "default",
        "shop",
        "D1_ORDERS",
        D1Record::of("shop-orders", "id-1", None),
    );
    lock.record::<D1>(
        "default",
        "shop",
        "D1_GONE",
        D1Record::of("shop-gone", "id-2", None),
    );
    let again = plan_of(&order, &declared, &lock);
    assert_eq!(again.contexts[0].d1[0].action, "reuse");
    let report = plan_report(&again, DeployFormat::Short);
    assert!(
        report.contains("d1 reuse shop-orders (D1_ORDERS)\n")
            && report.contains("orphan d1 shop D1_GONE (shop-gone; not deleted)\n"),
        "{report}"
    );
}

#[test]
fn the_plan_says_which_databases_have_migrations_to_apply() {
    // P4b (#2608): offline, so the files, not which of them are pending.
    let mut resources = Resources::default()
        .d1_databases(&[("D1_ORDERS", "shop-orders"), ("D1_PLAIN", "shop-plain")]);
    resources.d1_databases[0].migrations = vec!["0001_create.sql".into(), "0002_more.sql".into()];
    let declared = project(vec![("shop", resources)]);
    let order = names(&["shop"]);
    let plan = plan_of(&order, &declared, &DeployLock::default());
    let report = plan_report(&plan, DeployFormat::Short);
    assert!(
        report.contains(
            "d1 create shop-orders (D1_ORDERS)\nd1 migrate shop-orders (2 files; pending ones applied before the push)\n"
        ) && !report.contains("d1 migrate shop-plain"),
        "{report}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["d1"][0]["migrations"],
        serde_json::json!(["0001_create.sql", "0002_more.sql"])
    );
    assert!(json["contexts"][0]["d1"][1].get("migrations").is_none());
}

#[test]
fn two_instances_that_would_share_a_database_are_refused() {
    // In one build: `shop.cart`'s `Orders` and `shop`'s `CartOrders`.
    let colliding = project(vec![
        (
            "shop-cart",
            Resources::default().d1_databases(&[("D1_ORDERS", "shop-cart-orders")]),
        ),
        (
            "shop",
            Resources::default().d1_databases(&[("D1_CART_ORDERS", "shop-cart-orders")]),
        ),
    ]);
    let message = d1_database_problem(
        &colliding,
        LedgerView::of(&DeployLock::default(), "default"),
    )
    .unwrap();
    assert!(message.contains("`shop-cart-orders`"), "{message}");
    // Across environments: `OrdersStaging` by default is `Orders` under
    // `--env staging`, which the ledger holds.
    let suffixed = project(vec![(
        "shop",
        Resources::default().d1_databases(&[("D1_ORDERS_STAGING", "shop-orders-staging")]),
    )]);
    let mut lock = DeployLock::default();
    lock.record::<D1>(
        "staging",
        "shop",
        "D1_ORDERS",
        D1Record::of("shop-orders-staging", "id-1", None),
    );
    let message = d1_database_problem(&suffixed, LedgerView::of(&lock, "default")).unwrap();
    assert!(message.contains("environment `staging`"), "{message}");
    // The database's own record is no clash.
    let own = project(vec![(
        "shop",
        Resources::default().d1_databases(&[("D1_ORDERS", "shop-orders")]),
    )]);
    assert_eq!(
        d1_database_problem(&own, LedgerView::of(&lock, "staging")),
        None
    );
}

#[test]
fn a_changed_jurisdiction_on_a_provisioned_database_is_refused_not_recreated() {
    // #3820 (Decision B): a database's jurisdiction is fixed when it is made.
    let mut declared = Resources::default().d1_databases(&[("D1_ORDERS", "shop-orders")]);
    declared.d1_databases[0].jurisdiction = Some("eu".into());
    let project = project(vec![("shop", declared)]);
    let mut lock = DeployLock::default();
    lock.record::<D1>(
        "default",
        "shop",
        "D1_ORDERS",
        D1Record::of("shop-orders", "id-1", None),
    );
    let message = d1_database_problem(&project, LedgerView::of(&lock, "default")).unwrap();
    assert!(message.contains("no jurisdiction"), "{message}");
    assert!(message.contains("jurisdiction `eu`"), "{message}");
    assert!(message.contains("will not recreate"), "{message}");
    // A record written before `@jurisdiction` existed has no such field and reads as none, so
    // adding `eu` to that database is refused too.
    let old: D1Record = toml::from_str("name = \"shop-orders\"\nid = \"id-1\"\n").unwrap();
    assert_eq!(old.jurisdiction, None);
    let mut older = DeployLock::default();
    older.record::<D1>("default", "shop", "D1_ORDERS", old);
    assert!(d1_database_problem(&project, LedgerView::of(&older, "default")).is_some());
    // The same jurisdiction, and a database not yet provisioned, are fine.
    lock.record::<D1>(
        "default",
        "shop",
        "D1_ORDERS",
        D1Record::of("shop-orders", "id-1", Some("eu")),
    );
    assert_eq!(
        d1_database_problem(&project, LedgerView::of(&lock, "default")),
        None
    );
    assert_eq!(
        d1_database_problem(&project, LedgerView::of(&DeployLock::default(), "default")),
        None
    );
}

#[test]
fn a_recreate_without_yes_is_refused_and_with_yes_is_not() {
    let declared = shop_with_buckets();
    let mut lock = DeployLock::default();
    lock.record::<R2>(
        "default",
        "shop",
        "R2_ARCHIVES",
        R2Bucket::of("shop-archives", None),
    );
    lock.record::<R2>(
        "default",
        "shop",
        "R2_INDEXES",
        R2Bucket::of("shop-indexes", Some("fedramp")),
    );
    let order = names(&["shop"]);
    let plan = plan_of(&order, &declared, &lock);
    assert!(recreate_refusal(&plan, false).is_some());
    assert!(recreate_refusal(&plan, true).is_none());
    // Nothing to recreate, nothing to refuse.
    let fresh = plan_of(&order, &declared, &DeployLock::default());
    assert!(recreate_refusal(&fresh, false).is_none());
}

#[test]
fn a_bucket_a_changed_jurisdiction_left_behind_is_reported_as_an_orphan() {
    let declared = shop_with_buckets();
    let mut lock = DeployLock::default();
    lock.record::<R2>(
        "default",
        "shop",
        "R2_INDEXES",
        R2Bucket::of("shop-indexes", Some("fedramp")),
    );
    lock.record::<R2>(
        "default",
        "shop",
        "R2_INDEXES",
        R2Bucket::of("shop-indexes", Some("eu")),
    );
    let order = names(&["shop"]);
    let report = plan_report(&plan_of(&order, &declared, &lock), DeployFormat::Short);
    assert!(
        report.contains(
            "orphan r2 shop R2_INDEXES (shop-indexes, jurisdiction fedramp; not deleted)\n"
        ),
        "{report}"
    );
}

#[test]
fn an_orphaned_bucket_is_shown_with_its_name_and_kept() {
    let declared = project(vec![("shop", Resources::default())]);
    let mut lock = DeployLock::default();
    lock.record::<R2>("default", "shop", "R2_OLD", R2Bucket::of("shop-old", None));
    let order = names(&["shop"]);
    let plan = plan_of(&order, &declared, &lock);
    let report = plan_report(&plan, DeployFormat::Short);
    assert!(
        report.contains("orphan r2 shop R2_OLD (shop-old; not deleted)\n"),
        "{report}"
    );
    assert!(!plan.orphans.has_prunable());
}

#[test]
fn a_queue_name_that_overflows_once_qualified_is_refused_by_the_plan() {
    // #3877: a consumer's, producer's or dead-letter queue's name gains `-<environment>`.
    let edge = "a".repeat(55);
    let resources = project(vec![(
        "shop",
        Resources::default()
            .consumes(&["jobs"])
            .produces(&[edge.as_str()]),
    )]);
    assert!(queue_name_problem(&resources, "default").is_none());
    assert!(
        queue_name_problem(&resources, "staging").is_none(),
        "55 + `-staging` is exactly 63"
    );
    let longer = "a".repeat(56);
    let resources = project(vec![(
        "shop",
        Resources::default().produces(&[longer.as_str()]),
    )]);
    let message = queue_name_problem(&resources, "staging").expect("56 + `-staging` is 64");
    assert!(message.contains("environment `staging`"), "{message}");
    assert!(message.contains("64 characters"), "{message}");
    assert!(queue_name_problem(&resources, "default").is_none());
}

#[test]
fn a_derived_name_r2_would_refuse_is_an_error_naming_the_instance() {
    let lock = DeployLock::default();
    let long = project(vec![(
        "a-very-long-context-name-that-goes-on-and-on",
        Resources::default().r2_buckets(&[(
            "R2_SOME_RATHER_LONG_CAPABILITY_NAME",
            "a-very-long-context-name-that-goes-on-and-on-some-rather-long-capability-name",
            None,
        )]),
    )]);
    let message = r2_bucket_problem(&long, LedgerView::of(&lock, "default")).expect("too long");
    assert!(
        message.contains("`R2_SOME_RATHER_LONG_CAPABILITY_NAME`"),
        "{message}"
    );
    assert!(message.contains("3 to 63 characters"), "{message}");
    // The environment suffix counts toward the limit.
    let edge = project(vec![(
        "shop",
        Resources::default().r2_buckets(&[("R2_X", &"a".repeat(60), None)]),
    )]);
    assert!(r2_bucket_problem(&edge, LedgerView::of(&lock, "default")).is_none());
    assert!(r2_bucket_problem(&edge, LedgerView::of(&lock, "production")).is_some());
    let underscore = project(vec![(
        "shop_front",
        Resources::default().r2_buckets(&[("R2_X", "shop_front-x", None)]),
    )]);
    assert!(
        r2_bucket_problem(&underscore, LedgerView::of(&lock, "default"))
            .unwrap()
            .contains("lowercase letters, digits and hyphens")
    );
}

#[test]
fn two_instances_that_would_share_a_dataset_are_refused() {
    // P3b (#2582): `shop.cart`'s `Signups` and `shop`'s `CartSignups`.
    let colliding = project(vec![
        (
            "shop-cart",
            Resources::default().analytics(&[("ANALYTICS_SIGNUPS", "shop_cart_signups")]),
        ),
        (
            "shop",
            Resources::default().analytics(&[("ANALYTICS_CART_SIGNUPS", "shop_cart_signups")]),
        ),
    ]);
    let message = analytics_dataset_problem(&colliding, &DeployLock::default(), "default")
        .expect("a collision");
    assert!(message.contains("`shop_cart_signups`"), "{message}");
    // `SignupsStaging` by default meets `Signups` under `--env staging`,
    // once the ledger knows the project deploys to `staging`.
    let with_queue_in = |environment: &str| {
        let mut lock = DeployLock::default();
        QueueTable::created(
            lock.environments
                .entry(String::from(environment))
                .or_default(),
            "jobs",
        );
        lock
    };
    let suffixed = project(vec![(
        "shop",
        Resources::default().analytics(&[
            ("ANALYTICS_SIGNUPS", "shop_signups"),
            ("ANALYTICS_SIGNUPS_STAGING", "shop_signups_staging"),
        ]),
    )]);
    assert_eq!(
        analytics_dataset_problem(&suffixed, &DeployLock::default(), "default"),
        None
    );
    let message = analytics_dataset_problem(&suffixed, &with_queue_in("staging"), "default")
        .expect("a collision across environments");
    assert!(message.contains("`shop_signups_staging`"), "{message}");
    // Distinct names, in any environment, are fine.
    let distinct = project(vec![(
        "shop",
        Resources::default().analytics(&[("ANALYTICS_SIGNUPS", "shop_signups")]),
    )]);
    assert_eq!(
        analytics_dataset_problem(&distinct, &with_queue_in("staging"), "default"),
        None
    );
}

#[test]
fn two_instances_that_would_share_a_bucket_name_are_refused() {
    let colliding = project(vec![
        (
            "shop-cart",
            Resources::default().r2_buckets(&[("R2_A", "shop-cart-a", None)]),
        ),
        (
            "shop",
            Resources::default().r2_buckets(&[("R2_CART_A", "shop-cart-a", None)]),
        ),
    ]);
    let message = r2_bucket_problem(
        &colliding,
        LedgerView::of(&DeployLock::default(), "default"),
    )
    .expect("a collision");
    assert!(message.contains("`shop-cart-a`"), "{message}");
    // Another environment's bucket holding the name is the same clash.
    let mut lock = DeployLock::default();
    lock.record::<R2>(
        "production",
        "shop",
        "R2_OTHER",
        R2Bucket::of("shop-archives-staging", None),
    );
    let staging = project(vec![(
        "shop",
        Resources::default().r2_buckets(&[("R2_ARCHIVES", "shop-archives", None)]),
    )]);
    assert!(r2_bucket_problem(&staging, LedgerView::of(&lock, "staging")).is_some());
    assert!(r2_bucket_problem(&staging, LedgerView::of(&lock, "default")).is_none());
}

// ---- #3301: Secrets Store secrets are linked, never created ----

#[test]
fn a_stored_secret_is_a_linked_plan_line_with_no_action() {
    let resources = project(vec![(
        "shop-billing",
        Resources::default().stored_secrets(&[("SECRET_STRIPE_KEY", "payments", "stripe-live")]),
    )]);
    let order = names(&["shop-billing"]);
    let plan = plan_of(&order, &resources, &DeployLock::default());
    assert_eq!(
        plan_report(&plan, DeployFormat::Short),
        "stored secret SECRET_STRIPE_KEY stripe-live in store payments (linked; not created)\ndeploy shop-billing\n"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["stored_secrets"],
        serde_json::json!([{
            "binding": "SECRET_STRIPE_KEY",
            "store": "payments",
            "secret": "stripe-live"
        }])
    );
    // A project without one has no such key, so the machine surface of
    // every existing project is unchanged.
    let plain = project(vec![("shop-billing", Resources::default())]);
    let plan = plan_of(&order, &plain, &DeployLock::default());
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert!(json["contexts"][0].get("stored_secrets").is_none());
}

// ---- #3513 A: mTLS certificates are linked, never uploaded ----

#[test]
fn an_mtls_certificate_is_a_linked_plan_line_with_no_action() {
    let resources = project(vec![(
        "shop-backend",
        Resources::default().mtls_certificates(&[("MTLS_BACKEND", "acme-client")]),
    )]);
    let order = names(&["shop-backend"]);
    let plan = plan_of(&order, &resources, &DeployLock::default());
    assert_eq!(
        plan_report(&plan, DeployFormat::Short),
        "will link mtls-certificate acme-client (MTLS_BACKEND; not created; not checked in a dry run)\ndeploy shop-backend\n"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["mtls_certificates"],
        serde_json::json!([{
            "binding": "MTLS_BACKEND",
            "certificate": "acme-client"
        }])
    );
    // A project without one has no such key, so its machine surface is unchanged.
    let plain = project(vec![("shop-backend", Resources::default())]);
    let plan = plan_of(&order, &plain, &DeployLock::default());
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert!(json["contexts"][0].get("mtls_certificates").is_none());
}

// ---- #3480: AI Search instances are linked, never created ----

#[test]
fn an_ai_search_instance_is_a_linked_plan_line_with_no_action() {
    let resources = project(vec![(
        "shop-ask",
        Resources::default().ai_search(&[("AI_SEARCH_KB", "support-docs")]),
    )]);
    let order = names(&["shop-ask"]);
    let plan = plan_of(&order, &resources, &DeployLock::default());
    assert_eq!(
        plan_report(&plan, DeployFormat::Short),
        "will link ai-search support-docs (AI_SEARCH_KB; not created; not checked in a dry run)\ndeploy shop-ask\n"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["ai_search"],
        serde_json::json!([{
            "binding": "AI_SEARCH_KB",
            "instance": "support-docs"
        }])
    );
    // A project without one has no such key, so the machine surface of
    // every existing project is unchanged.
    let plain = project(vec![("shop-ask", Resources::default())]);
    let plan = plan_of(&order, &plain, &DeployLock::default());
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert!(json["contexts"][0].get("ai_search").is_none());
}

// ---- #3328: Email Routing rules, reconciled by wrangler ----

#[test]
fn an_email_address_is_an_advisory_plan_line() {
    let resources = project(vec![(
        "shop-support",
        Resources::default().email_addresses(&["*@shop.example", "support@shop.example"]),
    )]);
    let order = names(&["shop-support"]);
    let plan = plan_of(&order, &resources, &DeployLock::default());
    assert_eq!(
        plan_report(&plan, DeployFormat::Short),
        "email address *@shop.example (Email Routing rule; advisory — wrangler reconciles it)\nemail address support@shop.example (Email Routing rule; advisory — wrangler reconciles it)\ndeploy shop-support\n"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["email_addresses"],
        serde_json::json!(["*@shop.example", "support@shop.example"])
    );
    // A project with no email service has no such key.
    let plain = project(vec![("shop-support", Resources::default())]);
    let plan = plan_of(&order, &plain, &DeployLock::default());
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert!(json["contexts"][0].get("email_addresses").is_none());
}

/// #3328 (ADR 0805 F): the Email Routing gate. The first deploy records
/// without asking; an added address asks nothing; a removed one is refused
/// before anything is pushed unless `--prune` confirms it, and a push records
/// what it carried.
#[test]
fn removing_an_email_address_is_refused_unless_pruned() {
    let order = names(&["shop-support"]);
    let both = project(vec![(
        "shop-support",
        Resources::default().email_addresses(&["help@shop.example", "support@shop.example"]),
    )]);
    let one = project(vec![(
        "shop-support",
        Resources::default().email_addresses(&["support@shop.example"]),
    )]);
    let mut lock = DeployLock::default();

    // The first deploy: nothing recorded, so nothing is removed.
    let plan = plan_of(&order, &both, &lock);
    assert!(confirm_address_removals(&plan, false, false));
    record_pushed_tombstones(&mut lock, "default", "shop-support", &both["shop-support"]);

    // The same list again, and an added address, ask nothing.
    assert!(confirm_address_removals(
        &plan_of(&order, &both, &lock),
        false,
        false
    ));
    let added = project(vec![(
        "shop-support",
        Resources::default().email_addresses(&[
            "help@shop.example",
            "sales@shop.example",
            "support@shop.example",
        ]),
    )]);
    assert!(confirm_address_removals(
        &plan_of(&order, &added, &lock),
        false,
        false
    ));

    // A removal, unconfirmed: refused, and the plan names it.
    let removal = plan_of(&order, &one, &lock);
    assert!(!confirm_address_removals(&removal, false, false));
    assert!(
        !confirm_address_removals(&removal, false, true),
        "--yes alone is not --prune"
    );
    assert_eq!(
        plan_report(&removal, DeployFormat::Short),
        "email address support@shop.example (Email Routing rule; advisory — wrangler reconciles it)\nemail address help@shop.example removed (its Email Routing rule is deleted by the push; needs --prune)\ndeploy shop-support\n"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&removal, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["removed_email_addresses"],
        serde_json::json!(["help@shop.example"])
    );

    // A removal, confirmed: allowed, and the push records the new list.
    assert!(confirm_address_removals(&removal, true, true));
    record_pushed_tombstones(&mut lock, "default", "shop-support", &one["shop-support"]);
    assert!(confirm_address_removals(
        &plan_of(&order, &one, &lock),
        false,
        false
    ));

    // Dropping every `from email` service removes the rest.
    let none = project(vec![("shop-support", Resources::default())]);
    assert!(!confirm_address_removals(
        &plan_of(&order, &none, &lock),
        false,
        false
    ));
}

/// A Worker whose source names `source`, as `environment` claims it after `[deploy.email]`
/// (`claimed`): what `deploy::email::claim` leaves in the resources.
fn claiming(source: &[&str], claimed: &[&str]) -> BTreeMap<String, Resources> {
    let mut worker = Resources::default().email_addresses(claimed);
    worker.email_source = source.iter().map(|a| a.to_string()).collect();
    project(vec![("shop-support", worker)])
}

fn staging_plan<'a>(
    order: &'a [String],
    resources: &'a BTreeMap<String, Resources>,
    lock: &DeployLock,
) -> Plan<'a> {
    derive_plan(
        order,
        resources,
        lock,
        &SecretSource::default(),
        false,
        "staging",
    )
}

/// #3883 (Decision C): an environment with no mapping claims nothing, and the plan says so
/// rather than listing production's addresses; one with a mapping lists its own.
#[test]
fn a_named_environment_says_what_it_claims() {
    let order = names(&["shop-support"]);

    let unmapped = claiming(&["support@shop.example"], &[]);
    let plan = staging_plan(&order, &unmapped, &DeployLock::default());
    assert_eq!(
        plan_report(&plan, DeployFormat::Short),
        "email: none (no mapping for `staging` in [deploy.email]; the Worker claims no address, so production's Email Routing rules are left alone)\ndeploy shop-support-staging\n"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(json["contexts"][0]["email_unclaimed"], "staging");
    assert!(json["contexts"][0].get("email_addresses").is_none());

    let mapped = claiming(&["support@shop.example"], &["support@staging.shop.example"]);
    let plan = staging_plan(&order, &mapped, &DeployLock::default());
    assert_eq!(
        plan_report(&plan, DeployFormat::Short),
        "email address support@staging.shop.example (Email Routing rule; advisory — wrangler reconciles it)\ndeploy shop-support-staging\n"
    );

    // The default environment never says it: it claims the source's addresses.
    let default = claiming(&["support@shop.example"], &["support@shop.example"]);
    let json: serde_json::Value = serde_json::from_str(&plan_report(
        &plan_of(&order, &default, &DeployLock::default()),
        DeployFormat::Json,
    ))
    .unwrap();
    assert!(json["contexts"][0].get("email_unclaimed").is_none());
}

/// #3883: an environment that claims nothing leaves `addresses` out, and Wrangler changes no
/// rule for an omitted key. So a mapped address the environment gave up is not pruned (nothing
/// deletes its rule), but the rule is still live and still points at the Worker, which no
/// longer accepts that address: the plan names it, and the ledger keeps it.
#[test]
fn an_environment_that_drops_its_last_mapping_names_the_rule_it_leaves() {
    let order = names(&["shop-support"]);
    let before = claiming(&["support@shop.example"], &["support@staging.shop.example"]);
    let mut lock = DeployLock::default();
    record_pushed_tombstones(
        &mut lock,
        "staging",
        "shop-support",
        &before["shop-support"],
    );

    let unmapped = claiming(&["support@shop.example"], &[]);
    let plan = staging_plan(&order, &unmapped, &lock);
    // Nothing is deleted, so nothing needs `--prune`.
    assert!(confirm_address_removals(&plan, false, false));
    let report = plan_report(&plan, DeployFormat::Short);
    assert!(!report.contains("removed"), "{report}");
    assert!(
        report.contains("email address support@staging.shop.example no longer accepted (its Email Routing rule is left in place and still points at this Worker; remove it in the dashboard)"),
        "{report}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["email_left_in_place"],
        serde_json::json!(["support@staging.shop.example"])
    );

    // The push that omits `addresses` does not clear the record: the rule is still live, so
    // the next plan still names it.
    record_pushed_tombstones(
        &mut lock,
        "staging",
        "shop-support",
        &unmapped["shop-support"],
    );
    let again = plan_report(&staging_plan(&order, &unmapped, &lock), DeployFormat::Short);
    assert!(
        again.contains("support@staging.shop.example no longer accepted"),
        "{again}"
    );

    // Mapping it again claims it, so nothing is left in place.
    let remapped = staging_plan(&order, &before, &lock);
    assert!(!plan_report(&remapped, DeployFormat::Short).contains("no longer accepted"));

    // A first deploy of an unmapped environment has nothing recorded, so it says nothing more.
    let first = staging_plan(&order, &unmapped, &DeployLock::default());
    assert!(!plan_report(&first, DeployFormat::Short).contains("no longer accepted"));
}

// ---- interop I5 (#1972): Service Bindings to foreign Workers ----

#[test]
fn a_foreign_service_is_a_plan_line_with_no_action() {
    let resources = project(vec![(
        "shop-billing",
        Resources::default().foreign(&[("SERVICE_BILLING", "legacy-billing")]),
    )]);
    let order = names(&["shop-billing"]);
    let plan = plan_of(&order, &resources, &DeployLock::default());
    assert_eq!(
        plan_report(&plan, DeployFormat::Short),
        // I2 (#1971): a binding to a foreign Worker is no edge, so it
        // carries no edge key: the foreign Worker is not Bynk's and
        // never receives one.
        "service SERVICE_BILLING legacy-billing (foreign Worker; not provisioned)\ndeploy shop-billing\n"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["foreign_services"],
        serde_json::json!([{ "binding": "SERVICE_BILLING", "worker": "legacy-billing" }])
    );
    assert_eq!(json["contexts"][0]["binds_to"], serde_json::json!([]));
}

/// #3386: a `SignedCookie` actor's signing key is a managed secret in the plan: `deploy` mints
/// it, so it is listed (as `managed`) without the operator naming it.
#[test]
fn a_session_key_is_a_managed_secret_in_the_plan() {
    let resources = project(vec![(
        "shop-api",
        Resources::default().session_keys(&[("User", "SESSION_KEY")]),
    )]);
    let order = names(&["shop-api"]);
    let plan = plan_of(&order, &resources, &DeployLock::default());
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    let secrets = json["contexts"][0]["secrets"].clone();
    assert_eq!(
        secrets,
        serde_json::json!([{ "name": "SESSION_KEY", "origin": "managed", "action": "set" }])
    );
}

/// K1 (track §18, #3939): the plan's line for an `ApiKey` actor's pepper. `deploy` never replaces a
/// set pepper, `--force` included, so on a redeploy (the first deploy minted it) the line is `keep`,
/// never `set` or `overwrite`, and states the rule (`minted only if missing`) rather than a presence
/// the plan cannot observe; a pepper supplied with `--secrets-file` is listed once, `supplied`.
fn pepper_plan_text(lock: &DeployLock, source: &SecretSource, force: bool) -> String {
    let resources = project(vec![(
        "acme-api",
        Resources::default().api_key_peppers(&[("Client", "CLIENT_KEY_PEPPER")]),
    )]);
    let order = names(&["acme-api"]);
    let plan = derive_plan(&order, &resources, lock, source, force, "default");
    plan_report(&plan, DeployFormat::Short)
        .lines()
        .filter(|l| l.starts_with("secret "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn deployed_acme_api() -> DeployLock {
    let mut lock = DeployLock::default();
    lock.record_deployed("default", "acme-api", None);
    lock
}

/// K1 step 2: a plain redeploy keeps the pepper the first deploy minted. The JSON plan carries the
/// same rule as `on_missing: "mint"`.
#[test]
fn k1_a_redeploy_plans_to_keep_the_pepper() {
    assert_eq!(
        pepper_plan_text(&deployed_acme_api(), &SecretSource::default(), false),
        "secret keep CLIENT_KEY_PEPPER (managed; minted only if missing)"
    );
    let resources = project(vec![(
        "acme-api",
        Resources::default().api_key_peppers(&[("Client", "CLIENT_KEY_PEPPER")]),
    )]);
    let order = names(&["acme-api"]);
    let plan = plan_of(&order, &resources, &deployed_acme_api());
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["secrets"],
        serde_json::json!([{
            "name": "CLIENT_KEY_PEPPER",
            "origin": "managed",
            "action": "keep",
            "on_missing": "mint"
        }])
    );
}

/// K1 step 4: `--force` keeps it too, so the plan never says `overwrite` beside the kept-pepper note.
#[test]
fn k1_a_forced_redeploy_plans_to_keep_the_pepper() {
    assert_eq!(
        pepper_plan_text(&deployed_acme_api(), &SecretSource::default(), true),
        "secret keep CLIENT_KEY_PEPPER (managed; minted only if missing)"
    );
}

/// K1 step 5: a pepper supplied with `--secrets-file` is set, and listed once, as `supplied`.
#[test]
fn k1_a_supplied_pepper_is_listed_once_as_supplied() {
    let source = SecretSource::of_values(&[("CLIENT_KEY_PEPPER", "a-new-pepper")]);
    assert_eq!(
        pepper_plan_text(&deployed_acme_api(), &source, false),
        "secret set CLIENT_KEY_PEPPER (supplied)"
    );
}

/// #3939 (slice 3): a managed pepper whose actor declares `previous` gets a note that rotation needs
/// a supplied pepper, since a minted one cannot be moved into `previous`. A supplied pepper does not.
#[test]
fn a_managed_pepper_with_previous_declared_notes_that_rotation_needs_a_supplied_pepper() {
    let mut keys = Resources::default().api_key_peppers(&[("Client", "CLIENT_KEY_PEPPER")]);
    keys.session_keys[0].previous = Some("CLIENT_KEY_PEPPER_PREV".to_string());
    let resources = project(vec![("acme-api", keys)]);
    let order = names(&["acme-api"]);
    let managed = derive_plan(
        &order,
        &resources,
        &deployed_acme_api(),
        &SecretSource::default(),
        false,
        "default",
    );
    let text = plan_report(&managed, DeployFormat::Short);
    assert!(
        text.contains("note CLIENT_KEY_PEPPER: rotation needs a supplied pepper; `previous` names `CLIENT_KEY_PEPPER_PREV`"),
        "{text}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&managed, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["secrets"][0]["rotation_needs_supplied_pepper"],
        "CLIENT_KEY_PEPPER_PREV"
    );
    let source = SecretSource::of_values(&[("CLIENT_KEY_PEPPER", "a-supplied-pepper")]);
    let supplied = derive_plan(
        &order,
        &resources,
        &deployed_acme_api(),
        &source,
        false,
        "default",
    );
    assert!(!plan_report(&supplied, DeployFormat::Short).contains("rotation needs"));
}

/// K1 step 1: on a first deploy the pepper is minted, so the line is `set`.
#[test]
fn k1_a_first_deploy_plans_to_set_the_pepper() {
    assert_eq!(
        pepper_plan_text(&DeployLock::default(), &SecretSource::default(), true),
        "secret set CLIENT_KEY_PEPPER (managed)"
    );
}

/// Track §11 Q8: warn, never refuse. Each Worker is asked once however
/// many contexts bind it; a present one says nothing, a missing one says
/// Cloudflare will reject the upload, and an unreadable answer is a
/// warning of its own rather than a guess either way.
#[test]
fn foreign_worker_warnings_ask_once_and_never_refuse() {
    let resources = project(vec![
        (
            "a",
            Resources::default().foreign(&[("SERVICE_BILLING", "legacy-billing")]),
        ),
        (
            "b",
            Resources::default().foreign(&[
                ("SERVICE_BILLING", "legacy-billing"),
                ("SERVICE_LEDGER", "ledger"),
                ("SERVICE_TAX", "tax"),
            ]),
        ),
    ]);
    let order = names(&["a", "b"]);
    let mut asked = Vec::new();
    let warnings = foreign_worker_warnings(&order, &resources, |name| {
        asked.push(name.to_string());
        match name {
            "legacy-billing" => WorkerPresence::Missing,
            "ledger" => WorkerPresence::Present,
            _ => WorkerPresence::Unknown("Authentication error [code: 10000]".into()),
        }
    });
    assert_eq!(asked, ["ledger", "legacy-billing", "tax"]);
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings[0].contains("`a`, `b` binds to Worker `legacy-billing`")
            && warnings[0].contains("rejects a Service Binding to a missing Worker at upload"),
        "{}",
        warnings[0]
    );
    assert!(
        warnings[1].contains("could not check that Worker `tax`")
            && warnings[1].contains("[code: 10000]"),
        "{}",
        warnings[1]
    );
}

/// Only the Workers the ledger has no record of are looked up, each by its name on the account.
#[test]
fn first_deploys_are_the_unrecorded_workers_by_their_account_names() {
    let order = names(&["feedback", "orders"]);
    let scripts = ["feedback-staging", "orders-staging"];
    let first = |recorded: &[&str]| first_deploys(&order, scripts.into_iter(), &names(recorded));
    assert_eq!(first(&[]), scripts);
    assert_eq!(first(&["feedback"]), ["orders-staging"]);
    assert!(first(&["orders", "feedback"]).is_empty());
}

/// A first deploy under a name the account has is warned about, by its account name; a free name
/// and a lookup that failed say nothing.
#[test]
fn a_first_deploy_over_an_existing_worker_is_warned_about() {
    let first = names(&["feedback-staging", "orders-staging", "tax-staging"]);
    let warnings = taken_name_warnings(&first, |name| match name {
        "feedback-staging" => WorkerPresence::Present,
        "orders-staging" => WorkerPresence::Missing,
        _ => WorkerPresence::Unknown("fetch failed".into()),
    });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("a Worker named `feedback-staging`")
            && warnings[0].contains("replaces its code"),
        "{}",
        warnings[0]
    );
}

/// Only Cloudflare's "Worker not found" codes read as missing.
#[test]
fn worker_presence_reads_only_not_found_as_missing() {
    use crate::cloudflare::fake::{Recording, failed};
    let answering = |stderr: &'static str| {
        Recording::new(move |op| {
            if stderr.is_empty() {
                Ok(String::new())
            } else {
                Err(failed(op, "", stderr))
            }
        })
    };
    assert_eq!(
        worker_presence(&answering(""), "billing"),
        WorkerPresence::Present
    );
    assert_eq!(
        worker_presence(
            &answering(
                "A request to the Cloudflare API (/accounts/x/workers/scripts/legacy-billing/deployments) failed.\n  This Worker does not exist on your account. [code: 10007]"
            ),
            "billing"
        ),
        WorkerPresence::Missing
    );
    assert_eq!(
        worker_presence(&answering("… [code: 10090]"), "billing"),
        WorkerPresence::Missing
    );
    assert!(matches!(
        worker_presence(&answering("fetch failed"), "billing"),
        WorkerPresence::Unknown(_)
    ));
    let missing = Recording::new(|op| Err(crate::cloudflare::WranglerError::missing(op)));
    assert_eq!(
        worker_presence(&missing, "billing"),
        WorkerPresence::Unknown("wrangler not found".into())
    );
}

// ---- v0.177 (#643): the deploy-time contract-skew gate ----

fn lock_with(worker: &str, contracts: &[(&str, &str)]) -> DeployLock {
    let mut lock = DeployLock::default();
    lock.record_deployed(
        "default",
        worker,
        Some(
            contracts
                .iter()
                .map(|(s, h)| (s.to_string(), h.to_string()))
                .collect(),
        ),
    );
    lock
}

fn expects(dep: &str, svc: &str, hash: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    BTreeMap::from([(
        dep.to_string(),
        BTreeMap::from([(svc.to_string(), hash.to_string())]),
    )])
}

#[test]
fn conflicting_env_passthrough_finds_bare_and_equals_forms() {
    assert_eq!(
        conflicting_env_passthrough(&names(&["--env", "production"])),
        Some("--env")
    );
    assert_eq!(
        conflicting_env_passthrough(&names(&["--env=production"])),
        Some("--env=production")
    );
    assert_eq!(
        conflicting_env_passthrough(&names(&["--environment", "production"])),
        Some("--environment")
    );
    assert_eq!(
        conflicting_env_passthrough(&names(&["--minify"])),
        None,
        "an unrelated flag is not a conflict"
    );
    assert_eq!(conflicting_env_passthrough(&[]), None);
}

#[test]
fn plan_creates_or_reuses_kv_from_the_ledger() {
    let order = names(&["api"]);
    let declared = project(vec![("api", Resources::default().needs_kv())]);
    let fresh = DeployLock::default();
    assert_eq!(
        plan_of(&order, &declared, &fresh).contexts[0].kv[0].action,
        "create"
    );
    assert_eq!(
        plan_of(&order, &declared, &with_kv(DeployLock::default(), "api")).contexts[0].kv[0].action,
        "reuse"
    );
    assert!(
        plan_of(
            &order,
            &project(vec![("api", Resources::default())]),
            &fresh
        )
        .contexts[0]
            .kv
            .is_empty(),
        "a context declaring no KV gets no KV line"
    );
}

// ---- #600 slice 1: queues and Durable Objects ----------------------

#[test]
fn plan_creates_or_reuses_a_queue_by_its_name() {
    // Queues reconcile on the name `from queue("n")` gave them — there is
    // no id — so the ledger's whole answer is "have we made this before?"
    let order = names(&["jobs"]);
    let declared = project(vec![("jobs", Resources::default().consumes(&["intake"]))]);
    let line = |lock: &DeployLock| plan_of(&order, &declared, lock).contexts[0].queues[0].action;
    assert_eq!(line(&DeployLock::default()), "create");
    assert_eq!(line(&with_queue(DeployLock::default(), "intake")), "reuse");
    // The name is keyed environment-wide, not per worker: a different
    // context consuming `intake` means the same queue.
    assert!(
        with_queue(DeployLock::default(), "intake")
            .recorded::<Queue>("default", "", "intake")
            .is_some()
    );
    assert!(
        with_queue(DeployLock::default(), "intake")
            .recorded::<Queue>("default", "", "other")
            .is_none()
    );
}

#[test]
fn an_unrecorded_queue_only_sent_to_may_be_created_or_reused() {
    // P2 (#2578): an adopted producer-only queue is never recorded, so
    // the plan cannot claim it will be created.
    let order = names(&["shop"]);
    let declared = project(vec![("shop", Resources::default().produces(&["events"]))]);
    let line = |lock: &DeployLock| plan_of(&order, &declared, lock).contexts[0].queues[0].action;
    assert_eq!(line(&DeployLock::default()), "create or reuse");
    assert_eq!(line(&with_queue(DeployLock::default(), "events")), "reuse");
    // Consumed as well as sent to, it is recorded either way: `create`.
    let both = project(vec![(
        "shop",
        Resources::default()
            .consumes(&["events"])
            .produces(&["events"]),
    )]);
    assert_eq!(
        plan_of(&order, &both, &DeployLock::default()).contexts[0].queues[0].action,
        "create"
    );
}

#[test]
fn a_dataset_is_listed_under_its_qualified_name_with_no_action() {
    // P3b (#2582): nothing to create or record, so the line only names it.
    let order = names(&["shop"]);
    let declared = project(vec![(
        "shop",
        Resources::default().analytics(&[("ANALYTICS_SIGNUPS", "shop_signups")]),
    )]);
    let plan = derive_plan(
        &order,
        &declared,
        &DeployLock::default(),
        &SecretSource::default(),
        false,
        "staging",
    );
    assert_eq!(plan.contexts[0].datasets[0].dataset, "shop_signups_staging");
    assert!(
        plan_report(&plan, DeployFormat::Short)
            .contains("dataset shop_signups_staging (ANALYTICS_SIGNUPS; created on first write)\n")
    );
}

#[test]
fn a_context_with_no_queues_gets_no_queue_lines() {
    assert!(
        plan_of(
            &names(&["api"]),
            &project(vec![("api", Resources::default())]),
            &DeployLock::default(),
        )
        .contexts[0]
            .queues
            .is_empty()
    );
}

#[test]
fn a_passthrough_secrets_file_is_refused_only_when_the_run_has_a_first_deploy() {
    // #2055: a first deploy passes its own `--secrets-file`.
    let order = names(&["api", "web"]);
    let mut lock = DeployLock::default();
    lock.record_deployed("staging", "api", None);
    let args = |a: &[&str]| names(a);
    assert_eq!(
        secrets_file_passthrough_refusal(
            &args(&["--secrets-file", "s.env"]),
            &order,
            &lock,
            "staging"
        )
        .as_deref(),
        Some(
            "bynk: error: `--secrets-file` after `--` conflicts with the secrets file `bynk deploy` uploads with a new Worker's first version (`web-staging`).\n  \
             Pass it to bynk instead, before `--`: `bynk deploy --secrets-file <file>`.\n"
        )
    );
    assert!(
        secrets_file_passthrough_refusal(
            &args(&["--secrets-file=s.env"]),
            &order,
            &lock,
            "staging"
        )
        .is_some_and(|r| r.contains("`--secrets-file=s.env`")),
        "the `=`-joined spelling is the same flag"
    );
    lock.record_deployed("staging", "web", None);
    assert_eq!(
        secrets_file_passthrough_refusal(
            &args(&["--secrets-file", "s.env"]),
            &order,
            &lock,
            "staging"
        ),
        None,
        "a redeploy passes no secrets file of its own"
    );
    assert_eq!(
        secrets_file_passthrough_refusal(&args(&["--minify"]), &order, &lock, "default"),
        None
    );
}

#[test]
fn a_wrangler_below_the_floor_refuses_only_a_push_that_declares_a_durable_object() {
    // #1796: `exports` is read from WRANGLER_MIN on, so below it a context
    // with an agent can't deploy; one without still can.
    let min = probe::Version::parse(bynk_emit::WRANGLER_MIN).unwrap();
    let wrangler = |version: probe::Version| probe::Probe {
        tool: "wrangler".to_string(),
        version: Some(version),
        provenance: probe::Provenance::Path("/usr/bin/wrangler".into()),
    };
    // The newest version strictly below the floor, whatever the floor is.
    let old = if min.patch > 0 {
        probe::Version {
            patch: min.patch - 1,
            ..min
        }
    } else if min.minor > 0 {
        probe::Version {
            minor: min.minor - 1,
            patch: 999,
            ..min
        }
    } else {
        probe::Version {
            major: min.major - 1,
            minor: 999,
            patch: 999,
            pre: None,
        }
    };
    let resources = project(vec![
        ("api", Resources::default()),
        ("jobs", Resources::default().exports(&["JobLedger"])),
    ]);
    let both = names(&["api", "jobs"]);

    let refusal = wrangler_floor_refusal(&wrangler(old), PackageManager::Npm, &both, &resources)
        .expect("an agent-bearing push below the floor is refused");
    for part in [
        format!("wrangler {old}"),
        bynk_emit::WRANGLER_MIN.to_string(),
        "`jobs`".to_string(),
        format!("npm install -g {}", bynk_driver::tools::pins::WRANGLER_SPEC),
    ] {
        assert!(refusal.contains(&part), "missing {part:?} in: {refusal}");
    }
    // The upgrade command follows the detected package manager.
    let pnpm = wrangler_floor_refusal(&wrangler(old), PackageManager::Pnpm, &both, &resources)
        .expect("refused");
    assert!(
        pnpm.contains(&format!(
            "`pnpm add -g {}`",
            bynk_driver::tools::pins::WRANGLER_SPEC
        )) && !pnpm.contains("npm install")
    );

    // No class in what's pushed (`--context api`), the floor itself, or an
    // unversioned npx wrangler: nothing to refuse.
    assert_eq!(
        wrangler_floor_refusal(
            &wrangler(old),
            PackageManager::Npm,
            &names(&["api"]),
            &resources
        ),
        None
    );
    assert_eq!(
        wrangler_floor_refusal(&wrangler(min), PackageManager::Npm, &both, &resources),
        None
    );
    let npx = probe::Probe {
        tool: "wrangler".to_string(),
        version: None,
        provenance: probe::Provenance::Runner(PackageManager::Npm),
    };
    assert_eq!(
        wrangler_floor_refusal(&npx, PackageManager::Npm, &both, &resources),
        None
    );
}

/// State-migrations S3 (#2248): a rename and a deletion each get a plan
/// line saying what happens to stored data; a deletion is named as
/// `<context>.<Class>`, the form `--confirm-delete` takes.
#[test]
fn renames_and_deletions_are_planned_by_what_they_do_to_data() {
    let order = names(&["shop-orders"]);
    let declared = Resources {
        renamed_durable_objects: vec![("Cart".to_string(), "Basket".to_string())],
        deleted_durable_objects: vec!["Wishlist".to_string()],
        ..Resources::default().exports(&["Basket"])
    };
    let resources = project(vec![("shop-orders", declared)]);
    let plan = plan_of(&order, &resources, &DeployLock::default());
    let context = &plan.contexts[0];
    assert_eq!(context.deleted_durable_objects.len(), 1);
    assert_eq!(
        context.deleted_durable_objects[0].class,
        "shop.orders.Wishlist"
    );
    assert!(!context.deleted_durable_objects[0].already_applied);
    let text = plan_report(&plan, DeployFormat::Short);
    assert!(
        text.contains("rename durable object Cart → Basket (moves its stored data)"),
        "{text}"
    );
    assert!(
        text.contains("delete durable object shop.orders.Wishlist (all stored data; irreversible)"),
        "{text}"
    );
    let json = plan_report(&plan, DeployFormat::Json);
    assert!(json.contains("\"durable_objects_renamed\""), "{json}");
    assert!(json.contains("\"shop.orders.Wishlist\""), "{json}");
}

/// #2279 review: what a push records is what the next plan reads, for
/// renames and deletions alike, and a later push without them clears both.
#[test]
fn a_push_records_its_tombstones_for_the_next_plan() {
    let order = names(&["shop"]);
    let declared = Resources {
        renamed_durable_objects: vec![("Box".to_string(), "Crate".to_string())],
        deleted_durable_objects: vec!["Wishlist".to_string()],
        ..Resources::default().exports(&["Crate"])
    };
    let mut lock = DeployLock::default();
    record_pushed_tombstones(&mut lock, "default", "shop", &declared);
    let resources = project(vec![("shop", declared)]);
    let plan = plan_of(&order, &resources, &lock);
    assert!(plan.contexts[0].renamed_durable_objects[0].already_applied);
    assert!(plan.contexts[0].deleted_durable_objects[0].already_applied);
    record_pushed_tombstones(&mut lock, "default", "shop", &Resources::default());
    assert!(!lock.has_renamed_class("default", "shop", "Box", "Crate"));
    assert!(!lock.has_deleted_class("default", "shop", "Wishlist"));
}

/// #2276 Decision D: a rename an earlier push carried reads as applied;
/// a different target, or another environment, still reads as moving data.
#[test]
fn a_rename_already_pushed_reads_as_applied() {
    let order = names(&["shop"]);
    let declared = Resources {
        renamed_durable_objects: vec![("Box".to_string(), "Crate".to_string())],
        ..Resources::default().exports(&["Crate"])
    };
    let resources = project(vec![("shop", declared)]);
    let mut lock = DeployLock::default();
    lock.record_renamed_classes(
        "default",
        "shop",
        [("Box".to_string(), "Crate".to_string())].into(),
    );
    let plan = plan_of(&order, &resources, &lock);
    assert!(plan.contexts[0].renamed_durable_objects[0].already_applied);
    let text = plan_report(&plan, DeployFormat::Short);
    assert!(
        text.contains("rename durable object Box → Crate (already applied by an earlier deploy; the tombstone stays until Cloudflare reports it stale)"),
        "{text}"
    );
    let json = plan_report(&plan, DeployFormat::Json);
    assert!(json.contains("\"already_applied\": true"), "{json}");
    lock.record_renamed_classes(
        "default",
        "shop",
        [("Box".to_string(), "Bin".to_string())].into(),
    );
    let plan = plan_of(&order, &resources, &lock);
    assert!(!plan.contexts[0].renamed_durable_objects[0].already_applied);
    lock.record_renamed_classes("default", "shop", BTreeMap::new());
    assert!(!lock.has_renamed_class("default", "shop", "Box", "Bin"));
    assert!(
        !toml::to_string(&lock).unwrap().contains("renamed_classes"),
        "an empty record leaves nothing in the ledger"
    );
}

/// State-migrations S3 (#2248, Decision E): a deletion needs a named
/// confirmation; `--yes` never stands in, and a confirmation for a class
/// the plan does not delete is refused. (Tests run without a terminal, so
/// the interactive prompt is not reached.)
#[test]
fn a_deletion_needs_its_own_named_confirmation() {
    let order = names(&["shop"]);
    let declared = Resources {
        deleted_durable_objects: vec!["Wishlist".to_string()],
        ..Resources::default()
    };
    let resources = project(vec![("shop", declared)]);
    let lock = DeployLock::default();
    let plan = plan_of(&order, &resources, &lock);
    assert!(
        !confirm_deletions(&plan, &[], &lock),
        "unconfirmed: refused"
    );
    assert!(confirm_deletions(&plan, &names(&["shop.Wishlist"]), &lock));
    assert!(
        !confirm_deletions(&plan, &names(&["shop.Wishlist", "shop.Other"]), &lock),
        "a confirmation for a class not deleted is refused"
    );
    let none = project(vec![("shop", Resources::default())]);
    let quiet = plan_of(&order, &none, &lock);
    assert!(
        confirm_deletions(&quiet, &[], &lock),
        "nothing to delete, nothing to confirm"
    );
    assert!(!confirm_deletions(
        &quiet,
        &names(&["shop.Wishlist"]),
        &lock
    ));
}

/// #2253 review: the `removed agent` declaration stays until Cloudflare
/// reports its tombstone stale, so the deploy after the deletion carries
/// the tombstone again. The ledger records the first push's deletion, so
/// the second plan shows it as applied and asks nothing; a CI flag still
/// naming it — even after the declaration is gone — is not refused.
#[test]
fn a_deletion_already_pushed_is_not_confirmed_again() {
    let order = names(&["shop"]);
    let declared = Resources {
        deleted_durable_objects: vec!["Wishlist".to_string()],
        ..Resources::default()
    };
    let resources = project(vec![("shop", declared)]);
    let mut lock = DeployLock::default();
    lock.record_deleted_classes("default", "shop", ["Wishlist".to_string()].into());
    let plan = plan_of(&order, &resources, &lock);
    assert!(plan.contexts[0].deleted_durable_objects[0].already_applied);
    let text = plan_report(&plan, DeployFormat::Short);
    assert!(
        text.contains("already deleted by an earlier deploy"),
        "{text}"
    );
    assert!(
        confirm_deletions(&plan, &[], &lock),
        "an applied deletion asks nothing"
    );
    assert!(confirm_deletions(&plan, &names(&["shop.Wishlist"]), &lock));
    // The declaration removed: the plan deletes nothing, and the leftover
    // flag names a deletion the ledger records, so it is not refused.
    let gone = project(vec![("shop", Resources::default())]);
    let after = plan_of(&order, &gone, &lock);
    assert!(confirm_deletions(&after, &names(&["shop.Wishlist"]), &lock));
    assert!(!confirm_deletions(&after, &names(&["shop.Other"]), &lock));
}

/// #3819: an agent `Learner` pinned to `eu`, on the Worker `shop`.
fn pinned(jurisdiction: Option<&str>) -> Resources {
    let mut declared = Resources::default().exports(&["Learner"]);
    declared.durable_objects[0].jurisdiction = jurisdiction.map(str::to_string);
    declared
}

/// #3819: adding `@jurisdiction` to an agent already deployed unrestricted mints different ids, so
/// every instance is orphaned: the plan reports it as a change, and it must be confirmed by name.
/// A ledger from before `@jurisdiction` records no class, which reads as unrestricted.
#[test]
fn adding_a_jurisdiction_to_a_deployed_agent_is_a_destructive_change() {
    let order = names(&["shop"]);
    let resources = project(vec![("shop", pinned(Some("eu")))]);
    let lock = lock_with_deployed(&["shop"]);
    let plan = plan_of(&order, &resources, &lock);
    let changes = &plan.contexts[0].jurisdiction_changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (
            changes[0].class.as_str(),
            changes[0].from.as_str(),
            changes[0].to.as_str()
        ),
        ("shop.Learner", "none", "eu")
    );
    let text = plan_report(&plan, DeployFormat::Short);
    assert!(
        text.contains("change jurisdiction of durable object shop.Learner (none → eu;"),
        "{text}"
    );
    assert!(
        text.contains("--confirm-jurisdiction shop.Learner"),
        "{text}"
    );
    assert!(
        text.contains("durable object Learner (sqlite, jurisdiction eu;"),
        "a pinned agent's line names its jurisdiction: {text}"
    );
    // Confirmed by name.
    assert!(confirm_jurisdiction_changes(
        &plan,
        &names(&["shop.Learner"]),
        &lock
    ));
}

/// #3819: nothing is orphaned when the jurisdiction is unchanged, or the class is new.
#[test]
fn an_unchanged_or_new_jurisdiction_asks_nothing() {
    let order = names(&["shop"]);
    // Pushed under `eu`, still `eu`.
    let mut lock = lock_with_deployed(&["shop"]);
    lock.record_agent_jurisdictions(
        "default",
        "shop",
        [("Learner".to_string(), "eu".to_string())].into(),
    );
    let eu = project(vec![("shop", pinned(Some("eu")))]);
    let same = plan_of(&order, &eu, &lock);
    assert!(same.contexts[0].jurisdiction_changes.is_empty());
    assert!(confirm_jurisdiction_changes(&same, &[], &lock));
    // Never pushed: a first deploy has no ids to orphan.
    let fresh = plan_of(&order, &eu, &DeployLock::default());
    assert!(fresh.contexts[0].jurisdiction_changes.is_empty());
    // An unrestricted agent still deployed unrestricted.
    let none = project(vec![("shop", pinned(None))]);
    let unrestricted = plan_of(&order, &none, &lock_with_deployed(&["shop"]));
    assert!(unrestricted.contexts[0].jurisdiction_changes.is_empty());
}

/// #3819: changing `eu` to `fedramp`, or dropping the annotation, is a change too.
#[test]
fn changing_or_dropping_a_jurisdiction_is_a_destructive_change() {
    let order = names(&["shop"]);
    let mut lock = lock_with_deployed(&["shop"]);
    lock.record_agent_jurisdictions(
        "default",
        "shop",
        [("Learner".to_string(), "eu".to_string())].into(),
    );
    for (now, expected) in [(Some("fedramp"), "fedramp"), (None, "none")] {
        let resources = project(vec![("shop", pinned(now))]);
        let plan = plan_of(&order, &resources, &lock);
        let change = &plan.contexts[0].jurisdiction_changes[0];
        assert_eq!((change.from.as_str(), change.to.as_str()), ("eu", expected));
    }
}

/// #3819: a confirmation names a change this plan makes, or is refused, so a stale CI flag cannot
/// approve a different change. Without one, a non-interactive run is refused.
#[test]
fn a_jurisdiction_change_is_confirmed_by_name() {
    let order = names(&["shop"]);
    let resources = project(vec![("shop", pinned(Some("eu")))]);
    let lock = lock_with_deployed(&["shop"]);
    let plan = plan_of(&order, &resources, &lock);
    assert!(confirm_jurisdiction_changes(
        &plan,
        &names(&["shop.Learner"]),
        &lock
    ));
    assert!(
        !confirm_jurisdiction_changes(&plan, &names(&["shop.Other"]), &lock),
        "a confirmation for a class that does not change is refused"
    );
    assert!(
        !confirm_jurisdiction_changes(&plan, &[], &lock),
        "unconfirmed, a run with no terminal is refused"
    );
}

/// #3819: once the change is pushed, the ledger records the class under its new jurisdiction, so the
/// same flag in a CI script, or on a re-run after another Worker failed, is harmless, as an applied
/// `--confirm-delete` is. A flag naming a class the ledger does not record is still refused.
#[test]
fn a_confirmation_for_a_change_already_applied_is_not_refused() {
    let order = names(&["shop"]);
    let resources = project(vec![("shop", pinned(Some("eu")))]);
    let mut lock = lock_with_deployed(&["shop"]);
    lock.record_agent_jurisdictions(
        "default",
        "shop",
        [("Learner".to_string(), "eu".to_string())].into(),
    );
    let plan = plan_of(&order, &resources, &lock);
    assert!(plan.contexts[0].jurisdiction_changes.is_empty());
    assert!(confirm_jurisdiction_changes(
        &plan,
        &names(&["shop.Learner"]),
        &lock
    ));
    assert!(!confirm_jurisdiction_changes(
        &plan,
        &names(&["shop.Typo"]),
        &lock
    ));
}

/// #3819: a pinned class added to a Worker whose classes the ledger already records is new, and has
/// no instances to orphan, so it asks for no confirmation. A Worker from before the record lists no
/// class, and reads as unrestricted.
#[test]
fn a_new_pinned_class_on_a_recorded_worker_is_not_a_change() {
    let order = names(&["shop"]);
    let mut lock = lock_with_deployed(&["shop"]);
    lock.record_agent_jurisdictions(
        "default",
        "shop",
        [("Plain".to_string(), "none".to_string())].into(),
    );
    let mut declared = Resources::default().exports(&["Plain", "Audit"]);
    declared.durable_objects[1].jurisdiction = Some("eu".to_string());
    let resources = project(vec![("shop", declared)]);
    let plan = plan_of(&order, &resources, &lock);
    assert!(
        plan.contexts[0].jurisdiction_changes.is_empty(),
        "Audit is new: nothing to orphan"
    );
    // The same Worker with no record of its classes: `Audit` might have been deployed unrestricted.
    let old = lock_with_deployed(&["shop"]);
    let plan = plan_of(&order, &resources, &old);
    assert_eq!(plan.contexts[0].jurisdiction_changes.len(), 1);
}

/// #3819: a rename keeps the namespace and its instances, so a renamed class is compared with the
/// old class's record: keeping the jurisdiction is no change, and dropping it is one.
#[test]
fn a_renamed_class_is_compared_with_the_old_classs_jurisdiction() {
    let order = names(&["shop"]);
    let mut lock = lock_with_deployed(&["shop"]);
    lock.record_agent_jurisdictions(
        "default",
        "shop",
        [("Learner".to_string(), "eu".to_string())].into(),
    );
    let renamed = |now: Option<&str>| {
        let mut declared = pinned(now);
        declared.durable_objects[0].class = "Student".to_string();
        declared.renamed_durable_objects = vec![("Learner".to_string(), "Student".to_string())];
        project(vec![("shop", declared)])
    };
    let kept = renamed(Some("eu"));
    let plan = plan_of(&order, &kept, &lock);
    assert!(
        plan.contexts[0].jurisdiction_changes.is_empty(),
        "a rename that keeps `eu` is no change"
    );
    let dropped = renamed(None);
    let plan = plan_of(&order, &dropped, &lock);
    let changes = &plan.contexts[0].jurisdiction_changes;
    assert_eq!(
        changes.len(),
        1,
        "a rename that drops `eu` orphans the instances"
    );
    assert_eq!(
        (
            changes[0].class.as_str(),
            changes[0].from.as_str(),
            changes[0].to.as_str()
        ),
        ("shop.Student", "eu", "none")
    );
    // After the renamed push the record holds `Student`, which the next plan compares with itself.
    let mut after = lock_with_deployed(&["shop"]);
    after.record_agent_jurisdictions(
        "default",
        "shop",
        [("Student".to_string(), "eu".to_string())].into(),
    );
    let plan = plan_of(&order, &kept, &after);
    assert!(plan.contexts[0].jurisdiction_changes.is_empty());
}

/// #3819: the ledger records each hosted class's jurisdiction, replaced on every push, and writes
/// nothing for a Worker with no classes.
#[test]
fn the_ledger_records_each_classs_jurisdiction() {
    let mut lock = DeployLock::default();
    assert_eq!(
        lock.recorded_agent_jurisdiction("default", "shop", "Learner"),
        None
    );
    lock.record_agent_jurisdictions(
        "default",
        "shop",
        [
            ("Learner".to_string(), "eu".to_string()),
            ("Plain".to_string(), "none".to_string()),
        ]
        .into(),
    );
    assert_eq!(
        lock.recorded_agent_jurisdiction("default", "shop", "Learner"),
        Some("eu")
    );
    assert_eq!(
        lock.recorded_agent_jurisdiction("default", "shop", "Plain"),
        Some("none")
    );
    assert!(
        toml::to_string(&lock)
            .unwrap()
            .contains("agent_jurisdictions")
    );
    lock.record_agent_jurisdictions("default", "shop", BTreeMap::new());
    assert_eq!(
        lock.recorded_agent_jurisdiction("default", "shop", "Learner"),
        None
    );
    assert!(
        !toml::to_string(&lock)
            .unwrap()
            .contains("agent_jurisdictions")
    );
}

#[test]
fn the_durable_object_lines_are_advisory_in_every_ledger_state() {
    // #1796, ADR 0194 D1's principle: Cloudflare reconciles the declared
    // `exports` against the Worker's namespaces, so the plan says what the
    // push will *declare* and never what already exists. A ledger that has
    // deployed this context before must not change the lines — there is no
    // state here for the ledger to have an opinion about.
    let order = names(&["jobs"]);
    let declared = project(vec![(
        "jobs",
        Resources::default().exports(&["JobLedger", "__EventsFanout"]),
    )]);
    for lock in [DeployLock::default(), lock_with_deployed(&["jobs"])] {
        let plan = plan_of(&order, &declared, &lock);
        let objects = &plan.contexts[0].durable_objects;
        assert_eq!(
            objects.iter().map(|o| o.class).collect::<Vec<_>>(),
            ["JobLedger", "__EventsFanout"],
            "every declared class gets a line, the fan-out class included"
        );
        for object in objects {
            assert_eq!(object.storage, "sqlite");
            assert_eq!(
                object.reconciled_by, "Cloudflare",
                "the plan names an owner other than bynk — that is the advisory"
            );
        }
    }
    // No agent, no Durable Object line.
    assert!(
        plan_of(
            &names(&["api"]),
            &project(vec![("api", Resources::default())]),
            &DeployLock::default(),
        )
        .contexts[0]
            .durable_objects
            .is_empty()
    );
}

// ---- #601 slice 2: `--context` dependency liveness (D4) ------------

#[test]
fn context_flag_names_a_dependency_that_was_never_deployed() {
    let g = graph(&[("orders", &["payment"]), ("payment", &[])]);
    assert_eq!(
        absent_dependencies("orders", &g, &DeployLock::default(), "default"),
        names(&["payment"]),
        "deploying orders alone would fail at upload — say which target is missing"
    );
    // Once payment is in the ledger, orders alone is fine.
    assert!(
        absent_dependencies("orders", &g, &lock_with_deployed(&["payment"]), "default").is_empty()
    );
    // A worker with no bindings never has an absent dependency.
    assert!(absent_dependencies("payment", &g, &DeployLock::default(), "default").is_empty());
}

#[test]
fn the_plan_distinguishes_a_first_deploy_from_a_redeploy() {
    let order = names(&["api"]);
    let declared = project(vec![("api", Resources::default())]);
    assert_eq!(
        plan_of(&order, &declared, &DeployLock::default()).contexts[0].action,
        "deploy"
    );
    assert_eq!(
        plan_of(&order, &declared, &lock_with_deployed(&["api"])).contexts[0].action,
        "redeploy",
        "a re-run re-pushes rather than skipping, so the plan must not say `deploy`"
    );
}

#[test]
fn the_plan_carries_the_order_and_each_context_s_bindings() {
    let order = names(&["payment", "orders"]);
    let declared = project(vec![
        ("orders", Resources::default().binds(&["payment"])),
        ("payment", Resources::default()),
    ]);
    let plan = plan_of(&order, &declared, &DeployLock::default());
    assert_eq!(plan.order, vec!["payment", "orders"]);
    assert_eq!(plan.contexts[1].worker, "orders");
    assert_eq!(plan.contexts[1].binds_to, vec!["payment"]);
    assert!(plan.contexts[0].binds_to.is_empty());
}

/// #2028: under `--env staging` the plan names what the push creates —
/// each Worker, binding target and queue `-staging` — while the ledger,
/// keyed by logical name within the environment, still decides each
/// action.
#[test]
fn under_a_named_environment_the_plan_names_what_the_push_creates() {
    let order = names(&["payment", "orders"]);
    let declared = project(vec![
        (
            "orders",
            Resources::default().binds(&["payment"]).consumes(&["jobs"]),
        ),
        ("payment", Resources::default()),
    ]);
    let mut lock = DeployLock::default();
    lock.record_deployed("staging", "payment", Some(Default::default()));
    lock.record_deployed("staging", "gone", Some(Default::default()));
    QueueTable::created(
        lock.environments
            .entry(String::from("staging"))
            .or_default(),
        "jobs",
    );
    QueueTable::created(
        lock.environments
            .entry(String::from("staging"))
            .or_default(),
        "old-jobs",
    );
    let plan = derive_plan(
        &order,
        &declared,
        &lock,
        &SecretSource::default(),
        false,
        "staging",
    );
    assert_eq!(plan.order, vec!["payment-staging", "orders-staging"]);
    assert_eq!(plan.contexts[0].worker, "payment-staging");
    assert_eq!(plan.contexts[0].action, "redeploy", "found by logical name");
    assert_eq!(plan.contexts[1].worker, "orders-staging");
    assert_eq!(plan.contexts[1].action, "deploy");
    assert_eq!(plan.contexts[1].binds_to, vec!["payment-staging"]);
    assert_eq!(plan.contexts[1].queues[0].queue, "jobs-staging");
    assert_eq!(plan.contexts[1].queues[0].action, "reuse");
    // Shown as the account names them; pruned by ledger key.
    assert_eq!(plan.shown_orphans.workers, vec!["gone-staging"]);
    assert_eq!(plan.shown_orphans.queues, vec!["old-jobs-staging"]);
    assert_eq!(plan.orphans.workers, vec!["gone"]);
    assert_eq!(plan.orphans.queues, vec!["old-jobs"]);

    let text = plan_report(&plan, DeployFormat::Short);
    assert!(text.contains("orphan worker gone-staging\n"), "{text}");
    assert!(text.contains("orphan queue old-jobs-staging\n"), "{text}");
    assert!(text.contains("queue reuse jobs-staging\n"), "{text}");
    assert!(text.contains("redeploy payment-staging\n"), "{text}");
    assert!(text.contains("deploy orders-staging\n"), "{text}");
    assert!(
        text.contains("order payment-staging → orders-staging\n"),
        "{text}"
    );

    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["order"],
        serde_json::json!(["payment-staging", "orders-staging"])
    );
    assert_eq!(json["contexts"][1]["worker"], "orders-staging");
    assert_eq!(
        json["contexts"][1]["binds_to"],
        serde_json::json!(["payment-staging"])
    );
    assert_eq!(json["contexts"][1]["queues"][0]["queue"], "jobs-staging");
    assert_eq!(
        json["orphans"]["workers"],
        serde_json::json!(["gone-staging"])
    );
    assert_eq!(
        json["orphans"]["queues"],
        serde_json::json!(["old-jobs-staging"])
    );
}

/// #2028: the plan and the push get every name from the same functions.
/// The `[env.staging]` block the push hands Wrangler is synthesised from a
/// generated config, and its `name`, Service Binding targets and queue
/// names are exactly the plan's `worker`, `binds_to` and `queues`.
#[test]
fn the_plan_and_the_push_share_one_name_function() {
    const ORDERS: &str = r#"name = "shop-orders"
main = "index.ts"

[[services]]
binding = "PAYMENT"
service = "shop-payment"

[[queues.consumers]]
queue = "jobs"
"#;
    let order = names(&["shop-payment", "shop-orders"]);
    let declared = project(vec![
        (
            "shop-orders",
            Resources::default()
                .binds(&["shop-payment"])
                .consumes(&["jobs"]),
        ),
        ("shop-payment", Resources::default()),
    ]);
    for environment in ["staging", "production", "default"] {
        let plan = derive_plan(
            &order,
            &declared,
            &DeployLock::default(),
            &SecretSource::default(),
            false,
            environment,
        );
        let orders = &plan.contexts[1];
        let pushed: toml::Table =
            environment_block(ORDERS, environment, &BTreeMap::new(), &BTreeSet::new())
                .unwrap()
                .parse()
                .unwrap();
        let block = &pushed["env"][environment];
        assert_eq!(block["name"].as_str(), Some(orders.worker.as_str()));
        assert_eq!(
            block["services"][0]["service"].as_str(),
            Some(orders.binds_to[0].as_str())
        );
        assert_eq!(
            block["queues"]["consumers"][0]["queue"].as_str(),
            Some(orders.queues[0].queue.as_str())
        );
        assert_eq!(plan.order[1], orders.worker);
        assert_eq!(
            orders.worker,
            deployed_worker_name(environment, "shop-orders")
        );
    }
}

#[test]
fn dry_run_and_ci_gates_do_not_reach_mutation() {
    assert!(
        DeployOptions {
            dry_run: true,
            ..Default::default()
        }
        .dry_run
    );
}

/// Review of #1974: an instance title another Worker's namespace already
/// takes is refused, naming both; distinct titles pass.
#[test]
fn a_kv_title_two_namespaces_would_share_is_refused() {
    let colliding = project(vec![
        (
            "shop",
            Resources::default().kv_instances(&["KV_CART_SESSIONS"]),
        ),
        (
            "shop-cart",
            Resources::default().kv_instances(&["KV_SESSIONS"]),
        ),
    ]);
    let message = kv_title_collision(
        &colliding,
        LedgerView::of(&DeployLock::default(), "default"),
    )
    .expect("a collision");
    assert!(
        message.contains("`shop-cart-sessions`")
            && message.contains("`KV_CART_SESSIONS` for `shop`")
            && message.contains("`KV_SESSIONS` for `shop-cart`"),
        "{message}"
    );
    // An instance title equal to another Worker's bare namespace title.
    let bare = project(vec![
        ("shop", Resources::default().kv_instances(&["KV_CART"])),
        ("shop-cart", Resources::default().needs_kv()),
    ]);
    assert!(kv_title_collision(&bare, LedgerView::of(&DeployLock::default(), "default")).is_some());
    let distinct = project(vec![(
        "shop-cart",
        Resources::default()
            .needs_kv()
            .kv_instances(&["KV_PRICE_CACHE", "KV_SESSIONS"]),
    )]);
    assert_eq!(
        kv_title_collision(&distinct, LedgerView::of(&DeployLock::default(), "staging")),
        None
    );
}

/// #2048: Worker `shop` with the bare `Kv` and `capability Staging`. Its
/// bare namespace under `--env staging` and its instance in the default
/// environment are both titled `shop-staging`.
fn shop_with_staging_instance() -> BTreeMap<String, Resources> {
    project(vec![(
        "shop",
        Resources::default()
            .needs_kv()
            .kv_instances(&["KV_STAGING"]),
    )])
}

/// #2048: a first staging deploy whose bare title the default
/// environment's instance already holds is refused, naming both sides
/// and both environments.
#[test]
fn a_title_another_environment_holds_is_refused() {
    let resources = shop_with_staging_instance();
    let mut lock = DeployLock::default();
    lock.record::<Kv>("default", "shop", "KV", KvNamespace::of("bare-id"));
    lock.record::<Kv>(
        "default",
        "shop",
        "KV_STAGING",
        KvNamespace::of("instance-id"),
    );
    let message =
        kv_title_collision(&resources, LedgerView::of(&lock, "staging")).expect("a collision");
    assert_eq!(
        message,
        "KV namespace for `shop` in `--env staging` and KV namespace `KV_STAGING` for `shop` \
         in the default environment would both be titled `shop-staging` on the account, \
         which holds one namespace per title; rename a capability or context so they differ"
    );
}

/// #2048: the reverse order. A default deploy that would create a title
/// a known staging environment would create is refused too, before
/// either fails at `kv namespace create`.
#[test]
fn a_title_another_environment_would_create_is_refused() {
    let resources = shop_with_staging_instance();
    let mut lock = DeployLock::default();
    // Staging is known to the ledger, but has not provisioned KV yet.
    lock.record_deployed("staging", "other", Some(Default::default()));
    let message =
        kv_title_collision(&resources, LedgerView::of(&lock, "default")).expect("a collision");
    assert!(
        message.contains("KV namespace `KV_STAGING` for `shop` in the default environment")
            && message.contains("KV namespace for `shop` in `--env staging`")
            && message.contains("`shop-staging`"),
        "{message}"
    );
}

/// #2048: a recorded namespace in another environment holds its title
/// even when the source no longer declares it (an orphan not yet
/// pruned).
#[test]
fn an_orphan_in_another_environment_still_holds_its_title() {
    let resources = project(vec![(
        "shop",
        Resources::default().kv_instances(&["KV_STAGING"]),
    )]);
    let mut lock = DeployLock::default();
    lock.record::<Kv>("staging", "shop", "KV", KvNamespace::of("orphaned-id"));
    let message =
        kv_title_collision(&resources, LedgerView::of(&lock, "default")).expect("a collision");
    assert!(
        message.contains("KV namespace for `shop` in `--env staging`"),
        "{message}"
    );
}

/// #2048: only namespaces this deploy creates are checked. One already
/// recorded here exists, so it cannot fail; the other environment's deploy
/// is where the clash is refused.
#[test]
fn a_namespace_already_recorded_here_is_not_refused() {
    let resources = shop_with_staging_instance();
    let mut lock = DeployLock::default();
    lock.record::<Kv>("default", "shop", "KV", KvNamespace::of("bare-id"));
    lock.record::<Kv>(
        "default",
        "shop",
        "KV_STAGING",
        KvNamespace::of("instance-id"),
    );
    lock.record_deployed("staging", "other", Some(Default::default()));
    assert_eq!(
        kv_title_collision(&resources, LedgerView::of(&lock, "default")),
        None
    );
    // ...and the staging deploy is the one refused.
    assert!(kv_title_collision(&resources, LedgerView::of(&lock, "staging")).is_some());
}

/// #2048: an environment the ledger does not know is not compared, and
/// distinct titles across known environments pass.
#[test]
fn unknown_environments_and_distinct_titles_pass() {
    let resources = shop_with_staging_instance();
    assert_eq!(
        kv_title_collision(
            &resources,
            LedgerView::of(&DeployLock::default(), "staging")
        ),
        None
    );
    let plain = project(vec![(
        "shop-cart",
        Resources::default()
            .needs_kv()
            .kv_instances(&["KV_SESSIONS"]),
    )]);
    let mut lock = DeployLock::default();
    lock.record::<Kv>("default", "shop-cart", "KV", KvNamespace::of("bare-id"));
    lock.record::<Kv>(
        "default",
        "shop-cart",
        "KV_SESSIONS",
        KvNamespace::of("sessions-id"),
    );
    lock.record::<Kv>("production", "shop-cart", "KV", KvNamespace::of("prod-id"));
    assert_eq!(
        kv_title_collision(&plain, LedgerView::of(&lock, "staging")),
        None
    );
}

/// S4b (#1967): CI refuses any unrecorded namespace, including an
/// instance whose Worker's bare namespace is recorded.
#[test]
fn ci_refuses_the_first_unrecorded_namespace_bare_or_instance() {
    use crate::deploy::ledger::tests::with_kv_instance;
    let refusal = |noun: &str| {
        Some(format!(
            "bynk: error: {noun} is unrecorded; provision locally first and commit {LOCK_FILE}"
        ))
    };
    let order = names(&["shop-cart"]);
    let declared = project(vec![(
        "shop-cart",
        Resources::default()
            .needs_kv()
            .kv_instances(&["KV_PRICE_CACHE", "KV_SESSIONS"]),
    )]);
    assert_eq!(
        Kv::unrecordable_in_ci(&ProjectCx {
            ledger: LedgerView::of(&DeployLock::default(), "default"),
            resources: &declared,
            order: &order
        }),
        refusal("KV namespace for `shop-cart`")
    );
    let bare = with_kv(DeployLock::default(), "shop-cart");
    assert_eq!(
        Kv::unrecordable_in_ci(&ProjectCx {
            ledger: LedgerView::of(&bare, "default"),
            resources: &declared,
            order: &order
        }),
        refusal("KV namespace `KV_PRICE_CACHE` for `shop-cart`")
    );
    let all = with_kv_instance(
        with_kv_instance(bare, "shop-cart", "KV_PRICE_CACHE"),
        "shop-cart",
        "KV_SESSIONS",
    );
    assert_eq!(
        Kv::unrecordable_in_ci(&ProjectCx {
            ledger: LedgerView::of(&all, "default"),
            resources: &declared,
            order: &order
        }),
        None
    );
    assert_eq!(
        Kv::unrecordable_in_ci(&ProjectCx {
            ledger: LedgerView::of(&all, "staging"),
            resources: &declared,
            order: &order
        }),
        refusal("KV namespace for `shop-cart`"),
        "recorded under another environment is unrecorded here"
    );
}

/// #3562: a group's Worker holds one key name per member, and an end holding only
/// some of them is keyed afresh (absent), never kept.
#[test]
fn an_end_holding_only_some_of_its_keys_is_keyed_afresh() {
    use Presence::{Absent, Present, Unknown};
    assert_eq!(combine_presence([Present, Present]), Present);
    assert_eq!(combine_presence([Present, Absent]), Absent);
    assert_eq!(combine_presence([Absent, Present]), Absent);
    assert_eq!(combine_presence([Present, Unknown]), Unknown);
    assert_eq!(combine_presence([Unknown, Absent]), Absent);
    assert_eq!(combine_presence([]), Present);
}

#[test]
fn an_interrupted_rotation_says_how_to_repair_it() {
    let edge = |caller: &str, callee: &str| Edge {
        caller: caller.to_string(),
        callee: callee.to_string(),
        caller_contexts: Vec::new(),
        callee_contexts: Vec::new(),
    };
    let set = |rotating: bool| EdgeKey::Set {
        value: "minted-value".into(),
        rotating,
        callee: Vec::new(),
    };
    let keys: BTreeMap<Edge, EdgeKey> = [
        (edge("commerce-orders", "commerce-payment"), set(true)),
        (edge("commerce-orders", "commerce-ledger"), set(false)),
        (edge("commerce-ledger", "commerce-payment"), EdgeKey::Keep),
    ]
    .into_iter()
    .collect();
    // `commerce-payment` finished; `commerce-orders` did not.
    let hint = interrupted_rotation_hint("default", &keys, &names(&["commerce-payment"]))
        .expect("a rotation was interrupted");
    assert!(
        hint.contains("`commerce-orders` → `commerce-payment`"),
        "{hint}"
    );
    assert!(
        !hint.contains("commerce-ledger"),
        "an edge that had no key, or kept its key, cannot be split: {hint}"
    );
    assert!(hint.contains("bynk deploy --force"), "{hint}");
    assert!(!hint.contains("minted-value"), "never the value: {hint}");
    // Both ends finished, so nothing was split.
    assert_eq!(
        interrupted_rotation_hint(
            "default",
            &keys,
            &names(&["commerce-payment", "commerce-orders"])
        ),
        None
    );
}

#[test]
fn non_interactive_deploy_requires_yes() {
    assert!(!requires_interactive_confirmation(false, false));
    assert!(requires_interactive_confirmation(false, true));
    assert!(!requires_interactive_confirmation(true, false));
}

#[test]
fn matching_contracts_are_not_a_skew() {
    let lock = lock_with("app-b", &[("whoami", "317bdd3de84d2176")]);
    let found = contract_skews(
        &expects("app.b", "whoami", "317bdd3de84d2176"),
        &lock,
        |c| c.replace('.', "-"),
        "default",
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_changed_contract_is_a_skew() {
    // The scenario the increment exists for: B was redeployed with a new
    // contract, and A still stamps the old one.
    let lock = lock_with("app-b", &[("whoami", "ffffffffffffffff")]);
    let found = contract_skews(
        &expects("app.b", "whoami", "317bdd3de84d2176"),
        &lock,
        |c| c.replace('.', "-"),
        "default",
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].dependency, "app.b");
    assert_eq!(found[0].service, "whoami");
    assert_eq!(found[0].expected, "317bdd3de84d2176");
    assert_eq!(found[0].live, "ffffffffffffffff");
}

#[test]
fn a_service_the_live_callee_no_longer_provides_is_a_skew() {
    let lock = lock_with("app-b", &[("somethingElse", "317bdd3de84d2176")]);
    let found = contract_skews(
        &expects("app.b", "whoami", "317bdd3de84d2176"),
        &lock,
        |c| c.replace('.', "-"),
        "default",
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].live, "<absent>");
}

#[test]
fn a_ledger_with_no_contract_record_yields_no_finding() {
    // Silence is not a match. A dependency deployed by a pre-v0.177 driver
    // has no contract record, and the gate must report only what it *knows*
    // is skewed — never what it merely cannot rule out. The runtime check is
    // the backstop for exactly this case, so a false accusation here would
    // block a legitimate deploy for no gain.
    let mut lock = DeployLock::default();
    lock.record_deployed("default", "app-b", None);
    let found = contract_skews(
        &expects("app.b", "whoami", "317bdd3de84d2176"),
        &lock,
        |c| c.replace('.', "-"),
        "default",
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_callee_that_now_provides_nothing_is_a_total_skew() {
    // The counterpart to the rule above, and why the sentinel is `Option`
    // rather than an empty map: a callee that removed *all* its `on call`
    // services emits no manifest, so a bare-map field would record `{}` —
    // indistinguishable from "old ledger" — and the gate would wave through
    // the most complete skew there is. `Some({})` says "known to provide
    // nothing", which is a finding.
    let lock = lock_with("app-b", &[]);
    let found = contract_skews(
        &expects("app.b", "whoami", "317bdd3de84d2176"),
        &lock,
        |c| c.replace('.', "-"),
        "default",
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].live, "<absent>");
}

#[test]
fn a_never_deployed_dependency_yields_no_finding_here() {
    // That is D4's existing job (`absent_dependencies`), and it runs first.
    // Reporting it twice, in two vocabularies, would only confuse.
    let found = contract_skews(
        &expects("app.b", "whoami", "317bdd3de84d2176"),
        &DeployLock::default(),
        |c| c.replace('.', "-"),
        "default",
    );
    assert!(found.is_empty(), "{found:?}");
}

// ---- #2077: the callee half of the contract-skew gate ----

/// Chapter 14 of the shop, live: payment provides `authorise` at
/// `febd15c2757b72e1`, and orders was compiled against it.
fn live_shop(orders_expects: Option<&str>) -> DeployLock {
    let mut lock = lock_with("shop-payment", &[("authorise", "febd15c2757b72e1")]);
    lock.record_expects("default", "shop-payment", BTreeMap::new());
    lock.record_deployed("default", "shop-orders", Some(BTreeMap::new()));
    if let Some(hash) = orders_expects {
        lock.record_expects(
            "default",
            "shop-orders",
            expects("shop.payment", "authorise", hash),
        );
    }
    lock
}

fn provides(svc: &str, hash: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(svc.to_string(), hash.to_string())])
}

fn worker_of(c: &str) -> String {
    c.replace('.', "-")
}

#[test]
fn a_callee_whose_contract_changed_under_a_live_caller_is_refused() {
    // The issue's reproduction: `authorise`'s parameter renamed, so the
    // new build provides `da0d725f3a004040` while live orders stamps the
    // old hash.
    let lock = live_shop(Some("febd15c2757b72e1"));
    let found = callee_contract_skews(
        "shop-payment",
        &provides("authorise", "da0d725f3a004040"),
        &lock,
        worker_of,
        "default",
    );
    assert_eq!(
        found,
        [CalleeSkew {
            caller: "shop-orders".into(),
            dependency: "shop.payment".into(),
            service: "authorise".into(),
            expected: "febd15c2757b72e1".into(),
            provided: "da0d725f3a004040".into(),
            compat: None,
        }]
    );
    let refusal = callee_contract_skew_refusal("default", "shop-payment", &found);
    assert!(refusal.contains("`shop-orders` calls shop.payment.authorise"));
    assert!(refusal.contains(CONTRACT_SKEW));
}

/// #2077 review: a caller this build still has is advised to deploy the
/// whole project, which moves it with the callee.
#[test]
fn a_built_caller_is_refused_with_the_whole_project_remedy() {
    let lock = live_shop(Some("febd15c2757b72e1"));
    let found = callee_contract_skews(
        "shop-payment",
        &provides("authorise", "da0d725f3a004040"),
        &lock,
        worker_of,
        "default",
    );
    let bindings = graph(&[("shop-orders", &["shop-payment"]), ("shop-payment", &[])]);
    let (built, orphaned) = split_orphaned_callers(found, &bindings);
    assert_eq!(built.len(), 1);
    assert!(orphaned.is_empty(), "{orphaned:?}");
    let refusal = callee_contract_skew_refusal("default", "shop-payment", &built);
    assert!(refusal.contains("Deploy the whole project (`bynk deploy`)"));
}

/// #2077 review: a caller of a context removed from the project is still
/// live in the ledger, and still refused — but a whole-project deploy
/// would neither move nor check it, so its refusal says to retire it (or
/// restore its context), never just to deploy the whole project.
#[test]
fn an_orphaned_caller_is_refused_with_the_orphan_remedy() {
    let mut lock = live_shop(Some("febd15c2757b72e1"));
    lock.record_deployed("staging", "shop-payment", Some(BTreeMap::new()));
    lock.record_deployed("staging", "shop-legacy", Some(BTreeMap::new()));
    lock.record_expects(
        "staging",
        "shop-legacy",
        expects("shop.payment", "authorise", "febd15c2757b72e1"),
    );
    let found = callee_contract_skews(
        "shop-payment",
        &provides("authorise", "da0d725f3a004040"),
        &lock,
        worker_of,
        "staging",
    );
    // This build has orders and payment; `shop-legacy` is gone.
    let bindings = graph(&[("shop-orders", &["shop-payment"]), ("shop-payment", &[])]);
    let (built, orphaned) = split_orphaned_callers(found, &bindings);
    assert!(built.is_empty(), "{built:?}");
    assert_eq!(orphaned.len(), 1);
    assert_eq!(orphaned[0].caller, "shop-legacy");
    let refusal = orphaned_caller_skew_refusal(
        "staging",
        "shop-payment",
        &orphaned,
        ("npx", &|c: &str| c.to_string()),
    );
    assert!(refusal.contains(CONTRACT_SKEW), "{refusal}");
    assert!(
        refusal.contains("`shop-legacy-staging` (orphaned) calls shop.payment.authorise"),
        "{refusal}"
    );
    assert!(
        refusal.contains("`npx wrangler delete --name shop-legacy-staging`")
            && refusal.contains("`[environments.staging.workers.shop-legacy]`")
            && refusal.contains("`bynk deploy --env staging`"),
        "{refusal}"
    );
}

#[test]
fn the_orphan_refusal_names_the_detected_managers_runner() {
    use bynk_driver::npm_install::PackageManager::{Bun, Npm, Pnpm, Yarn};
    for (manager, runner) in [
        (Npm, "npx"),
        (Pnpm, "pnpm dlx"),
        (Bun, "bunx"),
        (Yarn, "npx"),
    ] {
        let orphaned = vec![CalleeSkew {
            caller: "shop-legacy".to_string(),
            dependency: "shop.payment".to_string(),
            service: "authorise".to_string(),
            expected: "febd15c2757b72e1".to_string(),
            provided: "da0d725f3a004040".to_string(),
            compat: None,
        }];
        let refusal = orphaned_caller_skew_refusal(
            "staging",
            "shop-payment",
            &orphaned,
            (secrets::wrangler_runner(manager), &|c: &str| c.to_string()),
        );
        assert!(
            refusal.contains(&format!(
                "`{runner} wrangler delete --name shop-legacy-staging`"
            )),
            "{refusal}"
        );
    }
}

#[test]
fn a_callee_that_still_provides_the_live_hash_passes() {
    let lock = live_shop(Some("febd15c2757b72e1"));
    let found = callee_contract_skews(
        "shop-payment",
        &provides("authorise", "febd15c2757b72e1"),
        &lock,
        worker_of,
        "default",
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_service_a_live_caller_still_calls_but_the_callee_removed_is_refused() {
    let lock = live_shop(Some("febd15c2757b72e1"));
    let found = callee_contract_skews(
        "shop-payment",
        &BTreeMap::new(),
        &lock,
        worker_of,
        "default",
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].provided, "<absent>");
}

#[test]
fn a_pushed_worker_is_never_held_to_its_own_stale_record() {
    // The gate is a `--context` gate, as D4 is: `run` reaches it only for
    // a single selected context, so a whole-project run (which redeploys
    // the callers beside the callee) is never refused by it — the
    // binary-driven `deploy_env` test pins that. Here: a pushed caller's
    // own recorded `expects` is being replaced, so it is no finding even
    // when the pushed Worker's contract changed.
    let mut lock = live_shop(Some("febd15c2757b72e1"));
    lock.record_expects(
        "default",
        "shop-orders",
        expects("shop.orders", "place", "0000000000000000"),
    );
    let found = callee_contract_skews("shop-orders", &BTreeMap::new(), &lock, worker_of, "default");
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_caller_recorded_before_expects_is_not_refused_but_is_named_for_a_warning() {
    // An old lock: orders is deployed, but the ledger never recorded what
    // it expects. Silence is not a match, so no refusal; orders binds to
    // payment in this build, so it is named for the warning.
    let lock = live_shop(None);
    let found = callee_contract_skews(
        "shop-payment",
        &provides("authorise", "da0d725f3a004040"),
        &lock,
        worker_of,
        "default",
    );
    assert!(found.is_empty(), "{found:?}");
    let bindings = graph(&[("shop-orders", &["shop-payment"]), ("shop-payment", &[])]);
    assert_eq!(
        unrecorded_callers("shop-payment", &bindings, &lock, "default"),
        names(&["shop-orders"])
    );
    // A Worker that does not bind to payment is no caller of it.
    let unrelated = graph(&[("shop-orders", &[]), ("shop-payment", &[])]);
    assert!(unrecorded_callers("shop-payment", &unrelated, &lock, "default").is_empty());
    // And once orders' expectations are recorded, there is nothing to warn of.
    let recorded = live_shop(Some("febd15c2757b72e1"));
    assert!(unrecorded_callers("shop-payment", &bindings, &recorded, "default").is_empty());
}

#[test]
fn a_caller_that_expects_nothing_of_the_callee_is_not_a_finding() {
    let mut lock = live_shop(None);
    lock.record_expects("default", "shop-orders", BTreeMap::new());
    let found = callee_contract_skews(
        "shop-payment",
        &BTreeMap::new(),
        &lock,
        worker_of,
        "default",
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_caller_live_in_another_environment_is_not_this_environments_caller() {
    let lock = live_shop(Some("febd15c2757b72e1"));
    let found = callee_contract_skews(
        "shop-payment",
        &provides("authorise", "da0d725f3a004040"),
        &lock,
        worker_of,
        "staging",
    );
    assert!(found.is_empty(), "{found:?}");
}
// ---- #2485: classifying a skew -------------------------------------------

mod classified {
    use super::*;
    use bynk_check::contract_compat::{Field, Shape, Verdict};

    /// `charge(order: Order) -> { ok: Bool }`, with `extra` as additional
    /// fields of the response.
    fn charge(extra: &[(&str, Shape)]) -> ServiceShape {
        let mut fields = vec![Field {
            name: "ok".into(),
            ty: Shape::Base("Bool".into()),
            preds: Vec::new(),
            defaulted: false,
            renamed_from: Vec::new(),
        }];
        fields.extend(extra.iter().map(|(n, t)| Field {
            name: n.to_string(),
            ty: t.clone(),
            preds: Vec::new(),
            defaulted: false,
            renamed_from: Vec::new(),
        }));
        fields.sort_by_key(|f| f.name.clone());
        ServiceShape {
            name: "charge".into(),
            params: vec![("order".into(), Shape::Base("Int".into()))],
            ret: Shape::Record {
                name: "Receipt".into(),
                fields,
            },
        }
    }

    fn lock_providing(shape: &ServiceShape) -> DeployLock {
        let mut lock = DeployLock::default();
        lock.record_deployed(
            "default",
            "shop-payment",
            Some(BTreeMap::from([("charge".into(), shape.hash())])),
        );
        lock.record_shapes(
            BTreeMap::from([("charge".into(), shape.to_text())]),
            BTreeMap::new(),
        );
        lock
    }

    fn worker_of(dep: &str) -> String {
        dep.replace('.', "-")
    }

    #[test]
    fn a_caller_skew_with_both_shapes_is_classified() {
        let live = charge(&[]);
        let compiled = charge(&[("at", Shape::Base("Int".into()))]);
        let lock = lock_providing(&live);
        let expects = BTreeMap::from([(
            "shop.payment".to_string(),
            BTreeMap::from([("charge".to_string(), compiled.hash())]),
        )]);
        let mut skews = contract_skews(&expects, &lock, worker_of, "default");
        assert_eq!(skews.len(), 1);
        let shapes = BTreeMap::from([(
            "shop.payment".to_string(),
            BTreeMap::from([("charge".to_string(), compiled.to_text())]),
        )]);
        classify_contract_skews(&mut skews, &shapes, &lock, worker_of, "default");
        // The caller was built expecting an extra response field the live
        // callee does not send: it cannot read that answer.
        let c = skews[0].compat.as_ref().expect("classified");
        assert_eq!(c.verdict, Verdict::Breaking, "{c:#?}");
        let refusal = contract_skew_refusal("default", "shop-orders", &skews);
        assert!(refusal.contains("breaking response.at"), "{refusal}");
    }

    #[test]
    fn a_callee_skew_that_only_adds_a_response_field_is_compatible() {
        let old = charge(&[]);
        let new = charge(&[("at", Shape::Base("Int".into()))]);
        let mut lock = DeployLock::default();
        lock.record_deployed("default", "shop-orders", Some(BTreeMap::new()));
        lock.record_expects(
            "default",
            "shop-orders",
            BTreeMap::from([(
                "shop.payment".to_string(),
                BTreeMap::from([("charge".to_string(), old.hash())]),
            )]),
        );
        lock.record_shapes(
            BTreeMap::new(),
            BTreeMap::from([(
                "shop.payment".to_string(),
                BTreeMap::from([("charge".to_string(), old.to_text())]),
            )]),
        );
        let provides = BTreeMap::from([("charge".to_string(), new.hash())]);
        let mut skews =
            callee_contract_skews("shop-payment", &provides, &lock, worker_of, "default");
        assert_eq!(skews.len(), 1);
        classify_callee_skews(
            &mut skews,
            &BTreeMap::from([("charge".to_string(), new.to_text())]),
            &lock,
            "default",
        );
        let c = skews[0].compat.as_ref().expect("classified");
        assert_eq!(c.verdict, Verdict::Compatible, "{c:#?}");
        let refusal = callee_contract_skew_refusal("default", "shop-payment", &skews);
        assert!(refusal.contains("compatible response.at"), "{refusal}");
        assert!(
            refusal.contains("A compatible change can be accepted"),
            "{refusal}"
        );
    }

    // ---- #2554: accepting a compatible callee-ahead skew ----------------

    /// A live `shop-orders` compiled against `old`, and the callee's new
    /// build providing `new`: the one callee-ahead skew, classified.
    fn callee_skew(old: &ServiceShape, new: &ServiceShape) -> (DeployLock, Vec<CalleeSkew>) {
        let mut lock = DeployLock::default();
        lock.record_deployed("default", "shop-orders", Some(BTreeMap::new()));
        lock.record_expects(
            "default",
            "shop-orders",
            BTreeMap::from([(
                "shop.payment".to_string(),
                BTreeMap::from([("charge".to_string(), old.hash())]),
            )]),
        );
        lock.record_shapes(
            BTreeMap::new(),
            BTreeMap::from([(
                "shop.payment".to_string(),
                BTreeMap::from([("charge".to_string(), old.to_text())]),
            )]),
        );
        let provides = BTreeMap::from([("charge".to_string(), new.hash())]);
        let mut skews =
            callee_contract_skews("shop-payment", &provides, &lock, worker_of, "default");
        classify_callee_skews(
            &mut skews,
            &BTreeMap::from([("charge".to_string(), new.to_text())]),
            &lock,
            "default",
        );
        (lock, skews)
    }

    #[test]
    fn a_compatible_skew_is_accepted_only_once_the_build_carries_its_hash() {
        let old = charge(&[]);
        let new = charge(&[("at", Shape::Base("Int".into()))]);
        let (lock, skews) = callee_skew(&old, &new);

        // Before the lock is recorded the build accepts nothing: the skew
        // is refused, and the shape to record is the caller's.
        let none = BTreeMap::new();
        let wanted = shapes_to_accept(&skews, &none, &lock, "default");
        assert_eq!(
            wanted,
            [(
                "shop.payment".to_string(),
                "charge".to_string(),
                old.hash(),
                old.to_text()
            )]
        );
        let (accepted, refused) = partition_accepted(skews.clone(), &none);
        assert!((accepted.len(), refused.len()) == (0, 1));

        // Once the rebuilt callee lists the hash, it is answered, and
        // nothing more needs recording.
        let carries = BTreeMap::from([("charge".to_string(), vec![old.hash()])]);
        assert!(shapes_to_accept(&skews, &carries, &lock, "default").is_empty());
        let (accepted, refused) = partition_accepted(skews, &carries);
        assert!((accepted.len(), refused.len()) == (1, 0));
    }

    #[test]
    fn a_breaking_skew_is_never_accepted_whatever_the_build_carries() {
        let old = charge(&[("at", Shape::Base("Int".into()))]);
        let new = charge(&[]);
        let (lock, skews) = callee_skew(&old, &new);
        assert_eq!(skews[0].compat.as_ref().unwrap().verdict, Verdict::Breaking);
        // Even if a hand-edited lock listed the hash, the verdict stands.
        let carries = BTreeMap::from([("charge".to_string(), vec![old.hash()])]);
        assert!(shapes_to_accept(&skews, &carries, &lock, "default").is_empty());
        let (accepted, refused) = partition_accepted(skews, &carries);
        assert!((accepted.len(), refused.len()) == (0, 1));
    }

    #[test]
    fn an_unclassified_skew_is_never_accepted() {
        let old = charge(&[]);
        let new = charge(&[("at", Shape::Base("Int".into()))]);
        let (lock, mut skews) = callee_skew(&old, &new);
        skews[0].compat = None;
        let carries = BTreeMap::from([("charge".to_string(), vec![old.hash()])]);
        assert!(shapes_to_accept(&skews, &carries, &lock, "default").is_empty());
        assert!(partition_accepted(skews, &carries).0.is_empty());
    }

    #[test]
    fn the_notice_says_what_was_recorded_and_what_a_dry_run_did_not() {
        let old = charge(&[]);
        let new = charge(&[("at", Shape::Base("Int".into()))]);
        let (_, skews) = callee_skew(&old, &new);
        let real = accepted_skew_notice("default", "shop-payment", &skews, true, false);
        assert!(
            real.contains("will also answer 1 live caller contract that is compatible"),
            "{real}"
        );
        assert!(
            real.contains("`shop-orders` calls shop.payment.charge"),
            "{real}"
        );
        assert!(real.contains("Recorded in bynk.contracts.lock"), "{real}");
        let dry = accepted_skew_notice("default", "shop-payment", &skews, false, true);
        assert!(dry.contains("Nothing was written"), "{dry}");
        assert!(!dry.contains("Recorded in"), "{dry}");
    }

    #[test]
    fn a_caller_ahead_of_its_callee_is_told_to_deploy_the_callee_first() {
        // The new caller expects the old contract; the live callee already
        // sends more: compatible for the caller, yet the callee still
        // refuses a hash it does not know.
        let caller = charge(&[]);
        let live = charge(&[("at", Shape::Base("Int".into()))]);
        let lock = lock_providing(&live);
        let expects = BTreeMap::from([(
            "shop.payment".to_string(),
            BTreeMap::from([("charge".to_string(), caller.hash())]),
        )]);
        let mut skews = contract_skews(&expects, &lock, worker_of, "default");
        classify_contract_skews(
            &mut skews,
            &BTreeMap::from([(
                "shop.payment".to_string(),
                BTreeMap::from([("charge".to_string(), caller.to_text())]),
            )]),
            &lock,
            worker_of,
            "default",
        );
        assert_eq!(
            skews[0].compat.as_ref().unwrap().verdict,
            Verdict::Compatible
        );
        let refusal = contract_skew_refusal("default", "shop-orders", &skews);
        assert!(
            refusal.contains("A compatible change is still refused here"),
            "{refusal}"
        );
        assert!(
            refusal.contains("Deploy `shop.payment` ahead of this caller"),
            "{refusal}"
        );
    }

    #[test]
    fn the_lock_entries_nothing_live_needs_are_reported() {
        let old = charge(&[]);
        let newer = charge(&[("at", Shape::Base("Int".into()))]);
        let unused_one = charge(&[("by", Shape::Base("Int".into()))]);
        let (lock, _) = callee_skew(&old, &newer);
        let mut contracts = bynk_project::contracts_lock::ContractsLock::new();
        contracts.accept("shop.payment", "charge", &old.to_text());
        contracts.accept("shop.payment", "charge", &unused_one.to_text());
        let unused = unused_accepted(
            &contracts,
            ("shop-payment", &|c: &str| c.replace('.', "-")),
            &lock,
            "default",
        );
        assert_eq!(
            unused,
            [(
                "shop.payment".to_string(),
                "charge".to_string(),
                unused_one.hash()
            )],
            "the contract shop-orders was compiled against is still needed"
        );
        assert!(
            unused_accepted(
                &contracts,
                ("shop-orders", &|c: &str| c.replace('.', "-")),
                &lock,
                "default"
            )
            .is_empty()
        );
        assert!(unused_accepted_notice(&unused).contains("shop.payment.charge"));
    }

    #[test]
    fn a_mixed_run_accepts_the_compatible_callers_and_refuses_the_rest() {
        // Two live callers of one callee: `shop-orders` on a contract the
        // new build stays compatible with, `shop-audit` on one it breaks.
        let compatible_old = charge(&[]);
        let breaking_old = charge(&[("by", Shape::Base("Int".into()))]);
        let new = charge(&[("at", Shape::Base("Int".into()))]);
        let mut lock = DeployLock::default();
        for (caller, old) in [
            ("shop-orders", &compatible_old),
            ("shop-audit", &breaking_old),
        ] {
            lock.record_deployed("default", caller, Some(BTreeMap::new()));
            lock.record_expects(
                "default",
                caller,
                BTreeMap::from([(
                    "shop.payment".to_string(),
                    BTreeMap::from([("charge".to_string(), old.hash())]),
                )]),
            );
            lock.record_shapes(
                BTreeMap::new(),
                BTreeMap::from([(
                    "shop.payment".to_string(),
                    BTreeMap::from([("charge".to_string(), old.to_text())]),
                )]),
            );
        }
        let provides = BTreeMap::from([("charge".to_string(), new.hash())]);
        let mut skews =
            callee_contract_skews("shop-payment", &provides, &lock, worker_of, "default");
        classify_callee_skews(
            &mut skews,
            &BTreeMap::from([("charge".to_string(), new.to_text())]),
            &lock,
            "default",
        );
        assert_eq!(skews.len(), 2);

        // Only the compatible caller's contract is worth recording.
        let none = BTreeMap::new();
        let wanted = shapes_to_accept(&skews, &none, &lock, "default");
        assert_eq!(
            wanted.iter().map(|w| w.2.as_str()).collect::<Vec<_>>(),
            [compatible_old.hash().as_str()]
        );

        // With the build carrying exactly that hash, one is answered and the
        // breaking one is still refused.
        let carries = BTreeMap::from([("charge".to_string(), vec![compatible_old.hash()])]);
        let (accepted, refused) = partition_accepted(skews, &carries);
        assert_eq!(
            accepted
                .iter()
                .map(|s| s.caller.as_str())
                .collect::<Vec<_>>(),
            ["shop-orders"]
        );
        assert_eq!(
            refused
                .iter()
                .map(|s| s.caller.as_str())
                .collect::<Vec<_>>(),
            ["shop-audit"]
        );
    }

    #[test]
    fn a_skew_whose_shapes_are_equal_is_not_accepted() {
        // Different hashes but the same structure cannot happen for a real
        // build; if a ledger ever says so, the gate refuses rather than
        // guess. `Unchanged` is not `Compatible`.
        let shape = charge(&[]);
        let (lock, mut skews) = callee_skew(&shape, &charge(&[("at", Shape::Base("Int".into()))]));
        skews[0].compat = Some(check_call(&shape, &shape));
        assert_eq!(
            skews[0].compat.as_ref().unwrap().verdict,
            Verdict::Unchanged
        );
        let carries = BTreeMap::from([("charge".to_string(), vec![shape.hash()])]);
        assert!(shapes_to_accept(&skews, &carries, &lock, "default").is_empty());
        assert!(partition_accepted(skews, &carries).0.is_empty());
    }

    #[test]
    fn a_missing_or_drifted_shape_leaves_the_skew_unclassified() {
        let live = charge(&[]);
        let compiled = charge(&[("at", Shape::Base("Int".into()))]);
        let lock = lock_providing(&live);
        let expects = BTreeMap::from([(
            "shop.payment".to_string(),
            BTreeMap::from([("charge".to_string(), compiled.hash())]),
        )]);
        // No shapes from the build (an older compiler).
        let mut skews = contract_skews(&expects, &lock, worker_of, "default");
        classify_contract_skews(&mut skews, &BTreeMap::new(), &lock, worker_of, "default");
        assert_eq!(skews[0].compat, None);
        // A shape that does not hash to the hash it sits beside.
        let mut skews = contract_skews(&expects, &lock, worker_of, "default");
        let wrong = BTreeMap::from([(
            "shop.payment".to_string(),
            BTreeMap::from([("charge".to_string(), live.to_text())]),
        )]);
        classify_contract_skews(&mut skews, &wrong, &lock, worker_of, "default");
        assert_eq!(skews[0].compat, None);
        // A ledger holding only hashes.
        let mut hashes_only = DeployLock::default();
        hashes_only.record_deployed(
            "default",
            "shop-payment",
            Some(BTreeMap::from([("charge".into(), live.hash())])),
        );
        let mut skews = contract_skews(&expects, &hashes_only, worker_of, "default");
        let shapes = BTreeMap::from([(
            "shop.payment".to_string(),
            BTreeMap::from([("charge".to_string(), compiled.to_text())]),
        )]);
        classify_contract_skews(&mut skews, &shapes, &hashes_only, worker_of, "default");
        assert_eq!(skews[0].compat, None);
        let refusal = contract_skew_refusal("default", "shop-orders", &skews);
        assert!(!refusal.contains("breaking") && !refusal.contains("compatible"));
    }
}

/// #3941 decision H, #3943: the constants' lines, and what a named environment
/// shares with `default`, in the text plan and the JSON one.
mod env_constants {
    use super::super::run::env_constant_lines;
    use super::super::shared::{
        SharedWithDefault, shared_bindings, shared_constants, strict_refusal,
    };
    use super::*;
    use bynk_check::worker_bindings::{BindingSource, WorkerBinding};
    use bynk_project::vars::{ResolvedConst, ValueSource};

    fn fact(constant: &str, source: ValueSource) -> ResolvedConst {
        ResolvedConst {
            constant: constant.to_string(),
            variable: constant.to_uppercase(),
            value: "\"v\"".to_string(),
            source,
        }
    }

    fn bindings(list: Vec<WorkerBinding>) -> BTreeMap<String, Vec<WorkerBinding>> {
        BTreeMap::from([("shop.billing".to_string(), list)])
    }

    fn service(name: &str, worker: &str) -> WorkerBinding {
        WorkerBinding {
            name: name.to_string(),
            source: BindingSource::ForeignService {
                capability: "Billing".into(),
                worker: worker.into(),
            },
        }
    }

    fn email(name: &str, to: Option<&str>, recipients: &[&str]) -> WorkerBinding {
        WorkerBinding {
            name: name.to_string(),
            source: BindingSource::Email {
                capability: "Alerts".into(),
                to: to.map(str::to_string),
                allowed_recipients: recipients.iter().map(|s| s.to_string()).collect(),
                allowed_senders: Vec::new(),
            },
        }
    }

    #[test]
    fn no_constants_print_no_lines_and_one_per_constant_otherwise() {
        assert!(env_constant_lines(&[], "staging").is_empty());
        let facts = [
            fact("Origin", ValueSource::Vars),
            fact("Lines", ValueSource::Default),
        ];
        let lines = env_constant_lines(&facts, "staging");
        assert_eq!(lines.len(), 3, "a header and one line each: {lines:?}");
        assert!(lines[0].contains("`staging`"), "{lines:?}");
        // The empty name `DeployOptions::default()` carries is `default` too.
        assert!(env_constant_lines(&facts, "")[0].contains("`default`"));
    }

    #[test]
    fn a_named_environment_shares_the_constants_it_leaves_to_vars_or_a_default() {
        let facts = [
            fact("Origin", ValueSource::EnvVars("staging".into())),
            fact("Billing", ValueSource::Vars),
            fact("Lines", ValueSource::Default),
            // Another environment's own table is not staging's.
            fact("Region", ValueSource::EnvVars("prod".into())),
        ];
        let names: Vec<_> = shared_constants(&facts, "staging")
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["Billing", "Lines", "Region"]);
        // `default` shares nothing with itself.
        assert!(shared_constants(&facts, "default").is_empty());
    }

    #[test]
    fn a_foreign_service_and_email_values_equal_to_defaults_are_shared() {
        let default = bindings(vec![
            service("SERVICE_BILLING", "legacy-billing"),
            service("SERVICE_AUDIT", "audit"),
            service("SERVICE_CORE", "core"),
            email(
                "EMAIL_ALERTS",
                Some("oncall@shop.example"),
                &["a@shop.example"],
            ),
        ]);
        let staging = bindings(vec![
            // Equal and foreign: shared.
            service("SERVICE_BILLING", "legacy-billing"),
            // Its own value: not shared.
            service("SERVICE_AUDIT", "audit-staging"),
            // Equal but the build's own Worker: a project edge, named apart per environment.
            service("SERVICE_CORE", "core"),
            email(
                "EMAIL_ALERTS",
                Some("oncall@shop.example"),
                &["a@shop.example"],
            ),
        ]);
        // `core` is a Worker this build makes; the others are foreign.
        let own = BTreeSet::from(["core".to_string()]);
        let shared = shared_bindings(&staging, &default, &own);
        let found: Vec<(&str, &str)> = shared.iter().map(|s| (s.kind, s.name.as_str())).collect();
        assert_eq!(
            found,
            [
                ("service", "SERVICE_BILLING"),
                ("email_to", "EMAIL_ALERTS"),
                ("email_allowed_recipients", "EMAIL_ALERTS"),
            ]
        );
        assert_eq!(shared[0].value, "\"legacy-billing\"");
        // Its own address, and an unpinned `Email`, share nothing.
        let own_addr = bindings(vec![email(
            "EMAIL_ALERTS",
            Some("qa@shop.example"),
            &["q@shop.example"],
        )]);
        assert!(shared_bindings(&own_addr, &default, &own).is_empty());
        let open = bindings(vec![email("EMAIL_ALERTS", None, &[])]);
        let default_open = bindings(vec![email("EMAIL_ALERTS", None, &[])]);
        assert!(shared_bindings(&open, &default_open, &own).is_empty());
    }

    #[test]
    fn a_binding_name_two_contexts_share_is_judged_per_context() {
        use super::super::shared::has_comparable_bindings;
        // Context A reaches a Worker outside the build; context B reaches the
        // build's own `core` Worker, through a binding of the same name.
        let both = |billing: &str| {
            BTreeMap::from([
                (
                    "shop.a".to_string(),
                    vec![service("SERVICE_BILLING", billing)],
                ),
                (
                    "shop.b".to_string(),
                    vec![service("SERVICE_BILLING", "core")],
                ),
            ])
        };
        let own = BTreeSet::from(["core".to_string()]);
        let shared = shared_bindings(&both("legacy-billing"), &both("legacy-billing"), &own);
        let found: Vec<(&str, &str)> = shared.iter().map(|s| (s.kind, s.value.as_str())).collect();
        assert_eq!(
            found,
            [("service", "\"legacy-billing\"")],
            "only the foreign one: {shared:?}"
        );
        // Nothing comparable means `default` need not be built.
        let edges_only = BTreeMap::from([(
            "shop.b".to_string(),
            vec![service("SERVICE_BILLING", "core")],
        )]);
        assert!(!has_comparable_bindings(&edges_only, &own));
        assert!(has_comparable_bindings(&both("legacy-billing"), &own));
        // An open `Email` (no `@to`, no `@allowedRecipients`) can never be shared, so it
        // is not worth building `default` for; one with a value that could match is.
        let open = bindings(vec![email("EMAIL_ALERTS", None, &[])]);
        assert!(!has_comparable_bindings(&open, &own));
        let pinned = bindings(vec![email("EMAIL_ALERTS", Some("a@shop.example"), &[])]);
        assert!(has_comparable_bindings(&pinned, &own));
        let allowed = bindings(vec![email("EMAIL_ALERTS", None, &["a@shop.example"])]);
        assert!(has_comparable_bindings(&allowed, &own));
        assert!(!has_comparable_bindings(&BTreeMap::new(), &own));
    }

    #[test]
    fn an_unbuildable_default_is_said_and_a_strict_run_refuses() {
        use super::super::shared::comparison_skipped;
        let cause = "bynk.env.missing: `ORIGIN` has no value in the `default` environment";
        let (note, refuse) = comparison_skipped("staging", false, cause);
        assert!(
            !refuse && note.starts_with("bynk: note:") && note.contains("`default`"),
            "{note}"
        );
        let (error, refuse) = comparison_skipped("staging", true, cause);
        assert!(
            refuse && error.starts_with("bynk: error:") && error.contains("--strict-environments"),
            "{error}"
        );
        // Both say why `default` failed and what to do about it.
        for message in [&note, &error] {
            assert!(message.contains(cause), "{message}");
            assert!(message.contains("required variable"), "{message}");
            assert!(message.contains("[env.default.vars]"), "{message}");
        }
    }

    #[test]
    fn the_refusal_names_each_binding_once() {
        let both = |kind| SharedWithDefault {
            kind,
            name: "EMAIL_ALERTS".into(),
            value: "\"x\"".into(),
            variable: None,
        };
        let refusal = strict_refusal(
            &[both("email_to"), both("email_allowed_recipients")],
            "staging",
        )
        .unwrap();
        assert!(refusal.contains("shares EMAIL_ALERTS with"), "{refusal}");
        assert!(!refusal.contains("EMAIL_ALERTS, EMAIL_ALERTS"), "{refusal}");
    }

    #[test]
    fn a_value_the_environment_sets_itself_records_the_sharing_as_deliberate() {
        use super::super::shared::without_deliberate;
        let shared = |kind, name: &str, value: &str| SharedWithDefault {
            kind,
            name: name.into(),
            value: value.into(),
            variable: None,
        };
        let items = vec![
            shared("service", "SERVICE_BILLING", "\"legacy-billing\""),
            shared("service", "SERVICE_AUDIT", "\"audit\""),
            shared("env_constant", "Origin", "\"https://app\""),
        ];
        // `Billing` is set in `[env.staging.vars]` to the value `default` has.
        let facts = [
            fact_with(
                "BillingWorker",
                "\"legacy-billing\"",
                ValueSource::EnvVars("staging".into()),
            ),
            fact_with("AuditWorker", "\"audit\"", ValueSource::Vars),
        ];
        let kept = without_deliberate(items, &facts, "staging");
        let names: Vec<_> = kept.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["SERVICE_AUDIT", "Origin"]);
    }

    fn fact_with(constant: &str, value: &str, source: ValueSource) -> ResolvedConst {
        ResolvedConst {
            constant: constant.to_string(),
            variable: constant.to_uppercase(),
            value: value.to_string(),
            source,
        }
    }

    #[test]
    fn strict_environments_refuses_only_a_non_empty_set() {
        assert_eq!(strict_refusal(&[], "staging"), None);
        let shared = [SharedWithDefault {
            kind: "service",
            name: "SERVICE_BILLING".into(),
            value: "\"legacy-billing\"".into(),
            variable: None,
        }];
        let refusal = strict_refusal(&shared, "staging").unwrap();
        assert!(refusal.starts_with("bynk: error:"), "{refusal}");
        assert!(refusal.contains("SERVICE_BILLING") && refusal.contains("[env.staging.vars]"));
    }

    #[test]
    fn the_plan_lists_the_sharing_in_text_and_json_and_only_when_there_is_some() {
        let order = names(&["shop"]);
        let declared = project(vec![("shop", Resources::default())]);
        let plain = plan_of(&order, &declared, &DeployLock::default());
        let text = plan_report(&plain, DeployFormat::Short);
        let json = plan_report(&plain, DeployFormat::Json);
        assert!(!text.contains("shared with default"), "{text}");
        assert!(!json.contains("shared_with_default"), "{json}");
        let shared = vec![
            SharedWithDefault {
                kind: "service",
                name: "SERVICE_BILLING".into(),
                value: "\"legacy-billing\"".into(),
                variable: None,
            },
            SharedWithDefault {
                kind: "env_constant",
                name: "Origin".into(),
                value: "\"https://app\"".into(),
                variable: Some("APP_ORIGIN".into()),
            },
        ];
        let plan = plan_of(&order, &declared, &DeployLock::default()).with_shared(shared);
        let text = plan_report(&plan, DeployFormat::Short);
        assert!(
            text.contains("shared with default: SERVICE_BILLING → \"legacy-billing\"\n"),
            "{text}"
        );
        assert!(
            text.contains("shared with default: Origin → \"https://app\" (APP_ORIGIN unset for "),
            "{text}"
        );
        let json = plan_report(&plan, DeployFormat::Json);
        assert!(json.contains("\"shared_with_default\""), "{json}");
        assert!(json.contains("\"kind\": \"service\""), "{json}");
        assert!(json.contains("\"variable\": \"APP_ORIGIN\""), "{json}");
    }
}

// ---- 1D.4a (#4056 Decision E): KV's drift read without credentials ----

/// A plan that reuses a recorded namespace, with no credentials for the drift read, says the
/// check was skipped and names both variables; with them, or on a `--dry-run`, or with nothing
/// to reuse, it says nothing.
#[test]
fn a_skipped_kv_drift_check_is_noted_with_both_variables() {
    let order = names(&["api"]);
    let declared = project(vec![("api", Resources::default().needs_kv())]);
    let recorded = with_kv(DeployLock::default(), "api");
    let missing = || {
        Err(crate::cloudflare::CloudflareError::Credentials(
            "set CLOUDFLARE_API_TOKEN to create or delete the account's KV namespaces: a token and the account it belongs to".into(),
        ))
    };
    let plan = plan_of(&order, &declared, &recorded).noting_unchecked_kv_with(true, missing);
    let notes = plan.account_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].starts_with(
            "bynk: note: the KV drift check was skipped because CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID are not both set"
        ),
        "{}",
        notes[0]
    );
    assert!(
        notes[0].ends_with("set both, the token with \"Workers KV Storage: Edit\", to check it"),
        "{}",
        notes[0]
    );
    // It speaks of the listing it skipped, never of a create or delete.
    assert!(!notes[0].contains("create or delete"), "{}", notes[0]);
    let set = plan_of(&order, &declared, &recorded).noting_unchecked_kv_with(true, || Ok(()));
    assert!(set.account_notes().is_empty());
    let dry = plan_of(&order, &declared, &recorded).noting_unchecked_kv_with(false, missing);
    assert!(dry.account_notes().is_empty(), "a --dry-run reads nothing");
    let creates =
        plan_of(&order, &declared, &DeployLock::default()).noting_unchecked_kv_with(true, missing);
    assert!(
        creates.account_notes().is_empty(),
        "a create is the pre-flight's to refuse, not a note"
    );
}

// ---- #3898 (3c): event delivery's note ----

/// A plan with an event subscriber carries the Workers Free note once; one without does not.
#[test]
fn a_plan_with_event_subscribers_notes_what_workers_free_allows() {
    let order = vec!["ledger".to_string(), "order".to_string()];
    let subscribed = project(vec![
        (
            "ledger",
            Resources::default().event_queues(&["bynk-ev-shop-ledger-a-0123abcd"]),
        ),
        ("order", Resources::default()),
    ]);
    let plan =
        plan_of(&order, &subscribed, &DeployLock::default()).noting_free_plan_event_delivery();
    let notes = plan.account_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].starts_with("bynk: note: on Workers Free"),
        "{}",
        notes[0]
    );
    let plain = project(vec![
        ("ledger", Resources::default()),
        ("order", Resources::default()),
    ]);
    let plan = plan_of(&order, &plain, &DeployLock::default()).noting_free_plan_event_delivery();
    assert!(plan.account_notes().is_empty());
}

// ---- #4683: a kept Worker lets go of a queue it no longer consumes ----

/// A Worker whose last push consumed `jobs` and `mail`, and whose source now consumes `mail`
/// alone, is planned to detach from `jobs` before its redeploy, with or without `--prune`, from
/// the ledger alone. With no record of what it consumed the plan cannot tell, and says nothing
/// (the push asks the account); a first deploy has nothing to detach.
#[test]
fn a_kept_worker_that_stops_consuming_a_queue_is_planned_to_detach_first() {
    let order = names(&["shop"]);
    let declared = project(vec![("shop", Resources::default().consumes(&["mail"]))]);
    let mut lock = DeployLock::default();
    lock.record_deployed("staging", "shop", None);
    lock.environments
        .get_mut("staging")
        .unwrap()
        .record_consumes("shop", ["jobs", "mail"].map(String::from).into());
    let plan = derive_plan(
        &order,
        &declared,
        &lock,
        &SecretSource::default(),
        false,
        "staging",
    );
    let text = plan_report(&plan, DeployFormat::Short);
    assert!(
        text.contains("consumer detach jobs-staging from shop-staging\nredeploy shop-staging\n"),
        "{text}"
    );
    assert!(!text.contains("detach mail"), "{text}");
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["consumer_detaches"],
        serde_json::json!([{"queue": "jobs-staging", "worker": "shop-staging"}])
    );

    // No record of what it consumed: no line, and no field.
    let mut unrecorded = DeployLock::default();
    unrecorded.record_deployed("default", "shop", None);
    let plan = plan_of(&order, &declared, &unrecorded);
    assert!(plan.contexts[0].consumer_detaches.is_empty());
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert!(
        json["contexts"][0].get("consumer_detaches").is_none(),
        "{json}"
    );

    // A first deploy has no consumer to detach.
    let plan = plan_of(&order, &declared, &DeployLock::default());
    assert!(plan.contexts[0].consumer_detaches.is_empty());
}

// #3898 (4a): the cut-over's refusal. A publisher must not be
// deployed on its own while a subscriber has no recorded consumer for the queue it sends to.
fn queue_publisher(sends: &[(&str, &str)]) -> Resources {
    Resources {
        event_sends: sends
            .iter()
            .map(|(subscriber, queue)| crate::deploy::declared::EventSend {
                subscriber: subscriber.to_string(),
                queue: queue.to_string(),
                guard: None,
            })
            .collect(),
        ..Resources::default()
    }
}

fn consumed(queues: &[&str]) -> BTreeSet<String> {
    queues.iter().map(|q| q.to_string()).collect()
}

// #3898 slice 5c: an agent move's receiving Worker publishes the moved agent's events, so it is a
// publisher like any other: deployed alone, it is refused while a subscriber has no recorded consumer
// for the queue it sends to. A moved agent's outbox rows travel with its namespace and are delivered by
// the receiver, so the receiver must hold the producer bindings; they come from its own build, and
// this gate is what stops it going live before the queues have consumers.
#[test]
fn a_move_receiver_that_publishes_is_held_to_the_event_queue_gate() {
    let resources = BTreeMap::from([
        (
            "receiver".to_string(),
            queue_publisher(&[("ledger", "bynk-ev-a")]),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    let unready = gates::unready_event_subscribers(
        "receiver",
        &["receiver".to_string()],
        &resources,
        &DeployLock::default(),
        "default",
    );
    assert_eq!(unready, vec!["ledger".to_string()]);
}

#[test]
fn a_queue_publisher_alone_is_refused_while_a_subscriber_has_no_consumer() {
    let resources = BTreeMap::from([
        (
            "shop".to_string(),
            queue_publisher(&[("ledger", "bynk-ev-a")]),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    let unready = gates::unready_event_subscribers(
        "shop",
        &["shop".to_string()],
        &resources,
        &DeployLock::default(),
        "default",
    );
    assert_eq!(unready, ["ledger"]);
    let text = event_subscribers_not_ready_refusal("default", "shop", &unready);
    assert!(text.contains("`shop` sends its events to the queues of `ledger`"));
    assert!(text.contains("24 hours on Workers Free") && text.contains("`--force`"));
}

#[test]
fn a_recorded_consumer_and_a_whole_deploy_are_not_refused() {
    let resources = BTreeMap::from([
        (
            "shop".to_string(),
            queue_publisher(&[("ledger", "bynk-ev-a")]),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    let mut lock = DeployLock::default();
    lock.record_event_consumer("default", "ledger", consumed(&["bynk-ev-a"]));
    let only_shop = ["shop".to_string()];
    assert!(
        gates::unready_event_subscribers("shop", &only_shop, &resources, &lock, "default")
            .is_empty()
    );
    // Another environment has no record.
    assert_eq!(
        gates::unready_event_subscribers("shop", &only_shop, &resources, &lock, "staging"),
        ["ledger"]
    );
    // The subscriber in the same run is not "outside" it.
    let both = ["shop".to_string(), "ledger".to_string()];
    assert!(
        gates::unready_event_subscribers(
            "shop",
            &both,
            &resources,
            &DeployLock::default(),
            "default"
        )
        .is_empty()
    );
}

/// A Worker that already consumes one subscribing service's queue and gains a second is not ready
/// for the second until it is pushed: the record is per queue, not per Worker.
#[test]
fn a_subscriber_that_gains_a_second_service_is_unready_for_its_queue() {
    let resources = BTreeMap::from([(
        "shop".to_string(),
        queue_publisher(&[("ledger", "bynk-ev-a"), ("ledger", "bynk-ev-b")]),
    )]);
    let mut lock = DeployLock::default();
    lock.record_event_consumer("default", "ledger", consumed(&["bynk-ev-a"]));
    assert_eq!(
        gates::unready_event_subscribers(
            "shop",
            &["shop".to_string()],
            &resources,
            &lock,
            "default"
        ),
        ["ledger"]
    );
    lock.record_event_consumer("default", "ledger", consumed(&["bynk-ev-a", "bynk-ev-b"]));
    assert!(
        gates::unready_event_subscribers(
            "shop",
            &["shop".to_string()],
            &resources,
            &lock,
            "default"
        )
        .is_empty()
    );
}

#[test]
fn the_event_consumer_record_follows_the_last_push() {
    let mut lock = DeployLock::default();
    assert!(!lock.consumes_event_queue("default", "ledger", "bynk-ev-a"));
    lock.record_event_consumer("default", "ledger", consumed(&["bynk-ev-a"]));
    assert!(lock.consumes_event_queue("default", "ledger", "bynk-ev-a"));
    lock.record_event_consumer("default", "ledger", consumed(&[]));
    assert!(!lock.consumes_event_queue("default", "ledger", "bynk-ev-a"));
}

/// The ledger learns what a push consumed from the Worker's read declarations, as `run` records it.
#[test]
fn a_push_records_the_event_queues_the_worker_consumed() {
    let mut lock = DeployLock::default();
    let pushed = Resources {
        consumed_event_queues: consumed(&["bynk-ev-a"]),
        ..Resources::default()
    };
    run::record_pushed_tombstones(&mut lock, "default", "ledger", &pushed);
    assert!(lock.consumes_event_queue("default", "ledger", "bynk-ev-a"));
    run::record_pushed_tombstones(&mut lock, "default", "ledger", &Resources::default());
    assert!(!lock.consumes_event_queue("default", "ledger", "bynk-ev-a"));
}

/// `context_gate` itself: refuses with its code and the unready subscribers, and under `--force`
/// goes on (to the next check, which fails here only because the test has no build on disk).
#[test]
fn the_context_gate_refuses_an_unready_queue_publisher_and_force_passes_it_on() {
    let resources = BTreeMap::from([
        (
            "shop".to_string(),
            queue_publisher(&[("ledger", "bynk-ev-a")]),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    let (graph, lock) = (BTreeMap::new(), DeployLock::default());
    let root = std::env::temp_dir().join("bynk-event-gate-nowhere");
    let groups = GroupNames::of(&root);
    let selected = ["shop".to_string()];
    let run_gate = |force: bool| {
        let opts = DeployOptions {
            environment: "default".to_string(),
            context: Some("shop".to_string()),
            force,
            ..DeployOptions::default()
        };
        gates::context_gate(
            &gates::ContextGate {
                opts: &opts,
                project_root: &root,
                build_dir: &root,
                workers_dir: &root,
                graph: &graph,
                groups: &groups,
                lock: &lock,
                resources: &resources,
                runner: "npx",
            },
            &selected,
        )
    };
    let refused = run_gate(false).expect_err("an unready subscriber refuses");
    assert_eq!(refused.refusals[0].code, code::EVENT_SUBSCRIBER_NOT_READY);
    assert_eq!(
        refused.refusals[0].subject["subscribers"],
        serde_json::json!(["ledger"])
    );
    // The message names the exact command that makes each subscriber ready.
    let text = super::messages::event_subscribers_not_ready_refusal(
        "default",
        "shop",
        &["ledger".to_string()],
    );
    assert!(text.contains("`bynk deploy --context ledger`"), "{text}");
    // `--force` is not this refusal: the gate goes on to its next checks.
    if let Err(forced) = run_gate(true) {
        assert_ne!(forced.refusals[0].code, code::EVENT_SUBSCRIBER_NOT_READY);
    }
}

/// #5286: `context_gate` itself refuses a plain deploy over an open split, and says it as a coded
/// line, `bynk: error: bynk.split.open: …`, not the message alone.
#[test]
fn the_context_gate_says_a_plain_deploy_over_an_open_split_with_its_code() {
    let resources = BTreeMap::from([("shop-orders".to_string(), Resources::default())]);
    let graph = BTreeMap::new();
    let mut lock = DeployLock::default();
    lock.record_split(
        "default",
        "shop-orders",
        crate::deploy::ledger::SplitRecord {
            stable: "9b1c0000aaaa".into(),
            candidate: "4e7a".into(),
            percentage: 10,
            ..Default::default()
        },
    );
    let root = std::env::temp_dir().join("bynk-split-open-gate-nowhere");
    let groups = GroupNames::of(&root);
    let selected = ["shop-orders".to_string()];
    let opts = DeployOptions {
        environment: "default".to_string(),
        ..DeployOptions::default()
    };
    let stop = gates::context_gate(
        &gates::ContextGate {
            opts: &opts,
            project_root: &root,
            build_dir: &root,
            workers_dir: &root,
            graph: &graph,
            groups: &groups,
            lock: &lock,
            resources: &resources,
            runner: "npx",
        },
        &selected,
    )
    .expect_err("an open split refuses a plain deploy");
    assert_eq!(stop.refusals[0].code, "bynk.split.open");
    let said = stop.said.expect("the gate prints its refusal");
    assert!(
        said.starts_with("bynk: error: bynk.split.open: a gradual deployment is open for"),
        "{said}"
    );
    assert!(said.contains("`--promote` it"), "{said}");
}

/// #5285 (D9): a plain deploy over an open split that also sets a secret the Worker declares or reads says
/// two coded lines, `bynk.split.open` then `bynk.split.secrets`, and both are refusals of the stop.
/// A secret only another Worker declares leaves the one line.
#[test]
fn the_context_gate_also_names_the_secret_a_deploy_over_an_open_split_would_set() {
    let mut orders = Resources::default();
    orders.declared_secrets.push("API_KEY".to_string());
    orders.read_secrets.push("STRIPE_KEY".to_string());
    let resources = BTreeMap::from([("shop-orders".to_string(), orders)]);
    // A Worker whose only secret is one a handler reads.
    let mut reader = Resources::default();
    reader.read_secrets.push("STRIPE_KEY".to_string());
    let reads_only = BTreeMap::from([("shop-orders".to_string(), reader)]);
    let graph = BTreeMap::new();
    let mut lock = DeployLock::default();
    lock.record_split(
        "default",
        "shop-orders",
        crate::deploy::ledger::SplitRecord {
            stable: "9b1c0000aaaa".into(),
            candidate: "4e7a".into(),
            percentage: 10,
            ..Default::default()
        },
    );
    let root = std::env::temp_dir().join("bynk-split-open-secret-gate-nowhere");
    let groups = GroupNames::of(&root);
    let selected = ["shop-orders".to_string()];
    let gate_of = |resources: &BTreeMap<String, Resources>, opts: DeployOptions| {
        gates::context_gate(
            &gates::ContextGate {
                opts: &opts,
                project_root: &root,
                build_dir: &root,
                workers_dir: &root,
                graph: &graph,
                groups: &groups,
                lock: &lock,
                resources,
                runner: "npx",
            },
            &selected,
        )
        .expect_err("an open split refuses a plain deploy")
    };
    let options = |secrets: &[&str]| DeployOptions {
        environment: "default".to_string(),
        secrets: secrets.iter().map(|s| s.to_string()).collect(),
        ..DeployOptions::default()
    };
    let gate = |secrets: &[&str]| gate_of(&resources, options(secrets));
    let stop = gate(&["API_KEY"]);
    let codes: Vec<&str> = stop.refusals.iter().map(|e| e.code.as_str()).collect();
    assert_eq!(codes, ["bynk.split.open", "bynk.split.secrets"]);
    let said = stop.said.expect("the gate prints both refusals");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 2, "{said}");
    assert!(
        lines[0].starts_with("bynk: error: bynk.split.open: a gradual deployment is open for"),
        "{said}"
    );
    assert!(
        lines[1].starts_with("bynk: error: bynk.split.secrets: --secret API_KEY supplied for"),
        "{said}"
    );
    // #5699: so does a secret a handler reads by name, which is what `--secret` is mostly for.
    let stop = gate(&["STRIPE_KEY"]);
    let codes: Vec<&str> = stop.refusals.iter().map(|e| e.code.as_str()).collect();
    assert_eq!(codes, ["bynk.split.open", "bynk.split.secrets"]);
    // `--force` and `--secrets-file` reach a Worker that only reads secrets, too.
    for opts in [
        DeployOptions {
            force: true,
            ..options(&[])
        },
        DeployOptions {
            secrets_file: Some(root.join("secrets.env")),
            ..options(&[])
        },
    ] {
        let stop = gate_of(&reads_only, opts);
        let codes: Vec<&str> = stop.refusals.iter().map(|e| e.code.as_str()).collect();
        assert_eq!(codes, ["bynk.split.open", "bynk.split.secrets"]);
    }
    // A secret no Worker of the run declares or reads leaves the split alone to name.
    let stop = gate(&["NOT_DECLARED"]);
    let codes: Vec<&str> = stop.refusals.iter().map(|e| e.code.as_str()).collect();
    assert_eq!(codes, ["bynk.split.open"]);
    assert_eq!(stop.said.expect("said").lines().count(), 1);
}

// #3898 (slice 8, D8): a current subscriber no longer serves the legacy event route, so a
// `--context` deploy of it is refused while a publisher still on the pre-cut-over fan-out would
// deliver to it over that route.
#[test]
fn a_pre_cutover_publisher_is_stranded_by_a_subscriber_deployed_alone() {
    let resources = BTreeMap::from([
        (
            "shop".to_string(),
            queue_publisher(&[("ledger", "bynk-ev-a")]),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    let only_ledger = ["ledger".to_string()];
    let mut lock = DeployLock::default();
    // Never deployed: nothing delivers through the old fan-out.
    assert!(
        gates::stranded_event_publishers("ledger", &only_ledger, &resources, &lock, "default")
            .is_empty()
    );
    // Deployed, with no record of a routing table: last pushed before the cut-over. But a subscriber
    // never deployed here cannot be on a fan-out's delivery list: its first deploy strands nothing.
    lock.record_deployed("default", "shop", None);
    assert!(
        gates::stranded_event_publishers("ledger", &only_ledger, &resources, &lock, "default")
            .is_empty(),
        "the first deploy of a subscriber is the documented subscriber-first order"
    );
    lock.record_deployed("default", "ledger", None);
    assert_eq!(
        gates::stranded_event_publishers("ledger", &only_ledger, &resources, &lock, "default"),
        ["shop"]
    );
    // Another environment has no such publisher.
    assert!(
        gates::stranded_event_publishers("ledger", &only_ledger, &resources, &lock, "staging")
            .is_empty()
    );
    // In the same run, the publisher is deployed with it.
    assert!(
        gates::stranded_event_publishers(
            "ledger",
            &["ledger".to_string(), "shop".to_string()],
            &resources,
            &lock,
            "default"
        )
        .is_empty()
    );
    // A publisher that does not send to this subscriber is not stranded by it.
    let elsewhere = BTreeMap::from([
        (
            "shop".to_string(),
            queue_publisher(&[("audit", "bynk-ev-b")]),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    assert!(
        gates::stranded_event_publishers("ledger", &only_ledger, &elsewhere, &lock, "default")
            .is_empty()
    );
    // Once a push has recorded its routing table, it sends by queue and is not stranded.
    lock.record_event_routes(
        "default",
        "shop",
        BTreeMap::from([("bynk-ev-a".to_string(), None)]),
    );
    assert!(
        gates::stranded_event_publishers("ledger", &only_ledger, &resources, &lock, "default")
            .is_empty()
    );
}

/// A push by a current toolchain records a routing table for its Worker even when the Worker sends
/// nothing, so a publisher pushed while it had no subscribers is not mistaken for a pre-cut-over one
/// when a subscriber is added (review of #4885).
#[test]
fn a_publisher_pushed_with_no_subscribers_is_not_taken_for_a_pre_cutover_one() {
    let mut lock = DeployLock::default();
    lock.record_deployed("default", "shop", None);
    lock.record_deployed("default", "ledger", None);
    let pushed = Resources::default();
    run::record_pushed_tombstones(&mut lock, "default", "shop", &pushed);
    assert!(lock.sent_events_by_queue("default", "shop"));
    // The shop now declares a subscriber (ledger), not yet deployed with its consumer.
    let resources = BTreeMap::from([
        (
            "shop".to_string(),
            queue_publisher(&[("ledger", "bynk-ev-a")]),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    assert!(
        gates::stranded_event_publishers(
            "ledger",
            &["ledger".to_string()],
            &resources,
            &lock,
            "default"
        )
        .is_empty()
    );
    // A Worker recorded by an older ledger has no such marker.
    assert!(!lock.sent_events_by_queue("default", "other"));
}

/// `context_gate` itself: refuses with its code and the stranded publishers, names the command that
/// deploys each, and under `--force` goes on.
#[test]
fn the_context_gate_refuses_to_strand_a_pre_cutover_publisher_and_force_passes_it_on() {
    let resources = BTreeMap::from([
        (
            "shop".to_string(),
            queue_publisher(&[("ledger", "bynk-ev-a")]),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    let (graph, mut lock) = (BTreeMap::new(), DeployLock::default());
    lock.record_deployed("default", "shop", None);
    lock.record_deployed("default", "ledger", None);
    lock.record_event_consumer("default", "ledger", consumed(&["bynk-ev-a"]));
    let root = std::env::temp_dir().join("bynk-event-gate-nowhere");
    let groups = GroupNames::of(&root);
    let selected = ["ledger".to_string()];
    let run_gate = |force: bool| {
        let opts = DeployOptions {
            environment: "default".to_string(),
            context: Some("ledger".to_string()),
            force,
            ..DeployOptions::default()
        };
        gates::context_gate(
            &gates::ContextGate {
                opts: &opts,
                project_root: &root,
                build_dir: &root,
                workers_dir: &root,
                graph: &graph,
                groups: &groups,
                lock: &lock,
                resources: &resources,
                runner: "npx",
            },
            &selected,
        )
    };
    let refused = run_gate(false).expect_err("a stranded publisher refuses");
    assert_eq!(refused.refusals[0].code, code::EVENT_PUBLISHER_PRE_CUTOVER);
    assert_eq!(
        refused.refusals[0].code,
        "bynk.deploy.event_publisher_pre_cutover"
    );
    assert_eq!(
        refused.refusals[0].subject["publishers"],
        serde_json::json!(["shop"])
    );
    // `ledger` has a recorded consumer here, so deploying `shop` first is a way out.
    let text = super::messages::event_publishers_pre_cutover_refusal(
        "default",
        "ledger",
        &["shop".to_string()],
        &[],
    );
    assert!(text.contains("`bynk deploy --context shop`"), "{text}");
    assert!(text.contains("`--force` deploys anyway"), "{text}");
    if let Err(forced) = run_gate(true) {
        assert_ne!(forced.refusals[0].code, code::EVENT_PUBLISHER_PRE_CUTOVER);
    }
}

/// A project deployed one context at a time before the cut-over: `ledger` (the subscriber) has no recorded
/// consumer, so deploying `shop` first is refused too. Each refusal must not send the user to the other:
/// the subscriber's names the ways that work (review of #4885).
#[test]
fn the_two_event_refusals_do_not_send_the_user_round_in_a_circle() {
    let resources = BTreeMap::from([
        (
            "shop".to_string(),
            queue_publisher(&[("ledger", "bynk-ev-a")]),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    let (graph, mut lock) = (BTreeMap::new(), DeployLock::default());
    lock.record_deployed("default", "shop", None);
    lock.record_deployed("default", "ledger", None);
    let root = std::env::temp_dir().join("bynk-event-gate-nowhere");
    let groups = GroupNames::of(&root);
    let gate = |context: &str| {
        let opts = DeployOptions {
            environment: "default".to_string(),
            context: Some(context.to_string()),
            ..DeployOptions::default()
        };
        gates::context_gate(
            &gates::ContextGate {
                opts: &opts,
                project_root: &root,
                build_dir: &root,
                workers_dir: &root,
                graph: &graph,
                groups: &groups,
                lock: &lock,
                resources: &resources,
                runner: "npx",
            },
            &[context.to_string()],
        )
    };
    // Both are refused ...
    assert_eq!(
        gate("ledger").expect_err("refused").refusals[0].code,
        code::EVENT_PUBLISHER_PRE_CUTOVER
    );
    assert_eq!(
        gate("shop").expect_err("refused").refusals[0].code,
        code::EVENT_SUBSCRIBER_NOT_READY
    );
    // ... so the first names the whole project and `--force` on the publisher, not `--context shop` alone.
    let blocked = gates::blocked_stranded_publishers(
        "ledger",
        &["shop".to_string()],
        &resources,
        &lock,
        "default",
    );
    assert_eq!(blocked, ["shop"]);
    let text = super::messages::event_publishers_pre_cutover_refusal(
        "default",
        "ledger",
        &["shop".to_string()],
        &blocked,
    );
    assert!(
        text.contains("Deploy the whole project (`bynk deploy`)"),
        "{text}"
    );
    assert!(text.contains("`bynk deploy --context shop`"), "{text}");
    assert!(text.contains("with `--force` first"), "{text}");
    assert!(
        text.contains("cannot be deployed first on its own"),
        "{text}"
    );
    // Once the subscriber has a recorded consumer, the publisher can go first.
    lock.record_event_consumer("default", "ledger", consumed(&["bynk-ev-a"]));
    assert!(
        gates::blocked_stranded_publishers(
            "ledger",
            &["shop".to_string()],
            &resources,
            &lock,
            "default"
        )
        .is_empty()
    );
}

// #3898 (D6, slice 6): the routing table is fixed at the publisher's build, so a `--context`
// deploy of a subscriber whose pattern changed warns, naming the publishers to deploy again.
fn guarded_publisher(queue: &str, guard: Option<&str>) -> Resources {
    Resources {
        event_sends: vec![crate::deploy::declared::EventSend {
            subscriber: "ledger".to_string(),
            queue: queue.to_string(),
            guard: guard.map(str::to_string),
        }],
        ..Resources::default()
    }
}

#[test]
fn a_subscriber_whose_pattern_changed_warns_for_the_publisher_built_with_the_old_one() {
    let old = r#"{"when":[["rush","bool",true]]}"#;
    let new = r#"{"when":[["rush","bool",false]]}"#;
    let mut lock = DeployLock::default();
    lock.record_event_routes(
        "default",
        "shop",
        BTreeMap::from([("bynk-ev-a".to_string(), Some(old.to_string()))]),
    );
    let ledger = ["ledger".to_string()];
    let stale = |guard: Option<&str>| {
        let resources = BTreeMap::from([
            ("shop".to_string(), guarded_publisher("bynk-ev-a", guard)),
            ("ledger".to_string(), Resources::default()),
        ]);
        gates::stale_event_guards(&ledger, &resources, &lock, "default")
    };
    // The source now compiles to another guard than the publisher carries: it is named.
    assert_eq!(
        stale(Some(new)),
        [("shop".to_string(), "ledger".to_string())]
    );
    // The pattern was dropped: the publisher still filters, so that is stale too.
    assert_eq!(stale(None).len(), 1);
    // The same guard is not stale, and neither is a publisher that deploys in this run.
    assert!(stale(Some(old)).is_empty());
    let resources = BTreeMap::from([
        (
            "shop".to_string(),
            guarded_publisher("bynk-ev-a", Some(new)),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    let both = ["shop".to_string(), "ledger".to_string()];
    assert!(gates::stale_event_guards(&both, &resources, &lock, "default").is_empty());
    // Another environment, or a publisher never pushed with the route, has nothing to compare.
    assert!(gates::stale_event_guards(&ledger, &resources, &lock, "staging").is_empty());
    assert!(
        gates::stale_event_guards(&ledger, &resources, &DeployLock::default(), "default")
            .is_empty()
    );

    let text = event_guard_stale_warning("default", &stale(Some(new)));
    assert!(
        text.starts_with("bynk: warning: `ledger` declares an event pattern or `via schema` guard")
    );
    assert!(text.contains("`shop` was compiled with"), "{text}");
    assert!(text.contains("`bynk deploy --context shop`"), "{text}");
}

/// The gate itself goes on past the warning: it is not a refusal.
#[test]
fn the_context_gate_warns_but_does_not_refuse_a_changed_subscriber_pattern() {
    let mut lock = DeployLock::default();
    lock.record_event_routes(
        "default",
        "shop",
        BTreeMap::from([("bynk-ev-a".to_string(), None)]),
    );
    lock.record_event_consumer("default", "ledger", consumed(&["bynk-ev-a"]));
    let resources = BTreeMap::from([
        (
            "shop".to_string(),
            guarded_publisher("bynk-ev-a", Some(r#"{"schema":[2,2]}"#)),
        ),
        ("ledger".to_string(), Resources::default()),
    ]);
    let graph = BTreeMap::new();
    let root = std::env::temp_dir().join("bynk-event-guard-gate-nowhere");
    let groups = GroupNames::of(&root);
    let opts = DeployOptions {
        environment: "default".to_string(),
        context: Some("ledger".to_string()),
        ..DeployOptions::default()
    };
    // The inputs are stale: the publisher was built with no guard and the source now has one.
    assert_eq!(
        gates::stale_event_guards(&["ledger".to_string()], &resources, &lock, "default"),
        [("shop".to_string(), "ledger".to_string())]
    );
    // No build is on disk, so the gate stops at the manifest read after its event checks (the
    // warning is printed before it): never at the event refusal.
    if let Err(stop) = gates::context_gate(
        &gates::ContextGate {
            opts: &opts,
            project_root: &root,
            build_dir: &root,
            workers_dir: &root,
            graph: &graph,
            groups: &groups,
            lock: &lock,
            resources: &resources,
            runner: "npx",
        },
        &["ledger".to_string()],
    ) {
        assert_ne!(stop.refusals[0].code, code::EVENT_SUBSCRIBER_NOT_READY);
    }
}

/// #4700: the plan says an edge key is `set` only where the run certainly puts it. Where both
/// Workers are deployed and the ledger agrees on their pair, `deploy` keeps what they hold, so the
/// line is conditional; a ledger whose record names another Worker (a move) makes it a set.
#[test]
fn an_edge_key_line_is_a_set_only_where_the_run_puts_it() {
    let order = names(&["payment", "orders"]);
    let declared = project(vec![
        ("orders", Resources::default().binds(&["payment"])),
        ("payment", Resources::default()),
    ]);
    let line = |lock: &DeployLock| {
        let plan = plan_of(&order, &declared, lock);
        let json: serde_json::Value =
            serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
        let on = |i: usize| {
            json["contexts"][i]["secrets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    (
                        s["name"].as_str().unwrap().to_string(),
                        s["action"].as_str().unwrap().to_string(),
                    )
                })
                .collect::<Vec<_>>()
        };
        (on(0), on(1))
    };
    // A first deploy mints it.
    let (payment, orders) = line(&DeployLock::default());
    assert_eq!(
        payment,
        [("BYNK_CALL_FROM_ORDERS".to_string(), "set".to_string())]
    );
    assert_eq!(
        orders,
        [("BYNK_CALL_TO_PAYMENT".to_string(), "set".to_string())]
    );
    // Both deployed: kept unless absent.
    let mut lock = lock_with_deployed(&["orders", "payment"]);
    let (payment, orders) = line(&lock);
    assert_eq!(payment[0].1, "set if absent or re-keyed");
    assert_eq!(orders[0].1, "set if absent or re-keyed");
    // The caller's key was last set against another Worker: the run re-keys the edge.
    lock.environments
        .get_mut("default")
        .unwrap()
        .edge_keyed
        .entry("orders".into())
        .or_default()
        .insert("BYNK_CALL_TO_PAYMENT".into(), "core".into());
    let (payment, orders) = line(&lock);
    assert_eq!(payment[0].1, "set");
    assert_eq!(orders[0].1, "set");
}

/// #4700: a `--context` run that cannot re-key an edge the ledger says moved says so in the plan.
#[test]
fn a_run_that_cannot_rekey_a_moved_edge_warns_in_the_plan() {
    let declared = project(vec![
        ("orders", Resources::default().binds(&["payment"])),
        ("payment", Resources::default()),
    ]);
    let mut lock = lock_with_deployed(&["orders", "payment"]);
    lock.environments
        .get_mut("default")
        .unwrap()
        .edge_keyed
        .entry("orders".into())
        .or_default()
        .insert("BYNK_CALL_TO_PAYMENT".into(), "core".into());
    let one = names(&["orders"]);
    let plan = plan_of(&one, &declared, &lock);
    let notes = plan.account_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("`orders` → `payment`") && notes[0].contains("bynk deploy"),
        "{notes:?}"
    );
    // The line says what the run does: it cannot re-key, so it does not promise a set.
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).unwrap();
    assert_eq!(
        json["contexts"][0]["secrets"][0]["action"],
        "set if absent or re-keyed"
    );
    // The whole project re-keys it, so there is nothing to warn of.
    let both = names(&["payment", "orders"]);
    assert!(plan_of(&both, &declared, &lock).account_notes().is_empty());
}

// #3898 (4b): the retired events fan-out class stored nothing, so retiring it is planned in its own
// words and asks for no confirmation, while another class's deletion still does.
#[test]
fn retiring_the_stateless_fan_out_needs_no_confirmation() {
    let order = names(&["shop"]);
    let declared = Resources {
        deleted_durable_objects: vec!["__EventsFanout".to_string(), "Wishlist".to_string()],
        ..Resources::default()
    };
    let resources = project(vec![("shop", declared)]);
    let lock = DeployLock::default();
    let plan = plan_of(&order, &resources, &lock);
    let text = plan_report(&plan, DeployFormat::Short);
    assert!(
        text.contains("retire durable object shop.__EventsFanout")
            && text.contains("it stores nothing, so no data is deleted"),
        "{text}"
    );
    assert!(
        text.contains("delete durable object shop.Wishlist (all stored data; irreversible)"),
        "{text}"
    );
    // The fan-out is never asked about, and the real deletion still is.
    assert!(!confirm_deletions(&plan, &[], &lock));
    assert!(confirm_deletions(&plan, &names(&["shop.Wishlist"]), &lock));
    let only_fanout = project(vec![(
        "shop",
        Resources {
            deleted_durable_objects: vec!["__EventsFanout".to_string()],
            ..Resources::default()
        },
    )]);
    assert!(confirm_deletions(
        &plan_of(&order, &only_fanout, &lock),
        &[],
        &lock
    ));
}

/// #4751: a recorded event queue is asked of the account, so with no credentials the plan says its
/// `reuse` lines are the ledger's word, not a check, naming `reuse` as well as `create`; with the
/// account read, a queue it lacks is `create` and no unchecked note is printed.
#[test]
fn a_recorded_event_queue_is_checked_against_the_account_or_noted_unchecked() {
    let queue = "bynk-ev-shop-onplaced-0123abcd";
    let resources = project(vec![("shop", Resources::default().event_queues(&[queue]))]);
    let mut lock = DeployLock::default();
    lock.record::<crate::deploy::kind::EventQueue>("default", "shop", queue, queue.to_string());
    let order = vec!["shop".to_string()];
    let plan = || {
        derive_plan(
            &order,
            &resources,
            &lock,
            &SecretSource::default(),
            false,
            "default",
        )
    };
    let reuse = |plan: &Plan<'_>| plan.contexts[0].event_queues[0].action;
    assert_eq!(reuse(&plan()), "reuse", "the ledger records it");

    let why = crate::cloudflare::CloudflareError::from("no credentials".to_string());
    let unchecked = plan().checked_against_listings(Err(&why));
    assert_eq!(
        reuse(&unchecked),
        "reuse",
        "unchecked, the ledger's word stands"
    );
    assert!(
        unchecked
            .account_notes()
            .iter()
            .any(|n| n.contains("`create` and `reuse` lines") && n.contains("no credentials")),
        "{:?}",
        unchecked.account_notes()
    );

    let lacking = Account {
        names: Vec::new(),
        asked: Default::default(),
        failing: Vec::new(),
    };
    let checked = plan().checked_against_listings(Ok(&lacking));
    assert_eq!(reuse(&checked), "create", "the account lacks it");
    assert!(
        !checked
            .account_notes()
            .iter()
            .any(|n| n.contains("not checked")),
        "{:?}",
        checked.account_notes()
    );
}

/// #3790: the plan reports the sample rate an environment's Workers record requests at, and says
/// nothing (text or JSON) for one that records none.
#[test]
fn the_plan_reports_the_trace_sample_rate_only_when_there_is_one() {
    let order = names(&["shop"]);
    let declared = project(vec![("shop", Resources::default())]);
    let plan = |ppm: Option<u32>| {
        plan_of(&order, &declared, &DeployLock::default()).with_trace_sample(ppm)
    };
    let short = plan_report(&plan(Some(10_000)), DeployFormat::Short);
    assert!(
        short.contains("request traces sampled at 1% of requests (`trace_sample`); read them with `bynk tail --format json`"),
        "{short}"
    );
    let json = plan_report(&plan(Some(10_000)), DeployFormat::Json);
    assert!(json.contains("\"trace_sample\": 0.01"), "{json}");
    assert!(
        plan_report(&plan(Some(500)), DeployFormat::Short).contains("sampled at 0.05% of"),
        "a fraction of a percent keeps its digits"
    );
    for format in [DeployFormat::Short, DeployFormat::Json] {
        let off = plan_report(&plan(None), format);
        assert!(
            !off.contains("trace_sample") && !off.contains("request traces"),
            "{off}"
        );
    }
}

/// #5052: the rate the plan carries (the build's, which a cancel's rebuild takes from the move's
/// recorded manifest, not the current `bynk.toml`) comes back as the parts per million it was
/// given, for the ledger and the deploy facts to record exactly that.
#[test]
fn the_plans_rate_is_recorded_back_in_parts_per_million() {
    let order = names(&["shop"]);
    let declared = project(vec![("shop", Resources::default())]);
    for ppm in [
        None,
        Some(1),
        Some(500),
        Some(10_000),
        Some(333_333),
        Some(1_000_000),
    ] {
        let plan = plan_of(&order, &declared, &DeployLock::default()).with_trace_sample(ppm);
        assert_eq!(plan.trace_sample_ppm(), ppm, "{ppm:?}");
    }
}

/// #3786: an event queue the Worker consumes is listed under the name the push gives it, which
/// keeps its hash and cuts a long slug to fit, the same name the Worker's `event_queues` entry
/// carries, not `<default name>-<environment>`.
#[test]
fn a_consumed_event_queue_is_listed_under_its_environment_qualified_name() {
    let long = format!("bynk-ev-{}-0a1b2c3d", "shop-orders-".repeat(5));
    let declared = BTreeMap::from([(
        "shop".to_string(),
        Resources {
            consumed_event_queues: consumed(&[&long]),
            ..Resources::default()
        },
    )]);
    let order = vec!["shop".to_string()];
    let plan = derive_plan(
        &order,
        &declared,
        &DeployLock::default(),
        &SecretSource::default(),
        false,
        "staging",
    );
    let json: serde_json::Value =
        serde_json::from_str(&plan_report(&plan, DeployFormat::Json)).expect("a JSON plan");
    let listed = &json["contexts"][0]["triggers"]["queue_consumers"][0];
    let pushed = bynk_project::environment::qualify_event_queue("staging", &long)
        .expect("the name fits in `staging`");
    assert_eq!(listed, &serde_json::Value::from(pushed.clone()));
    assert!(
        pushed.len() <= 63 && pushed.ends_with("-staging"),
        "{pushed}"
    );
    assert_ne!(pushed, format!("{long}-staging"), "the slug was cut");
}

/// #3786: a group of one context still says which context its Worker holds.
#[test]
fn a_group_of_one_context_still_lists_its_context() {
    let declared = BTreeMap::from([(
        "payments".to_string(),
        Resources {
            members: vec!["shop.payment".to_string()],
            ..Resources::default()
        },
    )]);
    let order = vec!["payments".to_string()];
    let plan = derive_plan(
        &order,
        &declared,
        &DeployLock::default(),
        &SecretSource::default(),
        false,
        "default",
    );
    let text = plan_report(&plan, DeployFormat::Short);
    assert!(
        text.contains("contexts shop.payment (payments)\n"),
        "{text}"
    );
}

/// #5025: the group manifest the emitter renders, read back by the deploy and recorded, ends up as
/// the ledger's `contract_owners`. Going through the real renderer and reader means the emitted
/// key and the field the reader expects cannot drift apart unnoticed.
#[test]
fn a_groups_manifest_owners_reach_the_ledger_and_a_single_contexts_do_not() {
    use bynk_emit::emitter::contracts::{CONTRACTS_MANIFEST, ContractParts};
    let part = |services: &[(&str, &str)]| {
        let mut p = ContractParts::default();
        for (service, hash) in services {
            p.provides
                .insert((*service).to_string(), (*hash).to_string());
        }
        p
    };
    let dir = std::env::temp_dir().join(format!("bynk-owners-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let members = ["shop.billing".to_string(), "shop.pricing".to_string()];
    let group = ContractParts::merged(
        [part(&[("charge", "aaaa")]), part(&[("price", "bbbb")])],
        &members,
    );
    std::fs::write(dir.join(CONTRACTS_MANIFEST), group.render().unwrap()).unwrap();

    let mut lock = DeployLock::default();
    super::run::record_pushed_contracts(&mut lock, "default", ("core", &dir), (&members, "core"));
    assert_eq!(
        lock.contract_owners_of("default", "core"),
        BTreeMap::from([
            ("charge".to_string(), "shop.billing".to_string()),
            ("price".to_string(), "shop.pricing".to_string()),
        ])
    );
    // `contracts` is what the manifest said, by bare service name, as before.
    assert_eq!(lock.live_contracts("default", "core").unwrap().len(), 2);

    // One context's manifest has no owners, so nothing is recorded.
    let single = ContractParts::merged([part(&[("charge", "aaaa")])], &members[..1]);
    std::fs::write(dir.join(CONTRACTS_MANIFEST), single.render().unwrap()).unwrap();
    super::run::record_pushed_contracts(
        &mut lock,
        "default",
        ("core", &dir),
        (&members[..1], "core"),
    );
    assert!(lock.contract_owners_of("default", "core").is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #5133 (§8.4): the callee half of the `--context` contract gate is held to both versions of a
/// split caller. A callee deployed beside a split `web` is checked against the callers' recorded
/// `expects` as the ledger has them (the stable's) and as if the split were promoted (the
/// candidate's); the helper both gate paths (the plain one and the `--accept-compatible-skew`
/// rebuild) call finds what only the candidate expects.
#[test]
fn the_callee_gate_is_held_to_the_candidates_expects_of_a_split_caller() {
    use crate::deploy::graph::CalleeSkew;
    use crate::deploy::ledger::SplitRecord;
    let expects = |hash: &str| {
        BTreeMap::from([(
            "shop.orders".to_string(),
            BTreeMap::from([("ping".to_string(), hash.to_string())]),
        )])
    };
    let mut lock = DeployLock::default();
    lock.record_deployed("default", "shop-web", Some(BTreeMap::new()));
    lock.record_expects("default", "shop-web", expects("aaaa"));
    let mut manifest = crate::deploy::config::ContractsManifest::default();
    manifest.provides = BTreeMap::from([("ping".to_string(), "aaaa".to_string())]);
    let root = std::env::temp_dir().join("bynk-callee-gate-nowhere");
    let groups = GroupNames::of(&root);
    let skews = |lock: &DeployLock| {
        gates::callee_skews_against("shop-orders", &manifest, lock, (&groups, "default"))
    };
    // The stable's expects match what the callee provides: nothing.
    assert!(skews(&lock).is_empty());
    // A split of `web` whose candidate was compiled against another contract.
    lock.record_split(
        "default",
        "shop-web",
        SplitRecord {
            stable: "s".into(),
            candidate: "c".into(),
            percentage: 10,
            expects: expects("bbbb"),
            ..SplitRecord::default()
        },
    );
    assert!(skews(&lock).is_empty(), "the ledger as it is still matches");
    let promoted = lock.as_if_promoted("default").unwrap().unwrap();
    let found: Vec<CalleeSkew> = skews(&promoted);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (
            found[0].caller.as_str(),
            found[0].expected.as_str(),
            found[0].provided.as_str()
        ),
        ("shop-web", "bbbb", "aaaa")
    );
}

/// #5575: a push records the account `CLOUDFLARE_ACCOUNT_ID` names, a revert keeps it, and a push
/// that leaves the account to wrangler's login clears it rather than keep a stale one.
#[test]
fn a_push_records_the_account_it_went_to() {
    // No build there: the contracts are unread, which the account does not depend on.
    let dir = std::env::temp_dir().join("bynk-5575-no-build");
    let mut lock = DeployLock::default();
    let push = |lock: &mut DeployLock| {
        super::run::record_pushed_contracts(
            lock,
            "production",
            ("shop", dir.as_path()),
            (&[], "shop"),
        )
    };
    let key = ("production".to_string(), "shop".to_string());
    crate::cloudflare::rest::seam::with_account("ppp", || push(&mut lock));
    assert_eq!(lock.recorded_accounts()[&key], "ppp");
    lock.record_reverted("production", "shop", BTreeMap::new());
    assert_eq!(lock.recorded_accounts()[&key], "ppp");
    push(&mut lock);
    assert!(lock.recorded_accounts().is_empty());
}
