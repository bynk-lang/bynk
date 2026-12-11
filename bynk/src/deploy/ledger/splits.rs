//! #5127: a gradual deployment as the ledger records it (a child of `ledger`, which keeps the
//! environment's fields private). `design/tracks/gradual-deployments.md` §4.1 and the ADR
//! "A split is recorded in the ledger as `splits`, and the account is the truth".
//!
//! Nothing creates a split yet: the entry is read, written and shown (slice 1), and the account
//! seam and the commands that make one come in later slices.

use super::*;

/// One Worker's open split: the version it served at (100 − `percentage`)% before, the version
/// being rolled out, and how much of the traffic the candidate has.
///
/// `percentage = 0` means *uploaded, not yet routed*, never a live 0% deployment. The optional
/// fields carry what later checks need while the split is open, so none has to ask the account
/// for what the ledger knew at upload; every one is `default`ed and omitted when empty.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct SplitRecord {
    /// The Cloudflare version id serving `100 - percentage` of the traffic.
    pub(crate) stable: String,
    /// The Cloudflare version id serving `percentage` of the traffic. Empty while the entry only
    /// records what the run is about to change (`accepts`) and no candidate is uploaded yet
    /// (D11(a), ruling 6): defaulted and omitted when empty, so an entry with a candidate and a
    /// ledger from before the field read and write as they did.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) candidate: String,
    /// An integer from 0 to 99; 0 is "uploaded, not yet routed". A ledger naming another value
    /// does not read ([`MAX_PERCENTAGE`]), so what later slices compute from it (`100 -
    /// percentage`) cannot underflow.
    #[serde(deserialize_with = "in_range")]
    pub(crate) percentage: u8,
    /// The deployment id that made the split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) deployment: Option<String>,
    /// The candidate's `provides` hashes, as [`WorkerRecord::contracts`] holds the stable's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) contracts: BTreeMap<String, String>,
    /// The candidate's `expects`, as [`WorkerRecord::expects`] holds the stable's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) expects: Expects,
    /// The contract each declared foreign caller may call the candidate at (actor → service →
    /// hash), as [`WorkerRecord::foreign`] holds the stable's: moved into the Worker's record by a
    /// promotion, so the next push's foreign check compares against what serves (#5132).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) foreign: BTreeMap<String, BTreeMap<String, String>>,
    /// Which context owns each contract the candidate provides, as
    /// [`WorkerRecord::contract_owners`] holds the stable's (#5132).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) contract_owners: BTreeMap<String, String>,
    /// The candidate's build identity (#5049).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) build: Option<String>,
    /// The candidate's sampling rate in parts per million (#5052); absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) trace_sample: Option<u32>,
    /// D11(a): the older contracts this split added to `bynk.contracts.lock` so the candidate
    /// callee answers the stable callers (context → service → hashes), and only those it added,
    /// never an entry that was already there. Written **before** the lock is, so a run that stops
    /// between the two leaves a record of exactly what the lock may or may not hold: a revert
    /// removes these and nothing else, and a promote leaves the lock alone.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) accepts: Accepts,
    /// D11(b): the version overrides baked into this candidate caller's `BYNK_SPLIT_PINS` when it
    /// was uploaded: each split callee's Worker key to the version id of that callee's candidate.
    /// A resume or an adjustment compares it with the callee's candidate now and refuses
    /// (`bynk.split.pin_stale`) if they differ. Empty for a Worker that pins nothing, and omitted.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) pins: BTreeMap<String, String>,
}

/// The older contracts a split added to `bynk.contracts.lock`: context → service → hashes.
pub(crate) type Accepts = BTreeMap<String, BTreeMap<String, Vec<String>>>;

impl SplitRecord {
    /// Recorded before any candidate was uploaded: only `accepts` and the stable are known.
    pub(crate) fn is_pending(&self) -> bool {
        self.candidate.is_empty()
    }
}

/// The largest share a candidate can have while the stable still serves some: 100 is a promote.
const MAX_PERCENTAGE: u8 = 99;

fn in_range<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    let percentage = u8::deserialize(deserializer)?;
    if percentage > MAX_PERCENTAGE {
        return Err(serde::de::Error::custom(format!(
            "a split's `percentage` is {percentage}; it must be 0 to {MAX_PERCENTAGE} (0 is uploaded, not yet routed)"
        )));
    }
    Ok(percentage)
}

