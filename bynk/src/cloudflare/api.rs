//! The account operations, one method each (#4043, Decision A), and [`Op`], which names a call
//! and renders the arguments wrangler is run with (Decision C).

use std::collections::BTreeSet;
use std::path::Path;

use super::error::{CloudflareError, Exit, OpKind, WranglerError};
use super::rest::vectorize::IndexConfig;
use crate::deploy::Deployment;

/// Every account operation the resource kinds drive. [`super::Account`] routes each one: a
/// moved kind's to Cloudflare's REST API, the rest to wrangler ([`super::Wrangler`]). 1D.4
/// moves them one kind at a time, behind these same methods (KV first, 1D.4a).
///
/// Each method returns what its caller reads: an id, `()`, or a typed value. The policy stays
/// with the caller: "already exists means adopt" and "already gone means success" are decisions
/// a kind makes over the typed error (a REST error's code, or a refusal it settles by reading
/// the account), not the transport's.
pub(crate) trait CloudflareApi {
    /// Create the queue `name` (REST, `POST /queues`).
    fn queue_create(&self, name: &str) -> Result<(), CloudflareError>;
    /// #3898 (3c): create the event queue (or event dead-letter queue) `name` with event
    /// delivery's message retention of `retention_seconds` (REST, `POST /queues` with `settings`).
    fn event_queue_create(&self, name: &str, retention_seconds: u64)
    -> Result<(), CloudflareError>;
    /// The id of the account's queue named exactly `name`, if it has one (REST, `GET /queues`,
    /// every page read: the reference has no lookup by name).
    fn queue_find(&self, name: &str) -> Result<Option<String>, CloudflareError>;
    /// The consumers of the queue `name` (REST, `GET /queues/{id}/consumers`): `None` when the
    /// account has no queue of that name.
    fn queue_consumers(
        &self,
        name: &str,
    ) -> Result<Option<Vec<super::rest::queues::Consumer>>, CloudflareError>;
    /// #4680: the most the queue `name` averaged waiting in any minute of the last
    /// [`super::rest::queues::BACKLOG_WINDOW_MINUTES`] (GraphQL `queueBacklogAdaptiveGroups`):
    /// `None` when the account has no queue of that name. Approximate, and it lags, so it is a
    /// guard and not a count. Any failure to read it is an error, never "nothing waiting".
    fn queue_backlog(
        &self,
        name: &str,
    ) -> Result<Option<super::rest::queues::Backlog>, CloudflareError>;
    /// #4683: detach the Worker `script` from the queue `name` (REST, `DELETE
    /// /queues/{id}/consumers/{consumer_id}`), and only the consumer whose `script_name` is
    /// exactly `script`: any other consumer of the queue is left as it is. `false` when there was
    /// nothing to detach: no queue of that name, no such consumer, or one already gone.
    fn queue_detach(&self, name: &str, script: &str) -> Result<bool, CloudflareError>;
    /// Delete the queue `name`, found by name and deleted by id (REST, `DELETE /queues/{id}`):
    /// `false` when the account has no queue of that name, so nothing was deleted. Its consumers
    /// are removed first (Cloudflare refuses to delete a consumed queue, `11005`), but only when
    /// each is a Worker named in `detach`, the project's own: any other consumer refuses the
    /// delete before anything is removed (#4601).
    fn queue_delete(&self, name: &str, detach: &BTreeSet<String>) -> Result<bool, CloudflareError>;
    /// Create a KV namespace titled `title` (REST, `POST /storage/kv/namespaces`): its id.
    fn kv_create(&self, title: &str) -> Result<String, CloudflareError>;
    /// Every KV namespace id on the account, every page read (REST).
    fn kv_list(&self) -> Result<BTreeSet<String>, CloudflareError>;
    /// Delete the KV namespace `id` (REST, `DELETE /storage/kv/namespaces/{id}`).
    fn kv_delete(&self, id: &str) -> Result<(), CloudflareError>;
    /// `d1 migrations apply <binding> --remote [--env <environment>]`, from `worker_dir`, with
    /// stdin closed so wrangler takes its "yes" fallback.
    fn d1_migrations_apply(
        &self,
        worker_dir: &Path,
        binding: &str,
        environment: &str,
    ) -> Result<(), WranglerError>;
    /// Create the D1 database `name`, in `jurisdiction` when given (REST, `POST /d1/database`):
    /// its id.
    fn d1_create(&self, name: &str, jurisdiction: Option<&str>) -> Result<String, CloudflareError>;
    /// The id of the account's D1 database named exactly `name`, if it has one (REST, `GET
    /// /d1/database?name=…`, every page read).
    fn d1_find(&self, name: &str) -> Result<Option<String>, CloudflareError>;
    /// Create the R2 bucket `name`, in `jurisdiction` when given (REST, `POST /r2/buckets`).
    fn r2_create(&self, name: &str, jurisdiction: Option<&str>) -> Result<(), CloudflareError>;
    /// Whether this account holds the R2 bucket `name` in `jurisdiction` (REST, `GET
    /// /r2/buckets/{name}`): answered for a bucket of its own, and 404 for any other.
    fn r2_owned(&self, name: &str, jurisdiction: Option<&str>) -> Result<bool, CloudflareError>;
    /// The names of the account's Vectorize indexes (REST, `GET /vectorize/v2/indexes`).
    fn vectorize_names(&self) -> Result<Vec<String>, CloudflareError>;
    /// The index `name`'s dimensions and metric (REST, `GET /vectorize/v2/indexes/{name}`).
    fn vectorize_config(&self, name: &str) -> Result<IndexConfig, CloudflareError>;
    /// Create the index `name` with this configuration (REST, `POST /vectorize/v2/indexes`).
    fn vectorize_create(
        &self,
        name: &str,
        dimensions: i64,
        metric: &str,
    ) -> Result<(), CloudflareError>;
    /// The index `name`'s metadata indexes, as `property:type` (REST, `GET
    /// …/metadata_index/list`).
    fn vectorize_metadata_indexes(&self, name: &str) -> Result<Vec<String>, CloudflareError>;
    /// Enqueue a metadata index on `name` for `property` of type `ty` (REST, `POST
    /// …/metadata_index/create`).
    fn vectorize_create_metadata_index(
        &self,
        name: &str,
        property: &str,
        ty: &str,
    ) -> Result<(), CloudflareError>;
    /// Delete the index `name` (REST, `DELETE /vectorize/v2/indexes/{name}`).
    fn vectorize_delete(&self, name: &str) -> Result<(), CloudflareError>;

