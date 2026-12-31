//! #3073: the facts a deployed Worker version carries about itself, so a later
//! `bynk revert` can judge a rollback without rebuilding anything.
//!
//! Each push sets one plain-text variable, [`FACTS_VAR`], to a compact JSON
//! [`Facts`] record (wrangler's `--var`, which applies to the environment being
//! deployed). It holds no secret: migration file names, contract hashes,
//! schema versions, ids, class names, like the committed lock. It lives on the
//! Worker *version*, so it is on every machine and in CI, and it is read back
//! from the version by the revert (never from a local build tree, which a CI
//! checkout does not have). A version without one, or one too large for a
//! variable, is simply not revertible.

use super::*;
use std::path::Path;

/// The variable's name on the Worker.
pub(crate) const FACTS_VAR: &str = bynk_project::env_protocol::DEPLOY_FACTS;

/// Cloudflare caps a variable's size (5 KB as documented); stay well inside.
/// A record over this is not written, and that version cannot be reverted.
pub(crate) const MAX_FACTS_BYTES: usize = 4000;

const FACTS_VERSION: u32 = 1;

/// What a version was built against.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) v: u32,
    /// D1 migration files by binding, in the order wrangler applies them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) migrations: BTreeMap<String, Vec<String>>,
    /// Agent class (`<context>.<Agent>`) → the schema version this build
    /// writes (its `__v`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) agents: BTreeMap<String, i64>,
    /// The storage layout this build writes (`bynk_emit::STORAGE_LAYOUT`), recorded
    /// only when it is beyond the original wholesale layout. `None` is layout 1, so
    /// a record from a build that did not know about layouts reads the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) layout: Option<i64>,
    /// #5129: each agent class's surface hash (`<context>.<Agent>` → hash): what a gradual
    /// deployment compares to tell whether two builds can share an object
    /// (`design/tracks/gradual-deployments.md` §13 item 7). Additive: omitted when the Worker has
    /// no agents, ignored by a reader that predates it, and absent from a version pushed before it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) agent_shapes: BTreeMap<String, String>,
    /// #5733: the agent classes that have timers (`<context>.<Agent>`), sorted. A build without the
    /// field has none. Additive: omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) agent_timers: Vec<String>,
    /// #5130: the cron schedules the push declared (`[triggers] crons`), sorted: what a gradual
    /// deployment compares to tell whether the trigger set changed, since `wrangler versions
    /// upload` does not apply triggers (P4). `None` is **no record** (a version pushed before the
    /// field, or one whose record was cut to fit), which a split refuses as unknown
    /// (`bynk.split.trigger_set_unknown`); `Some([])` is a known empty set, written as `[]`.
    /// Additive: a reader that predates it ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) crons: Option<Vec<String>>,
    /// #5130: the route patterns the Worker's `[deploy.workers.<key>]` entry attaches it to,
    /// sorted (`wrangler deploy` applies them after the upload; `versions upload` does not), and
    /// [`Facts::custom_domains`] its custom domains. Recorded as `crons` is: `None` is no record,
    /// `Some([])` a known empty set; a split compares the three as one trigger set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) routes: Option<Vec<String>>,
    /// See [`Facts::routes`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) custom_domains: Option<Vec<String>>,
    /// The Durable Object classes the push declared, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) classes: Vec<String>,
    /// The contract hash this Worker provides, by `on call` service.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) provides: BTreeMap<String, String>,
    /// The contracts it was compiled against: dependency → service → hash.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) expects: Expects,
    /// Foreign callers' contracts: actor → service → hash.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) foreign: BTreeMap<String, BTreeMap<String, String>>,
    /// The resource id each binding was pushed with (KV namespace id, D1
    /// database id, rate-limit namespace id).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) ids: BTreeMap<String, String>,
    /// #3562: the contexts a `[deploy.workers]` group's Worker held, in the manifest's
    /// order; empty for a context on its own Worker. A revert compares the two
    /// versions' members, since rolling a group back to a version with other
    /// members would take a context's code out from under it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) contexts: Vec<String>,
    /// #3565: set on a version pushed by a phase of an agent move
    /// (`design/tracks/agent-context-moves.md` §4.2), so a resume can tell its own pushes
    /// from anything else's and a revert can refuse a mid-move version. Additive: a reader
    /// that does not know it ignores it, and still refuses such a version by its `classes`,
    /// which leave out a class that is not live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transfer: Option<Transfer>,
    /// #5049: the identity of the sources the Worker's line mapping was built from
    /// ([`crate::build_id`]), so tooling can tell whether a checkout is the one this version was
    /// built from. Absent from a version pushed before it, or whose build wrote no source map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) build: Option<String>,
    /// #5052: the sampling rate the version was built with, in parts per million, as
    /// [`bynk_project::trace_sample::sample_for`] returns it. Absent when it records no requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) trace_sample: Option<u32>,
    /// The Git commit the version was built from ([`super::commit::of`]), which the Worker logs beside
    /// a fault. Absent outside Git, and from a version pushed before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) commit: Option<String>,
}

