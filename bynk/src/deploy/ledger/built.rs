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