    // The Worker (1D.3b).

    /// `deploy [args…] [--secrets-file <f>] [--env <e>]`, from the Worker's directory: how it
    /// ended, and what it wrote to stderr when that was teed. The process control is the
    /// adapter's: stderr is copied through and kept when `tee` asks, and with a secrets file
    /// SIGINT and SIGTERM are held until wrangler exits, a SIGTERM being passed on to it, so the
    /// caller can always remove the file. The caller decides what the exit means.
    fn push(&self, call: PushCall<'_>) -> Result<PushRun, WranglerError>;
    /// `triggers deploy [--env <e>]`, from the Worker's directory.
    fn triggers_deploy(&self, worker_dir: &Path, environment: &str) -> Result<(), WranglerError>;
    /// `whoami`: `Ok` when wrangler is authenticated. Answered by the exit code alone.
    fn whoami(&self) -> Result<(), WranglerError>;
    /// `deployments list --name <name> --json`: `Ok` when the account has the Worker; the
    /// caller reads a missing one from the error ([`WranglerError::worker_not_found`]).
    fn worker_deployments(&self, name: &str) -> Result<(), WranglerError>;
    /// `rollback <version> --name <script> --message "bynk revert" --yes`.
    fn rollback(&self, script: &str, version: &str) -> Result<(), WranglerError>;

    // Versions and gradual deployments (slice 2 of `design/tracks/gradual-deployments.md`). No
    // behaviour calls these yet.

    /// `versions upload [args…] [--env <e>]`, from the Worker's directory, with
    /// `WRANGLER_OUTPUT_FILE_PATH` set: the id of the version it made, read from that file (NDJSON,
    /// the `version-upload` line). Creates a version and deploys nothing. An output file with no
    /// readable version id is an error, even after an exit of 0.
    #[allow(dead_code)] // the account seam lands before its callers (slice 4)
    fn versions_upload(
        &self,
        worker_dir: &Path,
        args: &[String],
        environment: &str,
    ) -> Result<String, CloudflareError>;
    /// `versions deploy <id>@<pct>% [<id>@<pct>%] --name <script> --message <message> -y`: make a
    /// deployment of one or two existing versions at those percentages.
    #[allow(dead_code)] // the account seam lands before its callers (slice 4)
    fn versions_deploy(
        &self,
        script: &str,
        versions: &[(&str, u32)],
        message: &str,
    ) -> Result<(), WranglerError>;
    /// `deployments status --name <script> --json`: the Worker's current deployment. An answer
    /// that is not a well-formed deployment is an error, never "no split".
    #[allow(dead_code)] // the account seam lands before its callers (slice 4)
    fn deployments_status(&self, script: &str) -> Result<Deployment, CloudflareError>;

    // Secrets.

    /// `secret list --format json [--env <e>]`, from the Worker's directory: what it printed.
    fn secret_list(&self, worker_dir: &Path, environment: &str) -> Result<String, WranglerError>;
    /// `secret put <name> [--env <e>]`, from the Worker's directory, the value on stdin and never
    /// in argv (ADR 0195 D1).
    fn secret_put(
        &self,
        worker_dir: &Path,
        name: &str,
        value: &str,
        environment: &str,
    ) -> Result<(), WranglerError>;
    /// `secret <verb> <name> --name <script>` against a deployed Worker by name, run in `dir`
    /// (an empty directory, so no project config is read), `stdin` on stdin.
    fn named_secret(
        &self,
        dir: &Path,
        verb: &str,
        script: &str,
        name: &str,
        stdin: &str,
    ) -> Result<(), WranglerError>;

    // `bynk dev`'s local state.

    /// `d1 migrations apply <binding> --local [--persist-to …]`, from the Worker's directory,
    /// stdin closed.
    fn d1_migrations_apply_local(
        &self,
        worker_dir: &Path,
        binding: &str,
        persist: &[String],
    ) -> Result<(), WranglerError>;
    /// `secrets-store secret list <store> [--persist-to …]`, from the Worker's directory, stdin
    /// closed: what it printed.
    fn secrets_store_list_local(
        &self,
        worker_dir: &Path,
        store: &str,
        persist: &[String],
    ) -> Result<String, WranglerError>;
}

/// One `wrangler deploy`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PushCall<'a> {
    pub(crate) worker_dir: &'a Path,
    pub(crate) args: &'a [String],
    /// A first deploy's secrets, uploaded with the Worker (#2055).
    pub(crate) secrets_file: Option<&'a Path>,
    pub(crate) environment: &'a str,
    /// Copy wrangler's stderr through and keep it (#3562's watch of a first deploy).
    pub(crate) tee: bool,
}