/// #5049, #5052: what a push records about how its Worker was built, besides the facts of
/// [`build_facts`]: in the facts a version carries and in the lock's record of the Worker.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Built {
    pub(crate) build: Option<String>,
    pub(crate) trace_sample: Option<u32>,
    /// Only the facts carry it: the lock is itself committed, so it can't name its own commit.
    pub(crate) commit: Option<String>,
}

impl Built {
    /// What the build in `worker_dir`, of the project at `project_root`, is: its source identity,
    /// and `trace_sample`, the rate the build used (the plan's, not a fresh read of `bynk.toml`).
    pub(crate) fn of(project_root: &Path, worker_dir: &Path, trace_sample: Option<u32>) -> Built {
        Built {
            build: crate::build_id::of_worker(worker_dir, project_root),
            trace_sample,
            commit: super::commit::of(project_root),
        }
    }

    /// What `facts` carry, as a later push of the same version would record.
    pub(crate) fn of_facts(facts: &Facts) -> Built {
        Built {
            build: facts.build.clone(),
            trace_sample: facts.trace_sample,
            commit: facts.commit.clone(),
        }
    }
}

/// #3565: what a phase version of an agent move says about the move.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Transfer {
    /// The move set's id, as the ledger's record holds it.
    #[serde(rename = "move")]
    pub(crate) move_id: String,
    /// The phase that pushed this version: 1 (receive), 2 (commit) or 3 (go live).
    pub(crate) phase: u8,
    /// Phase 1: each class this version expects (`expecting-transfer`) → its source script.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) expecting: BTreeMap<String, String>,
    /// Phase 2: each class this version gave up (`transferred`) → its receiver script.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) transferred: BTreeMap<String, String>,
}

impl Facts {
    /// These facts with what the build of the Worker is ([`Built`]).
    pub(crate) fn built(mut self, built: &Built) -> Facts {
        self.build.clone_from(&built.build);
        self.trace_sample = built.trace_sample;
        self.commit.clone_from(&built.commit);
        self
    }

    /// The storage layout this build writes; an unrecorded one is the original.
    pub(crate) fn layout(&self) -> i64 {
        self.layout.unwrap_or(1)
    }

    /// The compact JSON a push sets, or `None` when it would not fit.
    ///
    /// #5129: `agent_shapes` is a section a revert does not need, so a record that only
    /// goes over the cap because of it is written without it rather than not at all: the
    /// version stays revertible, and a gradual deployment (which reads the field) sees it as
    /// unrecorded and refuses with `bynk.split.agent_surface_unknown` (track §6.3). #5130: so are
    /// the trigger set's `crons`, `routes` and `custom_domains` (`bynk.split.trigger_set_unknown`),
    /// cut after it in that order.
    pub(crate) fn encode(&self) -> Option<String> {
        let mut facts = self.clone();
        let fits = |facts: &Facts| {
            serde_json::to_string(facts)
                .ok()
                .filter(|text| text.len() <= MAX_FACTS_BYTES)
        };
        if let Some(text) = fits(&facts) {
            return Some(text);
        }
        // #5130: what only a split reads goes before anything a revert needs, one section at a
        // time, in this order: the agent surface hashes, then the cron set, the routes and the
        // custom domains. A section cut reads as unrecorded (a refusal, never a pass).
        let cuts: [fn(&mut Facts); 4] = [
            |f| f.agent_shapes.clear(),
            |f| f.crons = None,
            |f| f.routes = None,
            |f| f.custom_domains = None,
        ];
        cuts.into_iter().find_map(|cut| {
            cut(&mut facts);
            fits(&facts)
        })
    }

