//! #5049, #5052: what a push records about how its Worker was built, in the ledger's record of it
//! (a child of `ledger`, which keeps the record's fields private).

use super::*;

impl DeployLock {
    /// #5049, #5052: record how `worker`'s push was built. Called right after
    /// [`DeployLock::record_deployed`], which clears the previous push's.
    pub(crate) fn record_built(
        &mut self,
        environment: &str,
        worker: &str,
        built: &super::facts::Built,
    ) {
        if let Some(record) = self
            .environments
            .get_mut(environment)
            .and_then(|env| env.workers.get_mut(worker))
        {
            record.build.clone_from(&built.build);
            record.trace_sample = built.trace_sample;
        }
    }

    /// #5700: the build recorded for each Worker deployed to `environment`, by the Worker's key and,
    /// for a group's Worker, by each member's directory name too: a test target names either. `None`
    /// when nothing was deployed there. A Worker whose record has no build is left out.
    pub(crate) fn recorded_builds(&self, environment: &str) -> Option<BTreeMap<String, String>> {
        let workers = &self.environments.get(environment)?.workers;
        let mut builds = BTreeMap::new();
        for (worker, record) in workers {
            let Some(build) = &record.build else { continue };
            for context in &record.contexts {
                builds.insert(context.replace('.', "-"), build.clone());
            }
            builds.insert(worker.clone(), build.clone());
        }
        (!workers.is_empty()).then_some(builds)
    }

    /// #5049, #5052: how `worker`'s last recorded push in `environment` was built; `None` when the
    /// ledger has no record of the Worker. Its fields are `None` for a push that recorded none.
    pub(crate) fn recorded_built(
        &self,
        environment: &str,
        worker: &str,
    ) -> Option<super::facts::Built> {
        let record = self.environments.get(environment)?.workers.get(worker)?;
        Some(super::facts::Built {
            build: record.build.clone(),
            trace_sample: record.trace_sample,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy::facts::Built;

    /// #5700: a Worker's build is found by the name a test target gives it: its key, or for a
    /// group's Worker any member's. One with no recorded build is left out, and an environment
    /// nothing was deployed to is `None`, not an empty record.
    #[test]
    fn recorded_builds_are_keyed_by_worker_and_by_member() {
        let mut lock = DeployLock::default();
        for (worker, build) in [("shop", Some("b1")), ("edge", Some("b2")), ("old", None)] {
            lock.record_deployed("staging", worker, None);
            let build = build.map(String::from);
            lock.record_built(
                "staging",
                worker,
                &Built {
                    build,
                    trace_sample: None,
                },
            );
        }
        lock.record_members("staging", "edge", &["web.pages".into(), "api".into()]);
        let builds = lock.recorded_builds("staging").unwrap();
        let pairs: Vec<(&str, &str)> = builds
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("api", "b2"),
                ("edge", "b2"),
                ("shop", "b1"),
                ("web-pages", "b2")
            ]
        );
        assert_eq!(lock.recorded_builds("production"), None);
    }
}
