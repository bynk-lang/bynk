//! Where the ledger records each Worker as deployed: its environments, its script name and its
//! Cloudflare account.

use super::*;

impl DeployLock {
    /// State-migrations S4 (#2259): every environment this ledger records
    /// `worker` as pushed in, sorted. A floor-raising `bynk migrate sweep`
    /// must cover all of them.
    pub(crate) fn deployed_environments(&self, worker: &str) -> Vec<String> {
        self.environments
            .iter()
            .filter(|(env, _)| self.is_deployed(env, worker))
            .map(|(env, _)| env.clone())
            .collect()
    }

    /// #3562: record the script name `worker` was pushed under, when it is not
    /// the key ([`WorkerRecord::script`]). Called right after
    /// [`DeployLock::record_deployed`].
    pub(crate) fn record_script(&mut self, environment: &str, worker: &str, script: &str) {
        if let Some(record) = self
            .environments
            .get_mut(environment)
            .and_then(|env| env.workers.get_mut(worker))
        {
            record.script = (script != worker).then(|| script.to_string());
        }
    }

    /// #5575: record the account `worker` was pushed to ([`WorkerRecord::account`]). Called right
    /// after [`DeployLock::record_deployed`], which starts the record afresh.
    pub(crate) fn record_account(
        &mut self,
        environment: &str,
        worker: &str,
        account: Option<String>,
    ) {
        if let Some(record) = self
            .environments
            .get_mut(environment)
            .and_then(|env| env.workers.get_mut(worker))
        {
            record.account = account;
        }
    }

    /// #5575: the account each deployed Worker was last pushed to, where recorded, by environment
    /// and Worker key.
    pub(crate) fn recorded_accounts(&self) -> BTreeMap<(String, String), String> {
        self.environments
            .iter()
            .flat_map(|(env, e)| e.workers.iter().map(move |(w, r)| (env, w, r)))
            .filter_map(|(env, w, r)| Some(((env.clone(), w.clone()), r.account.clone()?)))
            .collect()
    }
}