    /// These facts with the routes and custom domains `worker`'s `[deploy.workers.<key>]` entry
    /// attaches it to in `environment` (none for a context on its own Worker, or in a named
    /// environment, #5678). A manifest that cannot be read leaves both unrecorded.
    pub(crate) fn attached(
        mut self,
        project_root: &Path,
        worker: &str,
        environment: &str,
    ) -> Facts {
        let Ok(groups) = bynk_project::worker_groups::try_read_worker_groups(project_root) else {
            return self;
        };
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list.dedup();
            Some(list)
        };
        let attached = groups
            .get(worker)
            .map(|g| g.attachments(environment))
            .unwrap_or_default();
        self.routes = sorted(attached.routes);
        self.custom_domains = sorted(attached.custom_domains);
        self
    }

    /// A version's record as read back. Unreadable or of another version is
    /// `None`, which a revert reads as "no facts recorded".
    pub(crate) fn decode(text: &str) -> Option<Facts> {
        let facts: Facts = serde_json::from_str(text).ok()?;
        (facts.v == FACTS_VERSION).then_some(facts)
    }
}

/// What a pushed build records about itself. `agent_versions` is the schema
/// lock's `<context>.<Agent>` → version for this Worker's classes.
pub(crate) fn build_facts(
    worker: &str,
    environment: &str,
    declared: &Resources,
    manifest: &ContractsManifest,
    lock: &DeployLock,
    agent_versions: &BTreeMap<String, i64>,
    layout: &bynk_project::worker_layout::WorkerLayout,
) -> Facts {
    let mut ids = BTreeMap::new();
    // 1D.1 (#3929): each converted kind's bound ids.
    kind_bound_ids(
        LedgerView::of(lock, environment),
        worker,
        declared,
        &mut ids,
    );
    let mut classes: Vec<String> = declared
        .durable_objects
        .iter()
        .map(|d| d.class.clone())
        .collect();
    classes.sort();
    Facts {
        v: FACTS_VERSION,
        migrations: declared
            .d1_databases
            .iter()
            .filter(|d| !d.migrations.is_empty())
            .map(|d| (d.binding.clone(), d.migrations.clone()))
            .collect(),
        agents: agent_versions
            .iter()
            .filter(|(class, _)| crate::migrate::worker_of(layout, class) == worker)
            .map(|(c, v)| (c.clone(), *v))
            .collect(),
        layout: (bynk_emit::STORAGE_LAYOUT > 1).then_some(bynk_emit::STORAGE_LAYOUT),
        agent_shapes: manifest.agent_shapes.clone(),
        agent_timers: manifest.agent_timers.clone(),
        crons: Some(declared.crons.clone()),
        routes: None,
        custom_domains: None,
        classes,
        provides: manifest.provides.clone(),
        expects: manifest.expects.clone(),
        foreign: manifest.foreign.clone(),
        ids,
        contexts: declared.members.clone(),
        transfer: None,
        build: None,
        trace_sample: None,
        commit: None,
    }
}