impl DeployLock {
    /// The splits open in `environment`, by Worker key.
    pub(crate) fn splits(&self, environment: &str) -> &BTreeMap<String, SplitRecord> {
        static NONE: BTreeMap<String, SplitRecord> = BTreeMap::new();
        self.environments
            .get(environment)
            .map_or(&NONE, |env| &env.splits)
    }

    /// #5130: the shape filed under `hash`, trusted only while it hashes to it (`bynk.split.*`
    /// contract checks look both sides of a pair up by the hash a version records).
    pub(crate) fn shape_of(&self, hash: &str) -> Option<ServiceShape> {
        self.shape_for(hash)
    }

    /// #5130: what the ledger records `worker` provides and was compiled against, as of its last
    /// push; `None` unless both are recorded (a push from before either was).
    pub(crate) fn live_contract_record(
        &self,
        environment: &str,
        worker: &str,
    ) -> Option<(&BTreeMap<String, String>, &Expects)> {
        let record = self.environments.get(environment)?.workers.get(worker)?;
        Some((record.contracts.as_ref()?, record.expects.as_ref()?))
    }

    /// #5132: promote `worker`'s split (§8.1 step 6): the candidate's contracts, expects, build and
    /// sampling rate replace the Worker's record, and the split entry is removed, in this one
    /// change, with its foreign-caller contracts and contract owners. `false` (and nothing
    /// changed) when there is no split or no record of the Worker. What a push also records that a
    /// promotion does not touch cannot differ between the two versions: a Worker that consumes a
    /// queue, or whose resources changed, is not splittable (`bynk.split.unsupported_surface`,
    /// `bynk.split.resource_changed`), so `consumes`, the class tombstones and the resource ids
    /// are the stable's and the candidate's alike.
    pub(crate) fn promote_split(&mut self, environment: &str, worker: &str) -> bool {
        let Some(env) = self.environments.get_mut(environment) else {
            return false;
        };
        if !env.splits.contains_key(worker) || !env.workers.contains_key(worker) {
            return false;
        }
        let split = env.splits.remove(worker).unwrap_or_default();
        if let Some(record) = env.workers.get_mut(worker) {
            record.contracts = Some(split.contracts);
            record.expects = Some(split.expects);
            record.foreign = split.foreign;
            record.contract_owners = split.contract_owners;
            record.build = split.build;
            record.trace_sample = split.trace_sample;
            // D11(c): the promoted version still carries its `BYNK_SPLIT_PINS` (a promote does not
            // re-upload), so the Worker's record keeps what they name.
            record.pins = split.pins;
        }
        true
    }

    /// D11(c): the version overrides `worker`'s live version carries: callee Worker key → the
    /// version id its `BYNK_SPLIT_PINS` names. Empty when it carries none.
    pub(crate) fn live_pins(&self, environment: &str, worker: &str) -> &BTreeMap<String, String> {
        static NONE: BTreeMap<String, String> = BTreeMap::new();
        self.environments
            .get(environment)
            .and_then(|env| env.workers.get(worker))
            .map_or(&NONE, |record| &record.pins)
    }

    /// D11(c): every Worker whose **live** version carries a pin, with what it pins, in the
    /// environment: the callers a later split of a callee must consider.
    pub(crate) fn all_live_pins(
        &self,
        environment: &str,
    ) -> impl Iterator<Item = (&str, &BTreeMap<String, String>)> {
        self.environments
            .get(environment)
            .into_iter()
            .flat_map(|env| env.workers.iter())
            .filter(|(_, record)| !record.pins.is_empty())
            .map(|(worker, record)| (worker.as_str(), &record.pins))
    }

    /// #5133 (§8.4): the ledger as it would stand if every open split in `environment` were
    /// promoted: each split Worker's record is its candidate's. `Ok(None)` when no split is open.
    /// A `--context` deploy of another Worker is held to both versions of each split Worker (§6.2):
    /// to the ledger as it is (the stable's records) and to this one (the candidate's). A ledger
    /// that cannot be copied, or a split whose Worker has no record of its own, is an `Err`, never
    /// "no split": the check that wanted it must not be skipped.
    pub(crate) fn as_if_promoted(&self, environment: &str) -> Result<Option<DeployLock>, String> {
        let open: Vec<String> = self.splits(environment).keys().cloned().collect();
        if open.is_empty() {
            return Ok(None);
        }
        let mut promoted = toml::to_string(self)
            .map_err(|e| e.to_string())
            .and_then(|text| toml::from_str::<DeployLock>(&text).map_err(|e| e.to_string()))
            .map_err(|e| {
                format!("could not copy bynk.deploy.lock to check the open splits ({e})")
            })?;
        for worker in &open {
            if !promoted.promote_split(environment, worker) {
                return Err(format!(
                    "`{worker}` has an open split but bynk.deploy.lock has no record of the Worker itself, so its candidate cannot be checked against"
                ));
            }
        }
        Ok(Some(promoted))
    }