/// How a `wrangler deploy` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PushRun {
    pub(crate) exit: Exit,
    /// What wrangler wrote to stderr, when the call teed it.
    pub(crate) said: String,
    /// A signal `bynk` received while it held them for a secrets-file upload.
    pub(crate) signalled: Option<i32>,
}

/// The six Vectorize calls, as the fake logs them (over REST since 1D.4c).
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VectorizeOp<'a> {
    List,
    Get {
        name: &'a str,
    },
    Create {
        name: &'a str,
        dimensions: i64,
        metric: &'a str,
    },
    ListMetadataIndex {
        name: &'a str,
    },
    CreateMetadataIndex {
        name: &'a str,
        property: &'a str,
        ty: &'a str,
    },
    Delete {
        name: &'a str,
    },
}

/// One account call, as its wrangler arguments: what the adapter runs and what the recording fake
/// logs, so a test's call log reads as the stand-ins' `$*` always did. A call that has moved to
/// REST (KV, 1D.4a) keeps its line for the log, which logs operations, not transports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op<'a> {
    // Over REST since 1D.4d: logged by the fake, never run.
    #[cfg(test)]
    QueueCreate {
        name: &'a str,
    },
    #[cfg(test)]
    EventQueueCreate {
        name: &'a str,
        retention_seconds: u64,
    },
    #[cfg(test)]
    QueueInfo {
        name: &'a str,
    },
    #[cfg(test)]
    QueueConsumers {
        name: &'a str,
    },
    #[cfg(test)]
    QueueBacklog {
        name: &'a str,
    },
    #[cfg(test)]
    QueueDelete {
        name: &'a str,
    },
    #[cfg(test)]
    QueueDetach {
        name: &'a str,
        script: &'a str,
    },
    // Over REST since 1D.4a: logged by the fake, never run.
    #[cfg(test)]
    KvCreate {
        title: &'a str,
    },
    #[cfg(test)]
    KvList,
    #[cfg(test)]
    KvDelete {
        id: &'a str,
    },
    D1MigrationsApply {
        binding: &'a str,
        environment: &'a str,
    },
    // Over REST since 1D.4b: logged by the fake, never run.
    #[cfg(test)]
    D1Create {
        name: &'a str,
        jurisdiction: Option<&'a str>,
    },
    #[cfg(test)]
    D1List,
    #[cfg(test)]
    R2Create {
        name: &'a str,
        jurisdiction: Option<&'a str>,
    },
    #[cfg(test)]
    R2Owned {
        name: &'a str,
        jurisdiction: Option<&'a str>,
    },
    #[cfg(test)]
    Vectorize(VectorizeOp<'a>),
    Push {
        args: &'a [String],
        secrets_file: Option<&'a Path>,
        environment: &'a str,
    },
    TriggersDeploy {
        environment: &'a str,
    },
    Whoami,
    WorkerDeployments {
        name: &'a str,
    },
    Rollback {
        script: &'a str,
        version: &'a str,
    },
    #[allow(dead_code)] // no caller until slice 4
    VersionsUpload {
        args: &'a [String],
        environment: &'a str,
    },
    #[allow(dead_code)] // no caller until slice 4
    VersionsDeploy {
        script: &'a str,
        versions: &'a [(&'a str, u32)],
        message: &'a str,
    },
    #[allow(dead_code)] // no caller until slice 4
    DeploymentsStatus {
        script: &'a str,
    },
    SecretList {
        environment: &'a str,
    },
    SecretPut {
        name: &'a str,
        environment: &'a str,
    },
    NamedSecret {
        verb: &'a str,
        script: &'a str,
        name: &'a str,
    },
    D1MigrationsApplyLocal {
        binding: &'a str,
        persist: &'a [String],
    },
    SecretsStoreListLocal {
        store: &'a str,
        persist: &'a [String],
    },
}

