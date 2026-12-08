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
    /// The Cloudflare version id serving `percentage` of the traffic.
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
    /// The candidate's build identity (#5049).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) build: Option<String>,
    /// The candidate's sampling rate in parts per million (#5052); absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) trace_sample: Option<u32>,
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
    /// change. `false` (and nothing changed) when there is no split or no record of the Worker.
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
            record.build = split.build;
            record.trace_sample = split.trace_sample;
        }
        true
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
            build: Some("b-1".into()),
            trace_sample: Some(1000),
        }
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
}