/// The `--var` argument pair that sets the record on a push. One that would not fit is replaced by
/// what the Worker itself reads: the build's id (#5700), so it still answers a request that names it,
/// and the commit, so it can still log it. Its `v` of `0` is no version a revert reads, so
/// [`Facts::decode`] says "no facts recorded", as with no variable.
pub(crate) fn var_args(facts: &Facts) -> Vec<String> {
    let text = facts.encode().or_else(|| {
        let mut own = serde_json::Map::new();
        for (name, value) in [("build", &facts.build), ("commit", &facts.commit)] {
            if let Some(value) = value {
                own.insert(name.to_string(), value.as_str().into());
            }
        }
        (!own.is_empty()).then(|| {
            own.insert("v".to_string(), 0.into());
            serde_json::Value::from(own).to_string()
        })
    });
    match text {
        Some(text) => vec!["--var".to_string(), format!("{FACTS_VAR}:{text}")],
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Facts {
        Facts {
            v: FACTS_VERSION,
            migrations: BTreeMap::from([(
                "D1_ORDERS".to_string(),
                vec!["0001_init.sql".to_string()],
            )]),
            agents: BTreeMap::from([("shop.Cart".to_string(), 2)]),
            classes: vec!["Cart".to_string()],
            provides: BTreeMap::from([("quote".to_string(), "ab12".to_string())]),
            ids: BTreeMap::from([("KV".to_string(), "kv-1".to_string())]),
            ..Default::default()
        }
    }

    /// #5049, #5052: what a build is: the identity of the sources its Worker's maps name and the
    /// rate it was told it used.
    #[test]
    fn a_build_is_its_source_identity_and_the_rate_it_used() {
        let root = std::env::temp_dir().join(format!("bynk-built-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let worker = root.join(".bynk").join("workers").join("shop");
        std::fs::create_dir_all(&worker).unwrap();
        let map = serde_json::json!({
            "version": 3, "sources": [root.join("src/a.bynk").display().to_string()],
            "sourcesContent": ["context shop"], "mappings": ";AASA",
        });
        std::fs::write(worker.join("h.ts.map"), map.to_string()).unwrap();

        let staging = Built::of(&root, &worker, Some(10_000));
        assert_eq!(staging.trace_sample, Some(10_000));
        let id = staging
            .build
            .clone()
            .expect("a Worker with a map has an identity");
        // The rate is the one the build used, whatever `bynk.toml` says now; the identity is the
        // sources' alone.
        let prod = Built::of(&root, &worker, None);
        assert_eq!((prod.build, prod.trace_sample), (Some(id), None));
        // No map, no identity.
        let none = Built::of(&root, &root.join("nowhere"), Some(5));
        assert_eq!((none.build, none.trace_sample), (None, Some(5)));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #5049, #5052: the facts carry how the version was built, only when it is known, and still
    /// fit the variable; facts from before the fields read without them.
    #[test]
    fn facts_carry_how_the_version_was_built() {
        let plain = sample();
        let text = plain.encode().unwrap();
        assert!(
            !text.contains("build") && !text.contains("trace_sample"),
            "{text}"
        );
        let built = sample().built(&Built {
            build: Some("0123456789abcdef".into()),
            trace_sample: Some(10_000),
            commit: Some("0f1e2d3c-dirty".into()),
        });
        let text = built.encode().expect("it still fits the variable");
        assert!(text.contains(r#""build":"0123456789abcdef""#), "{text}");
        assert!(text.contains(r#""trace_sample":10000"#), "{text}");
        assert!(text.contains(r#""commit":"0f1e2d3c-dirty""#), "{text}");
        assert_eq!(Facts::decode(&text), Some(built.clone()));
        assert_eq!(Facts::decode(&plain.encode().unwrap()), Some(plain));
        assert_eq!(Built::of_facts(&built).trace_sample, Some(10_000));
        assert!(text.len() < MAX_FACTS_BYTES / 2, "{}", text.len());
    }

    #[test]
    fn facts_round_trip_and_carry_no_empty_sections() {
        let f = sample();
        let text = f.encode().unwrap();
        assert!(
            !text.contains("expects") && !text.contains("foreign"),
            "{text}"
        );
        assert_eq!(Facts::decode(&text), Some(f));
    }

    #[test]
    fn a_layout_is_recorded_only_beyond_the_original_one() {
        // Layout 1 adds nothing to the record, so the record is as it was before layouts.
        let plain = sample();
        assert!(!plain.encode().unwrap().contains("layout"));
        assert_eq!(plain.layout(), 1);
        // A later layout round-trips.
        let later = Facts {
            layout: Some(2),
            ..sample()
        };
        let text = later.encode().unwrap();
        assert!(text.contains(r#""layout":2"#), "{text}");
        assert_eq!(Facts::decode(&text).map(|f| f.layout()), Some(2));
        // A record written before layouts existed reads as layout 1.
        assert_eq!(Facts::decode(r#"{"v":1}"#).map(|f| f.layout()), Some(1));
    }

    /// #3565: the phase 1 record of `design/tracks/agent-context-moves.md` §4.2 round-trips,
    /// and stays well inside the variable's size.
    #[test]
    fn a_phase_records_transfer_round_trips() {
        let text = r#"{"v":1,"classes":["Other"],"contexts":["shop.pay"],"transfer":{"move":"3f9c2a71","phase":1,"expecting":{"Cart":"shop-orders"}}}"#;
        let facts = Facts::decode(text).unwrap();
        let transfer = facts.transfer.as_ref().unwrap();
        assert_eq!((transfer.move_id.as_str(), transfer.phase), ("3f9c2a71", 1));
        assert_eq!(transfer.expecting["Cart"], "shop-orders");
        assert!(transfer.transferred.is_empty());
        assert_eq!(facts.encode().as_deref(), Some(text));
        assert!(text.len() < MAX_FACTS_BYTES / 10);
        // An ordinary version writes no `transfer` at all.
        assert!(!sample().encode().unwrap().contains("transfer"));
    }

    /// #3565: a reader that predates `transfer` (no such field, unknown fields ignored) still
    /// reads a phase version, and sees the class that is not yet live absent from `classes`.
    #[test]
    fn a_reader_without_transfer_still_reads_a_phase_version() {
        #[derive(Deserialize)]
        struct Before {
            v: u32,
            #[serde(default)]
            classes: Vec<String>,
        }
        let phase_2 = Facts {
            v: FACTS_VERSION,
            classes: vec!["Other".into()],
            transfer: Some(Transfer {
                move_id: "3f9c2a71".into(),
                phase: 2,
                transferred: BTreeMap::from([("Cart".into(), "core".into())]),
                ..Transfer::default()
            }),
            ..Default::default()
        };
        let before: Before = serde_json::from_str(&phase_2.encode().unwrap()).unwrap();
        assert_eq!(before.v, FACTS_VERSION);
        assert_eq!(before.classes, ["Other"]);
    }

    /// #5129: agent surface hashes round-trip, are left out when there are no agents (so the
    /// record is byte-identical to before), and a reader that predates them ignores them.
    #[test]
    fn agent_shapes_round_trip_and_are_omitted_without_agents() {
        let plain = sample();
        assert!(!plain.encode().unwrap().contains("agent_shapes"));
        let with = Facts {
            agent_shapes: BTreeMap::from([(
                "shop.Cart".to_string(),
                "0123456789abcdef".to_string(),
            )]),
            ..sample()
        };
        let text = with.encode().unwrap();
        assert!(
            text.contains(r#""agent_shapes":{"shop.Cart":"0123456789abcdef"}"#),
            "{text}"
        );
        assert_eq!(Facts::decode(&text), Some(with));
        // A record from before the field reads with none.
        assert_eq!(
            Facts::decode(&plain.encode().unwrap())
                .unwrap()
                .agent_shapes,
            BTreeMap::new()
        );
        // A reader without the field (unknown fields ignored) still reads the record.
        #[derive(Deserialize)]
        struct Before {
            v: u32,
            #[serde(default)]
            agents: BTreeMap<String, i64>,
        }
        let before: Before = serde_json::from_str(&text).unwrap();
        assert_eq!((before.v, before.agents.len()), (FACTS_VERSION, 1));
    }

    /// #5129 (track §13 item 5): what the hashes add to the record for a realistic multi-agent
    /// Worker, and that it still fits the variable.
    #[test]
    fn agent_shapes_for_a_multi_agent_worker_still_fit() {
        let classes = [
            "Cart",
            "Wishlist",
            "Inventory",
            "Session",
            "Checkout",
            "Shipment",
            "Refund",
            "Loyalty",
        ];
        let base = Facts {
            v: FACTS_VERSION,
            agents: classes
                .iter()
                .map(|c| (format!("shop.orders.{c}"), 3))
                .collect(),
            classes: classes.iter().map(|c| c.to_string()).collect(),
            provides: BTreeMap::from([
                ("quote".to_string(), "ab12cd34ef56ab78".to_string()),
                ("reserve".to_string(), "ab12cd34ef56ab78".to_string()),
                ("release".to_string(), "ab12cd34ef56ab78".to_string()),
            ]),
            expects: BTreeMap::from([(
                "shop.pricing".to_string(),
                BTreeMap::from([("price".to_string(), "ab12cd34ef56ab78".to_string())]),
            )]),
            ids: BTreeMap::from([(
                "KV".to_string(),
                "0123456789abcdef0123456789abcdef".to_string(),
            )]),
            build: Some("0123456789abcdef".into()),
            ..Default::default()
        };
        let with = Facts {
            agent_shapes: classes
                .iter()
                .map(|c| (format!("shop.orders.{c}"), "0123456789abcdef".to_string()))
                .collect(),
            ..base.clone()
        };
        let (before, after) = (base.encode().unwrap().len(), with.encode().unwrap().len());
        eprintln!(
            "facts bytes: {before} -> {after} (+{}) for 8 agents",
            after - before
        );
        assert!(after <= MAX_FACTS_BYTES);
        // About 45 bytes an agent, and the cap leaves room for dozens.
        assert!(after - before < 8 * 60, "{}", after - before);
    }

    /// #5129: a record that fits only without the surface hashes is written without them, so the
    /// version stays revertible; one that does not fit either way is still not written.
    #[test]
    fn agent_shapes_never_cost_a_version_its_facts() {
        let mut f = sample();
        // Fill to just under the cap with `provides`, then add hashes that tip it over.
        let mut i = 0;
        while f.encode().is_some_and(|t| t.len() < MAX_FACTS_BYTES - 120) {
            f.provides
                .insert(format!("service{i}"), "0123456789abcdef".into());
            i += 1;
        }
        let fits = f.encode().unwrap();
        for n in 0..8 {
            f.agent_shapes
                .insert(format!("shop.orders.Agent{n}"), "0123456789abcdef".into());
        }
        let text = f.encode().expect("still written, without the hashes");
        assert!(!text.contains("agent_shapes"), "{}", text.len());
        assert_eq!(text, fits);
        assert!(!var_args(&f).is_empty());
        // Over the cap even without them: no record, as before.
        for j in 0..400 {
            f.provides
                .insert(format!("more{j}"), "0123456789abcdef".into());
        }
        assert!(f.encode().is_none());
    }

    /// #5130: the cron set is recorded when known (empty included) and absent when not, an older
    /// reader ignores it, and a record from before it reads as "no record", never as "no crons".
    #[test]
    fn crons_distinguish_none_recorded_from_a_known_empty_set() {
        let none = sample();
        assert_eq!(none.crons, None);
        assert!(!none.encode().unwrap().contains("crons"));
        let empty = Facts {
            crons: Some(vec![]),
            ..sample()
        };
        let text = empty.encode().unwrap();
        assert!(text.contains(r#""crons":[]"#), "{text}");
        assert_eq!(Facts::decode(&text).unwrap().crons, Some(vec![]));
        let some = Facts {
            crons: Some(vec!["*/5 * * * *".into()]),
            ..sample()
        };
        let text = some.encode().unwrap();
        assert_eq!(
            Facts::decode(&text).unwrap().crons,
            Some(vec!["*/5 * * * *".to_string()])
        );
        // A record written before the field reads as unrecorded.
        let old = serde_json::to_string(&sample()).unwrap();
        assert_eq!(Facts::decode(&old).unwrap().crons, None);
        // A reader that predates the field ignores it.
        #[derive(Deserialize)]
        struct Before {
            v: u32,
        }
        assert_eq!(
            serde_json::from_str::<Before>(&text).unwrap().v,
            FACTS_VERSION
        );
    }

    /// #5130: a push records its declared crons, sorted, and `[]` when it has none.
    #[test]
    fn build_facts_records_the_declared_cron_set() {
        let build = |crons: Vec<String>| {
            build_facts(
                "shop",
                "default",
                &Resources {
                    crons,
                    ..Default::default()
                },
                &ContractsManifest::default(),
                &DeployLock::default(),
                &BTreeMap::new(),
                &bynk_project::worker_layout::WorkerLayout::identity(),
            )
        };
        assert_eq!(build(vec![]).crons, Some(vec![]));
        assert_eq!(
            build(vec!["0 * * * *".into()]).crons,
            Some(vec!["0 * * * *".to_string()])
        );
    }

    /// #5130: a record that fits only without the split-only sections is written without them,
    /// the agent shapes first and the crons only if that is not enough, so the version stays
    /// revertible. The record is padded to an exact size, so each case is the one it names.
    #[test]
    fn crons_are_cut_after_the_agent_shapes_never_the_whole_record() {
        let mut f = sample();
        let mut i = 0;
        while f.encode().is_some_and(|t| t.len() < MAX_FACTS_BYTES - 120) {
            f.provides
                .insert(format!("service{i}"), "0123456789abcdef".into());
            i += 1;
        }
        // Pad with the build identity to exactly 20 bytes under the cap: the `[]` of a known empty
        // cron set (11 bytes) still fits, a list of cron schedules does not.
        f.build = Some(String::new());
        let base = f.encode().unwrap().len();
        let target = MAX_FACTS_BYTES - 20;
        f.build = Some("x".repeat(target - base));
        let padded = f.encode().unwrap();
        assert_eq!(padded.len(), target);

        // Crons that do not fit are cut, the record is not: written as it was without them.
        f.crons = Some(vec!["*/5 * * * *".into(); 4]);
        let text = f.encode().expect("still written, without the crons");
        assert_eq!(text, padded);

        // Shapes that do not fit are cut first, and the crons, which fit, are kept.
        f.crons = Some(vec![]);
        f.agent_shapes
            .insert("shop.orders.Cart".into(), "0123456789abcdef".into());
        assert!(serde_json::to_string(&f).unwrap().len() > MAX_FACTS_BYTES);
        let text = f.encode().unwrap();
        assert!(!text.contains("agent_shapes"), "{}", text.len());
        assert!(text.contains(r#""crons":[]"#), "{text}");
        assert!(text.len() <= MAX_FACTS_BYTES);

        // Both over the cap together: the shapes go first, and the crons too when still needed.
        f.crons = Some(vec!["*/5 * * * *".into(); 4]);
        let text = f.encode().unwrap();
        assert!(!text.contains("agent_shapes") && !text.contains("crons"));
        assert_eq!(text, padded);
    }

    /// #5130: the facts of a Worker pad to an exact size so each drop case is the one it names.
    fn padded_to(under: usize) -> Facts {
        let mut f = sample();
        let mut i = 0;
        while f.encode().is_some_and(|t| t.len() < MAX_FACTS_BYTES - 150) {
            f.provides
                .insert(format!("service{i}"), "0123456789abcdef".into());
            i += 1;
        }
        f.build = Some(String::new());
        let base = f.encode().unwrap().len();
        f.build = Some("x".repeat(MAX_FACTS_BYTES - under - base));
        assert_eq!(f.encode().unwrap().len(), MAX_FACTS_BYTES - under);
        f
    }

    /// #5130: the sections only a split reads are cut one at a time, in a fixed order (agent
    /// shapes, crons, routes, custom domains), never the whole record.
    #[test]
    fn the_trigger_set_is_cut_in_a_fixed_order_after_the_agent_shapes() {
        let trigger_set = |f: &mut Facts| {
            f.crons = Some(vec![]);
            f.routes = Some(vec![]);
            f.custom_domains = Some(vec![]);
            f.agent_shapes
                .insert("shop.orders.Cart".into(), "0123456789abcdef".into());
        };
        // 25 bytes of room: the `[]` crons (11) and routes (12) fit together, the domains (20) do
        // not on top of them. Cut order: shapes, crons, routes: only the domains survive.
        let mut f = padded_to(25);
        trigger_set(&mut f);
        let text = f.encode().unwrap();
        assert!(
            !text.contains("agent_shapes") && !text.contains("crons"),
            "{text}"
        );
        assert!(!text.contains("routes"), "{text}");
        assert!(text.contains(r#""custom_domains":[]"#), "{text}");
        // 35 bytes of room: shapes then crons are enough; routes and domains are kept.
        let mut f = padded_to(35);
        trigger_set(&mut f);
        let text = f.encode().unwrap();
        assert!(
            !text.contains("agent_shapes") && !text.contains("crons"),
            "{text}"
        );
        assert!(text.contains(r#""routes":[]"#) && text.contains(r#""custom_domains":[]"#));
        // 60 bytes of room: only the agent shapes (which are bigger) go; the whole trigger set stays.
        let mut f = padded_to(60);
        trigger_set(&mut f);
        f.agent_shapes
            .insert("shop.orders.Wishlist".into(), "0123456789abcdef".into());
        let text = f.encode().unwrap();
        assert!(!text.contains("agent_shapes"), "{text}");
        assert!(
            text.contains("crons") && text.contains("routes") && text.contains("custom_domains")
        );
        assert!(text.len() <= MAX_FACTS_BYTES);
    }

    /// #5130: a group's routes and custom domains are recorded sorted; a context on its own Worker
    /// records none; no readable manifest records nothing.
    #[test]
    fn a_workers_attachments_are_recorded_sorted() {
        let root = std::env::temp_dir().join(format!("bynk-facts-attached-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("bynk.toml"),
            "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[deploy.workers.edge]\ncontexts = [\"shop.orders\"]\nroutes = [\"b.example.com/*\", \"a.example.com/*\"]\ncustom_domains = [\"z.example.com\", \"y.example.com\"]\n",
        )
        .unwrap();
        let grouped = sample().attached(&root, "edge", "default");
        assert_eq!(
            grouped.routes,
            Some(vec![
                "a.example.com/*".to_string(),
                "b.example.com/*".to_string()
            ])
        );
        assert_eq!(
            grouped.custom_domains,
            Some(vec![
                "y.example.com".to_string(),
                "z.example.com".to_string()
            ])
        );
        let staging = sample().attached(&root, "edge", "staging");
        assert_eq!(
            (staging.routes, staging.custom_domains),
            (Some(vec![]), Some(vec![])),
            "a named environment claims neither"
        );
        let alone = sample().attached(&root, "shop-pricing", "default");
        assert_eq!(
            (alone.routes, alone.custom_domains),
            (Some(vec![]), Some(vec![]))
        );
        std::fs::write(root.join("bynk.toml"), "not toml [").unwrap();
        let unreadable = sample().attached(&root, "edge", "default");
        assert_eq!((unreadable.routes, unreadable.custom_domains), (None, None));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unknown_version_or_garbage_is_no_facts() {
        assert_eq!(Facts::decode("not json"), None);
        assert_eq!(Facts::decode(r#"{"v":99}"#), None);
        assert_eq!(Facts::decode("{}"), None);
    }

    #[test]
    fn a_record_over_the_limit_is_not_written() {
        let mut f = sample();
        for i in 0..400 {
            f.provides
                .insert(format!("service{i}"), "0123456789abcdef".into());
        }
        assert!(f.encode().is_none());
        assert!(var_args(&f).is_empty());
        // #5700: with a build, its id alone, which no reader of the facts takes for a record.
        f.build = Some("w0123456789abcde".into());
        let args = var_args(&f);
        let text = args[1].strip_prefix("BYNK_DEPLOY_FACTS:").unwrap();
        assert_eq!(text, r#"{"build":"w0123456789abcde","v":0}"#);
        assert_eq!(Facts::decode(text), None);
        // The commit is kept too, since the Worker logs it.
        f.commit = Some("0f1e2d3c".into());
        assert!(var_args(&f)[1].contains(r#""commit":"0f1e2d3c""#));
    }

    #[test]
    fn var_args_set_the_variable_in_wranglers_key_colon_value_form() {
        let args = var_args(&sample());
        assert_eq!(args[0], "--var");
        assert!(
            args[1].starts_with("BYNK_DEPLOY_FACTS:{\"v\":1"),
            "{args:?}"
        );
    }

    #[test]
    fn build_facts_gathers_ids_migrations_and_this_workers_agents() {
        let mut lock = DeployLock::default();
        lock.record::<Kv>("default", "shop", "KV", KvNamespace::of("kv-1"));
        let declared = Resources {
            needs_kv: true,
            d1_databases: vec![D1Decl {
                binding: "D1_ORDERS".into(),
                name: "shop-orders".into(),
                migrations: vec!["0001_init.sql".into()],
                jurisdiction: None,
            }],
            durable_objects: vec![DurableObject {
                class: "Cart".into(),
                storage: "sqlite".into(),
                jurisdiction: None,
            }],
            ..Default::default()
        };
        let versions =
            BTreeMap::from([("shop.Cart".to_string(), 3), ("other.Thing".to_string(), 9)]);
        let f = build_facts(
            "shop",
            "default",
            &declared,
            &ContractsManifest::default(),
            &lock,
            &versions,
            &bynk_project::worker_layout::WorkerLayout::identity(),
        );
        assert_eq!(f.ids.get("KV").map(String::as_str), Some("kv-1"));
        assert_eq!(f.migrations["D1_ORDERS"], ["0001_init.sql"]);
        assert_eq!(f.agents, BTreeMap::from([("shop.Cart".to_string(), 3)]));
        assert_eq!(f.classes, ["Cart"]);
    }

    /// #3970: a declared Hyperdrive binding's recorded config id is in the facts, so
    /// `bynk revert` can tell when the config has since been replaced.
    #[test]
    fn build_facts_records_a_hyperdrive_configs_id() {
        let mut lock = DeployLock::default();
        lock.record::<Hyperdrive>(
            "default",
            "shop",
            "HYPERDRIVE_MAIN",
            HyperdriveRecord {
                name: "shop-main".into(),
                id: "id-1".into(),
                adopted: false,
                superseded: Vec::new(),
            },
        );
        let f = build_facts(
            "shop",
            "default",
            &Resources::default().hyperdrive(&["HYPERDRIVE_MAIN"]),
            &ContractsManifest::default(),
            &lock,
            &BTreeMap::new(),
            &bynk_project::worker_layout::WorkerLayout::identity(),
        );
        assert_eq!(
            f.ids.get("HYPERDRIVE_MAIN").map(String::as_str),
            Some("id-1")
        );
    }

    /// #3686: a group's Worker carries its members' agent versions, which the
    /// ledger and `bynk migrate` key by the group's directory.
    #[test]
    fn a_group_workers_facts_carry_its_members_agent_versions() {
        let groups = bynk_project::worker_groups::WorkerGroups::from([(
            "store".to_string(),
            bynk_project::worker_groups::WorkerGroup {
                contexts: vec!["shop.cart".to_string()],
                ..Default::default()
            },
        )]);
        let versions = BTreeMap::from([
            ("shop.cart.Cart".to_string(), 3),
            ("other.Thing".to_string(), 9),
        ]);
        let f = build_facts(
            "store",
            "default",
            &Resources::default(),
            &ContractsManifest::default(),
            &DeployLock::default(),
            &versions,
            &bynk_project::worker_layout::WorkerLayout::from_groups(&groups),
        );
        assert_eq!(
            f.agents,
            BTreeMap::from([("shop.cart.Cart".to_string(), 3)])
        );
    }
}