/// `--env <environment>` for a named environment; nothing for the default one.
fn env_args(environment: &str) -> Vec<String> {
    if environment == "default" {
        Vec::new()
    } else {
        vec!["--env".to_string(), environment.to_string()]
    }
}

impl Op<'_> {
    /// The arguments wrangler is run with, its subcommand first.
    pub(crate) fn argv(&self) -> Vec<String> {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        match *self {
            // The queues' lines are the wrangler calls they made before 1D.4d, kept for the
            // fake's log; `queues info` stands for the lookup by name.
            #[cfg(test)]
            Op::QueueCreate { name } => words(&["queues", "create", name]),
            #[cfg(test)]
            Op::EventQueueCreate {
                name,
                retention_seconds,
            } => words(&[
                "queues",
                "create",
                name,
                "--message-retention-period-secs",
                &retention_seconds.to_string(),
            ]),
            #[cfg(test)]
            Op::QueueInfo { name } => words(&["queues", "info", name]),
            #[cfg(test)]
            Op::QueueDelete { name } => words(&["queues", "delete", name]),
            #[cfg(test)]
            Op::QueueConsumers { name } => words(&["queues", "consumers", name]),
            #[cfg(test)]
            Op::QueueBacklog { name } => words(&["queues", "backlog", name]),
            #[cfg(test)]
            Op::QueueDetach { name, script } => {
                words(&["queues", "consumer", "detach", name, script])
            }
            // KV's lines are the wrangler calls it made before 1D.4a, kept for the fake's log.
            #[cfg(test)]
            Op::KvCreate { title } => words(&["kv", "namespace", "create", title]),
            #[cfg(test)]
            Op::KvList => words(&["kv", "namespace", "list"]),
            #[cfg(test)]
            Op::KvDelete { id } => words(&[
                "kv",
                "namespace",
                "delete",
                "--namespace-id",
                id,
                "--skip-confirmation",
            ]),
            Op::D1MigrationsApply {
                binding,
                environment,
            } => {
                let mut argv = words(&["d1", "migrations", "apply", binding, "--remote"]);
                if environment != "default" {
                    argv.extend(words(&["--env", environment]));
                }
                argv
            }
            // D1's and R2's lines are the wrangler calls they made before 1D.4b, kept for the
            // fake's log; `r2 bucket info` stands for the ownership check that has no such call.
            #[cfg(test)]
            Op::D1Create { name, jurisdiction } => {
                let mut argv = words(&["d1", "create", name]);
                if let Some(jurisdiction) = jurisdiction {
                    argv.extend(words(&["--jurisdiction", jurisdiction]));
                }
                argv
            }
            #[cfg(test)]
            Op::D1List => words(&["d1", "list", "--json"]),
            #[cfg(test)]
            Op::R2Create { name, jurisdiction } => {
                let mut argv = words(&["r2", "bucket", "create", name]);
                if let Some(jurisdiction) = jurisdiction {
                    argv.extend(words(&["--jurisdiction", jurisdiction]));
                }
                argv
            }
            #[cfg(test)]
            Op::R2Owned { name, jurisdiction } => {
                let mut argv = words(&["r2", "bucket", "info", name]);
                if let Some(jurisdiction) = jurisdiction {
                    argv.extend(words(&["--jurisdiction", jurisdiction]));
                }
                argv
            }
            #[cfg(test)]
            Op::Vectorize(op) => {
                let mut argv = vec!["vectorize".to_string()];
                argv.extend(match op {
                    VectorizeOp::List => words(&["list", "--json"]),
                    VectorizeOp::Get { name } => words(&["get", name, "--json"]),
                    VectorizeOp::Create {
                        name,
                        dimensions,
                        metric,
                    } => words(&[
                        "create",
                        name,
                        "--dimensions",
                        &dimensions.to_string(),
                        "--metric",
                        metric,
                    ]),
                    VectorizeOp::ListMetadataIndex { name } => {
                        words(&["list-metadata-index", name, "--json"])
                    }
                    VectorizeOp::CreateMetadataIndex { name, property, ty } => words(&[
                        "create-metadata-index",
                        name,
                        "--propertyName",
                        property,
                        "--type",
                        ty,
                    ]),
                    VectorizeOp::Delete { name } => words(&["delete", name, "--force"]),
                });
                argv
            }
            Op::Push {
                args,
                secrets_file,
                environment,
            } => {
                let mut argv = words(&["deploy"]);
                argv.extend(args.iter().cloned());
                if let Some(file) = secrets_file {
                    argv.push("--secrets-file".to_string());
                    argv.push(file.to_string_lossy().into_owned());
                }
                argv.extend(env_args(environment));
                argv
            }
            Op::TriggersDeploy { environment } => {
                let mut argv = words(&["triggers", "deploy"]);
                argv.extend(env_args(environment));
                argv
            }
            Op::Whoami => words(&["whoami"]),
            Op::WorkerDeployments { name } => {
                words(&["deployments", "list", "--name", name, "--json"])
            }
            Op::Rollback { script, version } => words(&[
                "rollback",
                version,
                "--name",
                script,
                "--message",
                "bynk revert",
                "--yes",
            ]),
            Op::VersionsUpload { args, environment } => {
                let mut argv = words(&["versions", "upload"]);
                argv.extend(args.iter().cloned());
                argv.extend(env_args(environment));
                argv
            }
            Op::VersionsDeploy {
                script,
                versions,
                message,
            } => {
                let mut argv = words(&["versions", "deploy"]);
                argv.extend(versions.iter().map(|(id, pct)| format!("{id}@{pct}%")));
                argv.extend(words(&["--name", script, "--message", message, "-y"]));
                argv
            }
            Op::DeploymentsStatus { script } => {
                words(&["deployments", "status", "--name", script, "--json"])
            }
            Op::SecretList { environment } => {
                let mut argv = words(&["secret", "list", "--format", "json"]);
                argv.extend(env_args(environment));
                argv
            }
            Op::SecretPut { name, environment } => {
                let mut argv = words(&["secret", "put", name]);
                argv.extend(env_args(environment));
                argv
            }
            Op::NamedSecret { verb, script, name } => {
                words(&["secret", verb, name, "--name", script])
            }
            Op::D1MigrationsApplyLocal { binding, persist } => {
                let mut argv = words(&["d1", "migrations", "apply", binding, "--local"]);
                argv.extend(persist.iter().cloned());
                argv
            }
            Op::SecretsStoreListLocal { store, persist } => {
                let mut argv = words(&["secrets-store", "secret", "list", store]);
                argv.extend(persist.iter().cloned());
                argv
            }
        }
    }

    /// Which wrangler operation this is; `None` for a call that runs over REST.
    pub(crate) fn kind(&self) -> Option<OpKind> {
        Some(match self {
            // Over REST (1D.4d).
            #[cfg(test)]
            Op::QueueCreate { .. }
            | Op::EventQueueCreate { .. }
            | Op::QueueInfo { .. }
            | Op::QueueConsumers { .. }
            | Op::QueueBacklog { .. }
            | Op::QueueDetach { .. }
            | Op::QueueDelete { .. } => {
                return None;
            }
            // Over REST (1D.4a): never a wrangler call, so never a wrangler error.
            #[cfg(test)]
            Op::KvCreate { .. } | Op::KvList | Op::KvDelete { .. } => return None,
            Op::D1MigrationsApply { .. } => OpKind::D1MigrationsApply,
            // Over REST (1D.4b).
            #[cfg(test)]
            Op::D1Create { .. } | Op::D1List | Op::R2Create { .. } | Op::R2Owned { .. } => {
                return None;
            }
            // Over REST (1D.4c).
            #[cfg(test)]
            Op::Vectorize(_) => return None,
            Op::Push { .. } => OpKind::Push,
            Op::TriggersDeploy { .. } => OpKind::TriggersDeploy,
            Op::Whoami => OpKind::Whoami,
            Op::WorkerDeployments { .. } => OpKind::WorkerDeployments,
            Op::Rollback { .. } => OpKind::Rollback,
            Op::VersionsUpload { .. } => OpKind::VersionsUpload,
            Op::VersionsDeploy { .. } => OpKind::VersionsDeploy,
            Op::DeploymentsStatus { .. } => OpKind::DeploymentsStatus,
            Op::SecretList { .. } => OpKind::SecretList,
            Op::SecretPut { .. } => OpKind::SecretPut,
            Op::NamedSecret { .. } => OpKind::NamedSecret,
            Op::D1MigrationsApplyLocal { .. } => OpKind::D1MigrationsApplyLocal,
            Op::SecretsStoreListLocal { .. } => OpKind::SecretsStoreListLocal,
        })
    }

    /// The call as one log line: what a stand-in's `echo "$*"` printed.
    #[cfg(test)]
    pub(crate) fn line(&self) -> String {
        self.argv().join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_operation_renders_the_arguments_it_always_ran_with() {
        let cases: &[(Op<'_>, &str)] = &[
            (Op::QueueCreate { name: "jobs" }, "queues create jobs"),
            (Op::QueueInfo { name: "jobs" }, "queues info jobs"),
            (Op::QueueDelete { name: "jobs" }, "queues delete jobs"),
            (Op::QueueConsumers { name: "jobs" }, "queues consumers jobs"),
            (
                Op::QueueDetach {
                    name: "jobs",
                    script: "shop",
                },
                "queues consumer detach jobs shop",
            ),
            (Op::KvCreate { title: "api" }, "kv namespace create api"),
            (Op::KvList, "kv namespace list"),
            (
                Op::KvDelete { id: "0a" },
                "kv namespace delete --namespace-id 0a --skip-confirmation",
            ),
            (
                Op::D1MigrationsApply {
                    binding: "DB",
                    environment: "default",
                },
                "d1 migrations apply DB --remote",
            ),
            (
                Op::D1MigrationsApply {
                    binding: "DB",
                    environment: "staging",
                },
                "d1 migrations apply DB --remote --env staging",
            ),
            (
                Op::D1Create {
                    name: "db",
                    jurisdiction: None,
                },
                "d1 create db",
            ),
            (
                Op::D1Create {
                    name: "db",
                    jurisdiction: Some("eu"),
                },
                "d1 create db --jurisdiction eu",
            ),
            (Op::D1List, "d1 list --json"),
            (
                Op::R2Create {
                    name: "b",
                    jurisdiction: None,
                },
                "r2 bucket create b",
            ),
            (
                Op::R2Create {
                    name: "b",
                    jurisdiction: Some("eu"),
                },
                "r2 bucket create b --jurisdiction eu",
            ),
            (Op::Vectorize(VectorizeOp::List), "vectorize list --json"),
            (
                Op::Vectorize(VectorizeOp::Get { name: "i" }),
                "vectorize get i --json",
            ),
            (
                Op::Vectorize(VectorizeOp::Create {
                    name: "i",
                    dimensions: 768,
                    metric: "cosine",
                }),
                "vectorize create i --dimensions 768 --metric cosine",
            ),
            (
                Op::Vectorize(VectorizeOp::ListMetadataIndex { name: "i" }),
                "vectorize list-metadata-index i --json",
            ),
            (
                Op::Vectorize(VectorizeOp::CreateMetadataIndex {
                    name: "i",
                    property: "p",
                    ty: "string",
                }),
                "vectorize create-metadata-index i --propertyName p --type string",
            ),
            (
                Op::Vectorize(VectorizeOp::Delete { name: "i" }),
                "vectorize delete i --force",
            ),
        ];
        for (op, line) in cases {
            assert_eq!(op.line(), *line);
        }
        let args = ["--var".to_string(), "A:1".to_string()];
        let persist = ["--persist-to".to_string(), "state".to_string()];
        let file = Path::new("/tmp/s/secrets.json");
        let tagged = [
            "--tag".to_string(),
            "bynk-b1".to_string(),
            "--message".to_string(),
            "bynk split".to_string(),
            "--var".to_string(),
            "A:1".to_string(),
        ];
        let rest: &[(Op<'_>, &str)] = &[
            (
                Op::Push {
                    args: &[],
                    secrets_file: None,
                    environment: "default",
                },
                "deploy",
            ),
            (
                Op::Push {
                    args: &args,
                    secrets_file: Some(file),
                    environment: "staging",
                },
                "deploy --var A:1 --secrets-file /tmp/s/secrets.json --env staging",
            ),
            (
                Op::TriggersDeploy {
                    environment: "staging",
                },
                "triggers deploy --env staging",
            ),
            (Op::Whoami, "whoami"),
            (
                Op::WorkerDeployments { name: "billing" },
                "deployments list --name billing --json",
            ),
            (
                Op::Rollback {
                    script: "s",
                    version: "v",
                },
                "rollback v --name s --message bynk revert --yes",
            ),
            (
                Op::VersionsUpload {
                    args: &[],
                    environment: "default",
                },
                "versions upload",
            ),
            (
                Op::VersionsUpload {
                    args: &tagged,
                    environment: "staging",
                },
                "versions upload --tag bynk-b1 --message bynk split --var A:1 --env staging",
            ),
            (
                Op::VersionsDeploy {
                    script: "shop",
                    versions: &[("9b1c", 90), ("4e7a", 10)],
                    message: "bynk split",
                },
                "versions deploy 9b1c@90% 4e7a@10% --name shop --message bynk split -y",
            ),
            (
                Op::VersionsDeploy {
                    script: "shop",
                    versions: &[("4e7a", 100)],
                    message: "bynk split promote",
                },
                "versions deploy 4e7a@100% --name shop --message bynk split promote -y",
            ),
            (
                Op::DeploymentsStatus { script: "shop" },
                "deployments status --name shop --json",
            ),
            (
                Op::SecretList {
                    environment: "default",
                },
                "secret list --format json",
            ),
            (
                Op::SecretPut {
                    name: "T",
                    environment: "staging",
                },
                "secret put T --env staging",
            ),
            (
                Op::NamedSecret {
                    verb: "delete",
                    script: "s",
                    name: "K",
                },
                "secret delete K --name s",
            ),
            (
                Op::D1MigrationsApplyLocal {
                    binding: "DB",
                    persist: &persist,
                },
                "d1 migrations apply DB --local --persist-to state",
            ),
            (
                Op::SecretsStoreListLocal {
                    store: "st",
                    persist: &[],
                },
                "secrets-store secret list st",
            ),
        ];
        for (op, line) in rest {
            assert_eq!(op.line(), *line);
        }
    }
}