    /// #5133: remove `worker`'s split from `environment`, leaving the Worker's own record as it is
    /// (a revert of a split goes back to the stable, which the record always described). `false`
    /// when there was none.
    pub(crate) fn remove_split(&mut self, environment: &str, worker: &str) -> bool {
        self.environments
            .get_mut(environment)
            .is_some_and(|env| env.splits.remove(worker).is_some())
    }

    /// Record `worker`'s split in `environment`, replacing any earlier record of it.
    pub(crate) fn record_split(&mut self, environment: &str, worker: &str, split: SplitRecord) {
        self.environments
            .entry(environment.to_string())
            .or_default()
            .splits
            .insert(worker.to_string(), split);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock_path(label: &str) -> std::path::PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "bynk-splits-{label}-{}-{unique}.deploy.lock",
            std::process::id()
        ))
    }

    fn full_split() -> SplitRecord {
        SplitRecord {
            stable: "9b1c".into(),
            candidate: "4e7a".into(),
            percentage: 10,
            deployment: Some("d3f".into()),
            contracts: BTreeMap::from([("Quote".into(), "ab12".into())]),
            expects: BTreeMap::from([(
                "shop.pricing".into(),
                BTreeMap::from([("Quote".into(), "ab12".into())]),
            )]),
            foreign: BTreeMap::from([(
                "partner".into(),
                BTreeMap::from([("Quote".into(), "ab12".into())]),
            )]),
            contract_owners: BTreeMap::from([("Quote".into(), "shop.pricing".into())]),
            build: Some("b-1".into()),
            trace_sample: Some(1000),
            accepts: BTreeMap::from([(
                "shop.pricing".into(),
                BTreeMap::from([("Quote".into(), vec!["9f00".into(), "a1b2".into()])]),
            )]),
            pins: BTreeMap::from([("shop-pricing".into(), "7c1d".into())]),
        }
    }

    /// D11(c): a promote moves the split's pins into the Worker's own record, which an ordinary push
    /// then clears; a Worker with none writes no `pins` key.
    #[test]
    fn a_promote_keeps_the_pins_on_the_worker_and_a_push_clears_them() {
        let path = lock_path("pins");
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_deployed("default", "shop-web", Some(BTreeMap::new()));
        let text = toml::to_string_pretty(&lock).unwrap();
        assert!(!text.contains("pins"), "{text}");
        lock.record_split(
            "default",
            "shop-web",
            SplitRecord {
                stable: "s".into(),
                candidate: "c".into(),
                percentage: 10,
                pins: BTreeMap::from([("shop-orders".into(), "v-orders".into())]),
                ..SplitRecord::default()
            },
        );
        assert!(lock.promote_split("default", "shop-web"));
        assert_eq!(
            lock.live_pins("default", "shop-web")["shop-orders"],
            "v-orders"
        );
        assert_eq!(
            lock.all_live_pins("default")
                .map(|(w, _)| w)
                .collect::<Vec<_>>(),
            ["shop-web"]
        );
        write_lock(&path, &lock).unwrap();
        let read = read_lock(&path).unwrap();
        assert_eq!(
            read.live_pins("default", "shop-web")["shop-orders"],
            "v-orders"
        );
        assert_eq!(read.environments, lock.environments);
        // An ordinary push records a new version, which carries no pins.
        lock.record_deployed("default", "shop-web", Some(BTreeMap::new()));
        assert!(lock.live_pins("default", "shop-web").is_empty());
        assert!(lock.all_live_pins("default").next().is_none());
        let _ = std::fs::remove_file(path);
    }

    /// A ledger with no split writes exactly what it wrote before the field existed.
    #[test]
    fn a_ledger_with_no_split_writes_no_splits_table() {
        let path = lock_path("none");
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.environments.entry("default".into()).or_default();
        write_lock(&path, &lock).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("splits"), "{text}");
        assert!(text.starts_with("version = 1\n"), "{text}");
        let _ = std::fs::remove_file(path);
    }

    /// A recorded split round-trips with every field, and the ledger stays version 1: an older
    /// bynk reads it, ignoring the table, because the account is the truth about a split.
    #[test]
    fn a_recorded_split_round_trips_and_the_version_stays_1() {
        let path = lock_path("round-trip");
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_split("default", "shop-orders", full_split());
        write_lock(&path, &lock).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("version = 1\n"), "{text}");
        assert!(
            text.contains("[environments.default.splits.shop-orders]")
                && text.contains("stable = \"9b1c\"")
                && text.contains("candidate = \"4e7a\"")
                && text.contains("percentage = 10"),
            "{text}"
        );
        let read = read_lock(&path).unwrap();
        assert_eq!(
            read.splits("default").get("shop-orders"),
            Some(&full_split())
        );
        assert_eq!(read.environments, lock.environments);
        assert!(read.splits("staging").is_empty());
        let _ = std::fs::remove_file(path);
    }

    /// D11(a): the split's entry as it is written **before** any candidate exists (the stable and
    /// what the split adds to `bynk.contracts.lock`) round-trips, writes no `candidate` key, and
    /// is pending; with a candidate it is not. The ledger version stays 1.
    #[test]
    fn an_entry_with_accepts_and_no_candidate_round_trips() {
        let path = lock_path("pending");
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        let pending = SplitRecord {
            stable: "9b1c".into(),
            accepts: BTreeMap::from([(
                "shop.orders".into(),
                BTreeMap::from([("price".into(), vec!["ab12".into()])]),
            )]),
            ..SplitRecord::default()
        };
        assert!(pending.is_pending());
        lock.record_split("default", "shop-orders", pending.clone());
        write_lock(&path, &lock).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("version = 1\n"), "{text}");
        assert!(!text.contains("candidate"), "{text}");
        assert!(text.contains("accepts") && text.contains("ab12"), "{text}");
        let read = read_lock(&path).unwrap();
        assert_eq!(read.splits("default").get("shop-orders"), Some(&pending));
        assert!(!full_split().is_pending());
        let _ = std::fs::remove_file(path);
    }

    /// A split with no `accepts` writes no `accepts` key: an entry from before the field is
    /// byte-identical, so a ledger with no contract change in its split is unchanged.
    #[test]
    fn a_split_with_no_accepts_writes_no_accepts_key() {
        let path = lock_path("no-accepts");
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_split(
            "default",
            "api",
            SplitRecord {
                accepts: BTreeMap::new(),
                ..full_split()
            },
        );
        write_lock(&path, &lock).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("accepts"), "{text}");
        let _ = std::fs::remove_file(path);
    }

    /// The optional fields are omitted when empty, and a minimal entry (as the first step of a
    /// split writes it: uploaded, not routed) reads back.
    #[test]
    fn a_minimal_split_writes_only_its_three_fields() {
        let path = lock_path("minimal");
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        let minimal = SplitRecord {
            stable: "9b1c".into(),
            candidate: "4e7a".into(),
            percentage: 0,
            ..SplitRecord::default()
        };
        lock.record_split("default", "api", minimal.clone());
        write_lock(&path, &lock).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for absent in [
            "deployment",
            "contracts",
            "expects",
            "build",
            "trace_sample",
        ] {
            assert!(!text.contains(absent), "{absent} written: {text}");
        }
        assert_eq!(read_lock(&path).unwrap().splits("default")["api"], minimal);
        let _ = std::fs::remove_file(path);
    }

    /// A percentage outside 0 to 99 is a ledger that does not read, with a message saying why.
    #[test]
    fn a_percentage_outside_0_to_99_does_not_read() {
        for bad in ["100", "150", "256", "-1"] {
            let text = format!(
                "version = 1\n\n[environments.default.splits.api]\nstable = \"a\"\ncandidate = \"b\"\npercentage = {bad}\n"
            );
            let err = toml::from_str::<DeployLock>(&text).unwrap_err().to_string();
            assert!(
                err.contains("percentage") || err.contains("u8"),
                "{bad}: {err}"
            );
        }
        let err = toml::from_str::<DeployLock>(
            "version = 1\n\n[environments.default.splits.api]\nstable = \"a\"\ncandidate = \"b\"\npercentage = 100\n",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("must be 0 to 99"), "{err}");
        assert!(
            toml::from_str::<DeployLock>(
                "version = 1\n\n[environments.default.splits.api]\nstable = \"a\"\ncandidate = \"b\"\npercentage = 99\n"
            )
            .is_ok()
        );
    }

    /// A ledger written before splits (and one with unknown tables) reads with none open.
    #[test]
    fn an_older_ledger_reads_with_no_splits() {
        let lock: DeployLock =
            toml::from_str("version = 1\n\n[environments.default.workers.api]\ndeployed = true\n")
                .unwrap();
        assert!(lock.splits("default").is_empty());
    }

    /// A split does not change the version the ledger is written as (unlike an open agent move).
    #[test]
    fn a_split_does_not_bump_the_lock_version() {
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_split("default", "api", full_split());
        assert_eq!(lock.written_version(), lock_version());
        assert_eq!(lock_version(), 1);
    }

    /// #5132: a promotion moves the candidate's record into the Worker's in one change: its
    /// contracts, expects, foreign contracts, contract owners, build and sampling rate replace the
    /// stable's, and the split goes. The Worker's other fields stay.
    #[test]
    fn promoting_a_split_moves_the_candidates_record_into_the_workers() {
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_deployed(
            "default",
            "shop",
            Some(BTreeMap::from([("Quote".to_string(), "old".to_string())])),
        );
        lock.record_expects("default", "shop", BTreeMap::new());
        lock.record_script("default", "shop", "shop-script");
        lock.record_contract_owners(
            "default",
            "shop",
            BTreeMap::from([("Quote".to_string(), "shop.old".to_string())]),
        );
        lock.record_foreign(
            "default",
            "shop",
            BTreeMap::from([(
                "partner".to_string(),
                BTreeMap::from([("q".into(), "old".into())]),
            )]),
        );
        let split = full_split();
        lock.record_split("default", "shop", split.clone());
        assert!(lock.promote_split("default", "shop"));
        assert!(lock.splits("default").is_empty());
        let (contracts, expects) = lock.live_contract_record("default", "shop").unwrap();
        assert_eq!(contracts, &split.contracts);
        assert_eq!(expects, &split.expects);
        assert_eq!(lock.live_foreign("default", "shop"), Some(&split.foreign));
        let built = lock.recorded_built("default", "shop").unwrap();
        assert_eq!(built.build, split.build);
        assert_eq!(built.trace_sample, split.trace_sample);
        assert_eq!(
            lock.contract_owners_of("default", "shop"),
            split.contract_owners
        );
        assert!(lock.is_deployed("default", "shop"));
    }

    /// Nothing to promote: no split, or a split whose Worker has no record, changes nothing and
    /// says so.
    #[test]
    fn promoting_without_a_split_or_a_worker_record_changes_nothing() {
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_deployed("default", "shop", Some(BTreeMap::new()));
        assert!(!lock.promote_split("default", "shop"), "no split");
        lock.record_split("default", "ghost", full_split());
        assert!(!lock.promote_split("default", "ghost"), "no Worker record");
        assert_eq!(
            lock.splits("default").len(),
            1,
            "the split is left in place"
        );
        assert!(
            !lock.promote_split("elsewhere", "shop"),
            "no such environment"
        );
    }

    /// #5133: the ledger as if every split were promoted holds each candidate's record, leaves the
    /// real ledger alone, and is `None` when no split is open.
    #[test]
    fn the_ledger_as_if_promoted_holds_the_candidates_and_leaves_the_real_one_alone() {
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_deployed(
            "default",
            "shop",
            Some(BTreeMap::from([("Quote".to_string(), "old".to_string())])),
        );
        assert!(lock.as_if_promoted("default").unwrap().is_none());
        lock.record_split("default", "shop", full_split());
        let promoted = lock.as_if_promoted("default").unwrap().unwrap();
        assert_eq!(
            promoted.live_contracts("default", "shop").unwrap()["Quote"],
            "ab12"
        );
        assert!(promoted.splits("default").is_empty());
        assert_eq!(
            lock.live_contracts("default", "shop").unwrap()["Quote"],
            "old"
        );
        assert_eq!(lock.splits("default").len(), 1);
        assert!(lock.as_if_promoted("staging").unwrap().is_none());
    }

    /// A split whose Worker has no record of its own cannot be checked against: an error, not
    /// "no split".
    #[test]
    fn a_split_without_a_worker_record_is_an_error_not_no_split() {
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_split("default", "ghost", full_split());
        let err = lock.as_if_promoted("default").unwrap_err();
        assert!(
            err.contains("`ghost`") && err.contains("no record"),
            "{err}"
        );
    }
}
