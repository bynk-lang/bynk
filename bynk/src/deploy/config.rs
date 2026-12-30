use super::*;

// ---------------------------------------------------------------------------
// What one context declares: the resources to provision and the bindings to
// order against (slices 1 and 2)
// ---------------------------------------------------------------------------

/// The settings of a generated `wrangler.toml` that `deploy` acts on and the
/// build's binding model does not carry: the queues a Worker consumes, its
/// Durable Object `exports`, and the Email Routing `addresses`.
///
/// A Worker's *bindings* are not read from the file (1C.3b, #4040): the file is
/// the same process's rendering of the `WorkerBindings` the build holds, and
/// [`declared_bindings`] reads the model directly. What is left here is what
/// the model never held. ADR 0193 D3's guarantee, that the plan and the upload
/// never describe different projects, rests on there being one source for both.
#[derive(Debug, Default, Deserialize)]
struct WorkerSettings {
    #[serde(default)]
    queues: QueueBindings,
    /// #1796: Cloudflare's declarative `exports` map, keyed by class name —
    /// what replaced the `[[migrations]]` this struct used to read.
    #[serde(default)]
    exports: BTreeMap<String, Export>,
    /// #3328: the top-level `addresses` of the `from email` services, the
    /// Email Routing rules wrangler reconciles on every deploy.
    #[serde(default)]
    addresses: Vec<String>,
    /// #3786: the cron schedules, from `[triggers] crons`.
    #[serde(default)]
    triggers: TriggerSettings,
    /// #3786: `workers_dev`, when the emitter wrote it.
    #[serde(default)]
    workers_dev: Option<bool>,
    /// #5130: the `[assets]` table, which is there exactly when the Worker serves static assets.
    #[serde(default)]
    assets: Option<toml::Value>,
    /// #3517: the `[[tail_consumers]]` of the Worker, each naming a Worker by its script name.
    #[serde(default)]
    tail_consumers: Vec<TailConsumerEntry>,
}

/// #3517: one `[[tail_consumers]]` entry of an emitted config.
#[derive(Debug, Default, Deserialize)]
struct TailConsumerEntry {
    service: String,
}

/// #3786: the `[triggers]` table of an emitted config.
#[derive(Debug, Default, Deserialize)]
struct TriggerSettings {
    #[serde(default)]
    crons: Vec<String>,
}

/// #3302: one `Email` instance's sender restriction, as the emitted config
/// declares it. Checked, never configured: `bynk deploy` asks the account
/// whether each address's domain has Email Sending enabled and fails when one
/// does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EmailSendersDecl {
    /// `EMAIL_<SNAKE>`, the instance's binding.
    pub(crate) binding: String,
    /// Each address the instance may send as, as `@allowedSenders` wrote it.
    pub(crate) senders: Vec<String>,
}

/// Interop I5 (#1972): a Service Binding to a Worker that is not one of the
/// project's (`capability Billing = Service @worker("legacy-billing")`).
/// Deploy reads only generated output (ADR 0193 D3), so a `[[services]]`
/// entry is foreign exactly when its target is none of the build's Workers:
/// every context a project consumes is built beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForeignService {
    pub(crate) binding: String,
    pub(crate) worker: String,
}

#[derive(Debug, Default, Deserialize)]
struct QueueBindings {
    #[serde(default)]
    consumers: Vec<QueueConsumer>,
}

#[derive(Debug, Deserialize)]
struct QueueConsumer {
    /// The queue's user-given name, straight from `from queue("n")`.
    queue: String,
    /// #3877: the consumer's dead-letter queue, from its `delivery { deadLetter }`.
    #[serde(default)]
    dead_letter_queue: Option<String>,
}

/// One `[exports.<Class>]` entry. Only the fields that say whether it is a
/// live Durable Object, and on which backend, are read: the map can also hold
/// `type = "worker"` entrypoints, and tombstones (`state = "deleted"` and the
/// like) that the emitter never writes but a reader must not mistake for a
/// class the push registers.
#[derive(Debug, Deserialize)]
struct Export {
    #[serde(rename = "type")]
    kind: String,
    /// Absent means `"created"` — Cloudflare's default, a live class.
    state: Option<String>,
    storage: Option<String>,
    /// State-migrations S3 (#2248): a `renamed` tombstone's new class.
    renamed_to: Option<String>,
}

/// One Durable Object class the push declares, and its storage backend.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DurableObject {
    pub(crate) class: String,
    pub(crate) storage: String,
    /// #3819: the agent's `@jurisdiction`, from the build's model. Not in the wrangler config
    /// (a jurisdiction is a property of the id, not of the binding), so `deploy` records it per
    /// class and compares it on the next run. `None` for an agent with no `@jurisdiction`.
    pub(crate) jurisdiction: Option<String>,
}

/// P3b (#2582): one `Analytics` instance's dataset, as the emitted config
/// declares it. Never provisioned or recorded: the platform creates a dataset
/// on its first write, and there is no id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AnalyticsDecl {
    /// `ANALYTICS_<SNAKE>`.
    pub(crate) binding: String,
    /// The derived name before any environment qualification.
    pub(crate) name: String,
}

/// #3480: one `AiSearch` instance, as the emitted config declares it. Linked,
/// never created: the instance's data source, models and indexing belong to
/// whoever configured it, so the deploy finds it and fails when it is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AiSearchDecl {
    /// `AI_SEARCH_<SNAKE>`, the key the ledger records the link under.
    pub(crate) binding: String,
    /// The instance's name, as `@instance` wrote it, used as written in
    /// every environment.
    pub(crate) instance: String,
}

/// #3513 A: one `MtlsCertificate` instance, as the emitted config declares it. The certificate
/// belongs to whoever uploaded it, so the deploy finds it by name and never uploads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MtlsCertificateDecl {
    /// `MTLS_<SNAKE>`, the key the ledger records the link under.
    pub(crate) binding: String,
    /// The certificate's name, as `@certificate` wrote it, used as written in every
    /// environment.
    pub(crate) certificate: String,
}

/// #3301: one `StoredSecret` instance, as the emitted config declares it.
/// Linked, never created: the store and the secret belong to the account, so
/// the deploy resolves the store's id and checks the secret is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredSecretDecl {
    /// `SECRET_<SNAKE>`, the key the ledger records the link under.
    pub(crate) binding: String,
    /// The Secrets Store's name, as `@store` wrote it.
    pub(crate) store: String,
    /// The secret's name in the store, as `@secret` wrote it.
    pub(crate) secret: String,
}

/// #3319: one `Postgres` instance's Hyperdrive config, as the emitted config
/// declares it. Its id is made (or adopted) by the deploy and kept in the
/// ledger; nothing about the connection string is in the config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HyperdriveDecl {
    /// `HYPERDRIVE_<SNAKE>`, the key the ledger records the config under.
    pub(crate) binding: String,
    /// Which database the binding's instance reaches. `wrangler.toml` does not
    /// say: `bynk-hyperdrive.json` does for a `MySql` instance, and a binding it
    /// does not list is a `Postgres` one (#3322).
    pub(crate) kind: HyperdriveKind,
    /// A `MySql` instance's `@tls` mode as the source wrote it (`required`,
    /// `verify-ca`, `verify-identity`); `None` for `Postgres`.
    pub(crate) tls: Option<String>,
}

/// The database a Hyperdrive config fronts (#3322, ADR 0799 D).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum HyperdriveKind {
    #[default]
    Postgres,
    MySql,
}

impl HyperdriveKind {
    /// The capability's name, for a message.
    pub(crate) fn capability(self) -> &'static str {
        match self {
            Self::Postgres => "Postgres",
            Self::MySql => "MySql",
        }
    }
}

impl HyperdriveDecl {
    /// The capability's name as the source wrote it, recovered from the
    /// binding (`HYPERDRIVE_MAIN` is `Main`): the key of `[deploy.hyperdrive]`
    /// is matched case-insensitively and with `_` and nothing between words
    /// ignored, since a binding is the capability's upper snake case and loses
    /// its capitalisation.
    pub(crate) fn matches_capability(&self, capability: &str) -> bool {
        bynk_check::worker_bindings::instance_binding_name(
            bynk_check::firstparty::POSTGRES_BINDING_PREFIX,
            capability,
        ) == self.binding
    }

    /// The binding's words, lower-cased and dashed (`HYPERDRIVE_MAIN_DB` is
    /// `main-db`), which the config's account-facing name is derived from.
    pub(crate) fn kebab(&self) -> String {
        let prefix = format!("{}_", bynk_check::firstparty::POSTGRES_BINDING_PREFIX);
        self.binding
            .strip_prefix(&prefix)
            .unwrap_or(&self.binding)
            .to_ascii_lowercase()
            .replace('_', "-")
    }
}

/// P4a (#2602): one `D1` instance's database, as the emitted config declares
/// it. Its id is minted by Cloudflare at creation and kept in the ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct D1Decl {
    /// `D1_<SNAKE>`, the key the ledger records the database under.
    pub(crate) binding: String,
    /// The derived name before any environment qualification.
    pub(crate) name: String,
    /// P4b (#2608): its migration files, by name in the order wrangler
    /// applies them; empty without a `migrations_dir`.
    pub(crate) migrations: Vec<String>,
    /// #3820: the `@jurisdiction` the database is pinned to at creation, if any.
    pub(crate) jurisdiction: Option<String>,
}

/// P5 (#2323): one `R2` instance's bucket, as the emitted config declares it.
/// Unlike a KV namespace it has no minted id: the name is the identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct R2Decl {
    /// `R2_<SNAKE>`, the key the ledger records the bucket under.
    pub(crate) binding: String,
    /// The derived name before any environment qualification.
    pub(crate) name: String,
    /// The `@jurisdiction` the bucket is pinned to at creation, if any.
    pub(crate) jurisdiction: Option<String>,
}

/// #3479: one `Vectorize` instance's index, as the emitted config and manifest
/// declare it. The name is the identity (as for a bucket), and the
/// configuration is fixed at creation: the deploy creates the index with it,
/// checks an existing one against it, and never recreates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VectorizeDecl {
    /// `VECTORIZE_<SNAKE>`, the key the ledger records the index under.
    pub(crate) binding: String,
    /// The derived name before any environment qualification.
    pub(crate) name: String,
    pub(crate) dimensions: i64,
    pub(crate) metric: String,
    /// The `@indexed` entries as written (`name:type`).
    pub(crate) indexed: Vec<String>,
    /// The name of an existing index `bynk.toml` adopts for this run's
    /// environment (`[deploy.vectorize.<Cap>] index`), or `None` when the
    /// deploy creates it. Set per run, never read from the generated config.
    pub(crate) adopt: Option<String>,
}

impl VectorizeDecl {
    /// Whether `capability` (as `bynk.toml` names it, `Docs`) is this binding's.
    pub(crate) fn matches_capability(&self, capability: &str) -> bool {
        bynk_check::worker_bindings::instance_binding_name(
            bynk_check::firstparty::VECTORIZE_BINDING_PREFIX,
            capability,
        ) == self.binding
    }

    /// The index's name on the account in `environment`: the adopted one as
    /// written, or the derived name qualified for the environment.
    pub(crate) fn physical_name(&self, environment: &str) -> String {
        self.adopt
            .clone()
            .unwrap_or_else(|| vectorize_index_name(environment, &self.name))
    }
}

/// #3477: one `Container` instance, as the emitted config and manifest declare
/// it. The image is built by `wrangler deploy` from `build`, or adopted from
/// `bynk.toml` for an environment, in which case nothing is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainerDecl {
    /// The capability's name (`Renderer`): the key of its image, and what
    /// `[deploy.containers.<Capability>]` names.
    pub(crate) capability: String,
    /// The generated Durable Object class.
    pub(crate) class: String,
    /// The `@build` directory, relative to the project root.
    pub(crate) build: String,
    /// `@instanceType`, or `None` for the platform's default (`lite`).
    pub(crate) instance_type: Option<String>,
    /// The digest-pinned image `bynk.toml` adopts for this run's environment
    /// (`[deploy.containers.<Cap>] image`), or `None` when it is built. Set per
    /// run, never read from the generated config.
    pub(crate) adopt: Option<String>,
}

/// The provisioning surface one context's closure locks it to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Resources {
    /// #3562: the contexts of a `[deploy.workers]` group's Worker, in the manifest's
    /// order; empty for a context on its own Worker.
    pub(crate) members: Vec<String>,
    /// #3562 (G5): each context of this Worker that hosts agents, with its agent classes: a
    /// class's state belongs to the Worker's script, so a context moving to another script
    /// leaves its agents' state behind. A group's comes from its `bynk-agents.json`; a
    /// Worker that is one context owns its own durable-object classes.
    pub(crate) agent_contexts: BTreeMap<String, Vec<String>>,
    /// #3565: each context of [`Resources::agent_contexts`] that carries class tombstones (a
    /// `replaces` or a `removed agent`), with the old classes they name. A supported move of such
    /// a context is refused in v1: where its tombstones belong after the move is unsettled. A
    /// group's comes from its `bynk-agents.json`; a Worker that is one context carries its own.
    pub(crate) agent_tombstones: BTreeMap<String, Vec<String>>,
    /// The workers this one binds to — the edges the deploy order respects.
    /// Adapters are already excluded upstream (they are not Workers), and
    /// foreign Workers are in [`Resources::foreign_services`], so every edge
    /// here names a real worker directory.
    pub(crate) binds_to: Vec<String>,
    /// Interop I5 (#1972): the Service Bindings to Workers outside the
    /// project, in binding order. Never provisioned, ordered against or
    /// environment-qualified: the Worker is not Bynk's.
    pub(crate) foreign_services: Vec<ForeignService>,
    /// The queues this context consumes, by name. Created before the push
    /// (ADR 0194 D3): a `[[queues.consumers]]` binding whose queue does not
    /// exist fails the deploy.
    pub(crate) queues: Vec<String>,
    /// P2 (#2578): the queues this context's `Queue` instances send to, by
    /// name. Created before the push like a consumed queue (a producer binding
    /// to a missing queue fails the deploy too), but recorded in the ledger
    /// only when Bynk created it.
    pub(crate) producer_queues: Vec<String>,
    /// #3898 (3c): the compiler-owned event queues and event dead-letter queues of this
    /// context's subscribing services, by their `default` names, in name order: the reserved
    /// names (`bynk-ev-…`, `bynk-dl-…`), taken out of [`Resources::queues`] and
    /// [`Resources::producer_queues`] for the `EventQueue` kind, which provisions and prunes
    /// them by its own rules.
    pub(crate) event_queues: Vec<String>,
    /// #3899: the Workers of the signed queue consumers this context's producers send to, by
    /// directory. Each is an edge key's other end ([`secrets::project_edges`]), though no Service
    /// Binding joins them, so it never orders the deploy.
    pub(crate) signs_queue_to: Vec<String>,
    /// #3898 (4a): each event queue this Worker sends to, with the Worker whose service consumes
    /// it, in queue order. Empty for a Worker that publishes nothing.
    pub(crate) event_sends: Vec<declared::EventSend>,
    /// #3898 (4a): the event queues the Worker consumes (a `from Events` service's), by `default`
    /// name, so a publisher sending to one can rely on its messages being taken.
    pub(crate) consumed_event_queues: BTreeSet<String>,
    /// #3786: the cron schedules the config declares (`[triggers] crons`), sorted, each once.
    pub(crate) crons: Vec<String>,
    /// #5130: whether the config has an `[assets]` table, so the Worker serves static assets: a
    /// construct a gradual deployment refuses (`design/tracks/gradual-deployments.md` §6.1).
    pub(crate) static_assets: bool,
    /// #3786: the config's `workers_dev`; `None` when the emitter left the key out, which leaves
    /// it to Wrangler's default.
    pub(crate) workers_dev: Option<bool>,
    /// #1796: the Durable Object classes the config declares in `exports`
    /// (each agent, plus the events fan-out class), in class-name order.
    /// **Advisory** — Cloudflare reconciles the declared set against the
    /// Worker's namespaces on every deploy and owns the result, so this says
    /// what the push will declare, never which namespaces already exist (the
    /// principle of ADR 0194 D1).
    pub(crate) durable_objects: Vec<DurableObject>,
    /// State-migrations S3 (#2248): `renamed` tombstones, `(old, new)` — the
    /// push moves each old class's stored data to the new one.
    pub(crate) renamed_durable_objects: Vec<(String, String)>,
    /// State-migrations S3 (#2248): `deleted` tombstones — the push destroys
    /// each class's stored data, so the plan needs it confirmed by name.
    pub(crate) deleted_durable_objects: Vec<String>,
    /// Declares the bare `KV` namespace, the cloudflare adapter's `Kv`.
    pub(crate) needs_kv: bool,
    /// S4b (#1967): the bindings of the derived instances' namespaces
    /// (`capability Sessions = Kv` → `KV_SESSIONS`), in binding order. Each is
    /// its own namespace, provisioned and recorded apart from the bare one.
    pub(crate) kv_instances: Vec<String>,
    /// P5 (#2323): the buckets of the `R2` instances, in binding order. Each is
    /// created by name (the name is the identity), recorded in the ledger, and
    /// reported, never deleted, when its instance goes.
    pub(crate) r2_buckets: Vec<R2Decl>,
    /// #3479: the indexes of the `Vectorize` instances, in binding order. Each
    /// is created by name with its fixed configuration, its metadata indexes
    /// created before any vector, and checked against the account on every
    /// deploy; a mismatch fails the deploy. Reported, never deleted unless
    /// `--prune` is confirmed, when its instance goes.
    pub(crate) vectorize_indexes: Vec<VectorizeDecl>,
    /// #3477: the containers of the `Container` instances, by class name. Each
    /// is built or adopted at the push, which `wrangler deploy` reconciles; the
    /// deploy only plans it, needs Docker for it when it must build, and records
    /// an adopted image.
    pub(crate) containers: Vec<ContainerDecl>,
    /// P4a (#2602): the databases of the `D1` instances, in binding order.
    /// Each is created by name, its minted id recorded in the ledger and
    /// written into the config before the push; reported, never deleted, when
    /// its instance goes.
    pub(crate) d1_databases: Vec<D1Decl>,
    /// #3319: the Hyperdrive configs of the `Postgres` instances, in binding
    /// order. Each is made from a connection string the deploy reads from an
    /// environment variable, or adopted by id; its id is recorded in the
    /// ledger and written into the config before the push.
    pub(crate) hyperdrive: Vec<HyperdriveDecl>,
    /// P3 (#2342): the bindings of the `RateLimit` instances, in binding
    /// order. Each has a `namespace_id` the ledger allocates; the limit and
    /// the window are configuration the push carries, not identity.
    pub(crate) ratelimits: Vec<String>,
    /// P3b (#2582): the datasets of the `Analytics` instances, in binding
    /// order. Listed in the plan and environment-qualified, nothing more.
    pub(crate) analytics_datasets: Vec<AnalyticsDecl>,
    /// #3301: the secrets of the `StoredSecret` instances, in binding order.
    /// Linked: the store's id is resolved and the secret's presence checked
    /// on every deploy, the id recorded in the ledger and written into the
    /// config before the push; nothing is created, and nothing is deleted
    /// when an instance goes.
    pub(crate) stored_secrets: Vec<StoredSecretDecl>,
    /// #3480: the instances of the `AiSearch` instances, in binding order.
    /// Linked as stored secrets are: looked up by name before the push and
    /// recorded in the ledger; nothing is created, and nothing is deleted
    /// when an instance goes.
    pub(crate) ai_search: Vec<AiSearchDecl>,
    /// #3513 A: the `MtlsCertificate` instances, linked by name and never uploaded.
    pub(crate) mtls_certificates: Vec<MtlsCertificateDecl>,
    /// #3302: the `@allowedSenders` of the `Email` instances that have any, in
    /// binding order. Only checked (each domain must be enabled for Email
    /// Sending on the account); nothing is created, recorded or deleted.
    pub(crate) email_senders: Vec<EmailSendersDecl>,
    /// #3517: the Workers of the build that receive this Worker's trace events, by directory.
    /// Each is uploaded before this Worker (Cloudflare refuses a `tail_consumers` entry naming a
    /// Worker that does not exist), so it orders the deploy, though no Service Binding joins the
    /// two and no edge key is minted for it.
    pub(crate) tails_to: Vec<String>,
    /// #3517: its Tail Worker consumers outside the build, by script name. Never ordered against
    /// or environment-qualified: the Worker is not Bynk's.
    pub(crate) foreign_tail_consumers: Vec<String>,
    /// #3328: the addresses of the context's `from email` services, in address
    /// order: the Email Routing rules `wrangler deploy` reconciles to this list.
    /// Advisory in the plan, like a Durable Object export: Cloudflare owns the
    /// rules, and a rule for an address no longer listed is removed by the push.
    pub(crate) email_addresses: Vec<String>,
    /// #3883: the addresses the source's `from email` services name, before the environment
    /// decides which of them it claims. `email_addresses` is what is left for the
    /// environment being deployed (see `deploy::email`), so a plan can say a Worker that has
    /// addresses claims none in this environment.
    pub(crate) email_source: Vec<String>,
    /// Slice 3: the secret names this context's handlers will read from `env` —
    /// an `actor`'s `auth` secret, read from the emitted `bynk-secrets.json`.
    ///
    /// A **floor, not a census** (ADR 0195 D2): an empty set means "the compiler
    /// proved nothing required", never "this context needs no secret".
    pub(crate) declared_secrets: Vec<String>,
    /// Slice 3 follow-up (ADR 0196): the literal `bynk.Secrets` names this
    /// context reads. **Advisory** — `Secrets.get` returns `Option`, so absence
    /// is a legitimate handled outcome and a missing value warns rather than
    /// failing.
    pub(crate) read_secrets: Vec<String>,
    /// False when the context reads a secret the compiler cannot name (a
    /// computed expression, or an adapter binding — #1976), so `read_secrets`
    /// is not everything. The plan must say so rather than
    /// presenting its list as whole.
    pub(crate) reads_complete: bool,
    /// I3 (#1971): the foreign callers this context's `on call` handlers admit,
    /// from the manifest's `foreign` list. `deploy` mints each one's secret,
    /// sets it here, and prints the hand-off for the foreign Worker.
    pub(crate) foreign_callers: Vec<ForeignCaller>,
    /// #3386: the signing key of each `SignedCookie` actor this context declares, from the
    /// manifest's `session` list. `deploy` mints each one that is unset.
    pub(crate) session_keys: Vec<SessionKey>,
}

/// #3386: one `SignedCookie` actor of a context, as the manifest records it: the env binding of
/// its signing key, which `deploy` mints when unset. #3939: or an `ApiKey` actor's pepper.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct SessionKey {
    /// The actor's name.
    pub(crate) actor: String,
    /// The name of the env binding holding the key: a name, never a value.
    #[serde(rename = "secret")]
    pub(crate) binding: String,
    /// #3939: which kind of key it is, as the manifest says (additive within version 2: an entry
    /// without it is a signing key, as every older manifest's is).
    #[serde(default)]
    pub(crate) kind: SessionKeyKind,
    /// #3939 (slice 3): a pepper's declared `previous` variable, when the actor names one. A pepper
    /// `deploy` mints cannot be moved into it, so the plan says rotation needs a supplied pepper.
    #[serde(default)]
    pub(crate) previous: Option<String>,
}

/// #3939: a `SignedCookie` actor's signing key, or an `ApiKey` actor's pepper. Both are minted when
/// unset and take the same form, but `--force` replaces only a signing key (`decide_pepper`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SessionKeyKind {
    #[default]
    Cookie,
    Pepper,
}

/// I3 (#1971): one foreign caller a context admits, as the manifest records it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct ForeignCaller {
    /// The `Foreign` actor's name, which the caller sends as `X-Bynk-Caller`.
    pub(crate) actor: String,
    /// The name of the env binding the context verifies its calls under: a
    /// name, never a value. The manifest's `secret` key.
    #[serde(rename = "secret")]
    pub(crate) binding: String,
    /// The foreign Worker's name, when the declaration gives one.
    #[serde(default)]
    pub(crate) worker: Option<String>,
    /// #3899: the sender signs queue messages to a `from queue` consumer rather than calls.
    #[serde(default)]
    pub(crate) queue: bool,
}

impl Resources {
    /// #3883: whether this Worker has `from email` addresses in the source but, in the named
    /// `environment`, claims none (`[deploy.email]` maps it none). Its push leaves `addresses`
    /// out, so there is no rule to add and none to prune.
    pub(crate) fn email_unclaimed(&self, environment: &str) -> bool {
        environment != "default" && !self.email_source.is_empty() && self.email_addresses.is_empty()
    }

    /// P2 (#2578): every queue this context names, consumed or produced to,
    /// in name order, each once: what deploy creates and what keeps a queue
    /// from being an orphan.
    pub(crate) fn all_queues(&self) -> Vec<String> {
        let all: BTreeSet<&String> = self.queues.iter().chain(&self.producer_queues).collect();
        all.into_iter().cloned().collect()
    }
}

impl Default for Resources {
    /// Hand-written for one field: `reads_complete` is **true** by vacuity — a
    /// context that names no secret has none out of sight — whereas `bool`'s
    /// default is false, which would say the opposite. A derived `Default` here
    /// would make every resource-less context claim an incomplete list.
    fn default() -> Self {
        Self {
            members: Vec::new(),
            agent_contexts: BTreeMap::new(),
            agent_tombstones: BTreeMap::new(),
            binds_to: Vec::new(),
            foreign_services: Vec::new(),
            queues: Vec::new(),
            producer_queues: Vec::new(),
            event_queues: Vec::new(),
            signs_queue_to: Vec::new(),
            event_sends: Vec::new(),
            consumed_event_queues: BTreeSet::new(),
            crons: Vec::new(),
            static_assets: false,
            workers_dev: None,
            durable_objects: Vec::new(),
            renamed_durable_objects: Vec::new(),
            deleted_durable_objects: Vec::new(),
            needs_kv: false,
            kv_instances: Vec::new(),
            r2_buckets: Vec::new(),
            vectorize_indexes: Vec::new(),
            containers: Vec::new(),
            d1_databases: Vec::new(),
            hyperdrive: Vec::new(),
            ratelimits: Vec::new(),
            analytics_datasets: Vec::new(),
            stored_secrets: Vec::new(),
            ai_search: Vec::new(),
            mtls_certificates: Vec::new(),
            email_senders: Vec::new(),
            tails_to: Vec::new(),
            foreign_tail_consumers: Vec::new(),
            email_addresses: Vec::new(),
            email_source: Vec::new(),
            declared_secrets: Vec::new(),
            read_secrets: Vec::new(),
            reads_complete: true,
            foreign_callers: Vec::new(),
            session_keys: Vec::new(),
        }
    }
}

/// The emitted `bynk-secrets.json` (ADR 0195 D5) — the seam that carries the
/// compiler's knowledge to the driver across both compile paths, including the
/// shelled-`bynk` one where there is no in-memory model to consult.
#[derive(Debug, Deserialize)]
struct SecretsManifest {
    version: u32,
    #[serde(default)]
    declared: Vec<String>,
    /// v0.173 (ADR 0196): literal `bynk.Secrets` names this context reads.
    /// **Advisory** — `Secrets.get` returns `Option`, so absence is a legitimate
    /// handled outcome and a missing value warns rather than failing.
    #[serde(default)]
    read: Vec<String>,
    /// False when the context reads at least one secret the compiler cannot
    /// name (a computed expression, or an adapter binding — #1976), so `read`
    /// is not everything. Defaulted `true` **only**
    /// because the version guard already refuses a manifest that predates the
    /// field — no v1 file reaches this.
    #[serde(default = "read_complete_default")]
    read_complete: bool,
    /// I3 (#1971): additive within version 2 — absent means the context
    /// admits no foreign caller, which is what an older manifest means too.
    #[serde(default)]
    foreign: Vec<ForeignCaller>,
    /// #3386: additive within version 2, like `foreign`.
    #[serde(default)]
    session: Vec<SessionKey>,
}

fn read_complete_default() -> bool {
    true
}

/// The manifest schema this driver understands.
///
/// **2** (v0.173): `read` + `read_complete`. Refusing v1 rather than reading it
/// with defaults is the point — a v1 manifest carries no evidence about computed
/// names, and assuming `read_complete: true` for it would make the driver claim
/// a completeness nothing established. A stale build tree is re-compiled by the
/// same command that reads it, so refusing costs nothing real.
const SECRETS_MANIFEST_VERSION: u32 = 2;

/// What the emitted manifest says about one context's secrets.
///
/// An absent file is the empty answer, not an error: a context with no secrets
/// of any kind emits none. An *unreadable* or *unparseable* one is an error — it
/// is emitted alongside the config we just read, so a failure there means the
/// build tree is damaged rather than merely old, and guessing would risk
/// skipping a secret the Worker fail-closes without.
fn read_secrets_manifest(worker_dir: &Path) -> Result<SecretsManifest, String> {
    let path = worker_dir.join(bynk_emit::emitter::secrets::SECRETS_MANIFEST);
    if !path.exists() {
        return Ok(SecretsManifest {
            version: SECRETS_MANIFEST_VERSION,
            declared: Vec::new(),
            read: Vec::new(),
            // Vacuously: a context that emits no manifest names no secret at
            // all, computed or otherwise.
            read_complete: true,
            foreign: Vec::new(),
            session: Vec::new(),
        });
    }
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let manifest: SecretsManifest = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if manifest.version != SECRETS_MANIFEST_VERSION {
        return Err(format!(
            "unsupported {} version {}",
            bynk_emit::emitter::secrets::SECRETS_MANIFEST,
            manifest.version
        ));
    }
    Ok(manifest)
}

/// P4b (#2608): the `.sql` files in a database's copied migrations directory,
/// in name order, as wrangler applies them.
pub(super) fn migration_files(dir: &Path) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("could not list the D1 migrations in {}: {e}", dir.display()))?;
    let mut files: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.ends_with(".sql"))
        .collect();
    files.sort();
    Ok(files)
}

/// #3898 (3c): take the reserved event queue names out of a Worker's consumed and produced
/// queues, as one sorted list: the `EventQueue` kind's, not the `Queue` kind's.
fn take_event_queues(queues: &mut Vec<String>, producer_queues: &mut Vec<String>) -> Vec<String> {
    let reserved = |name: &String| bynk_project::environment::reserved_queue_prefix(name).is_some();
    let mut out: Vec<String> = queues
        .iter()
        .chain(producer_queues.iter())
        .filter(|name| reserved(name))
        .cloned()
        .collect();
    queues.retain(|name| !reserved(name));
    producer_queues.retain(|name| !reserved(name));
    out.sort();
    out.dedup();
    out
}

/// Read everything `deploy` acts on for one Worker: its settings out of the
/// generated `config`, its secrets from the manifest beside it, and its
/// bindings from `declared`, which the build's model gave.
fn read_worker(config: &Path, declared: DeclaredBindings) -> Result<Resources, String> {
    let text = std::fs::read_to_string(config).map_err(|e| e.to_string())?;
    let parsed: WorkerSettings = toml::from_str(&text).map_err(|e| e.to_string())?;
    // Beside the config, not in it: secrets are a runtime store rather than
    // configuration, so `wrangler.toml` has no stanza to carry them.
    let secrets = read_secrets_manifest(
        config
            .parent()
            .ok_or_else(|| "configuration has no directory".to_string())?,
    )?;
    // #3877: a dead-letter queue is created before the push like a queue the Worker sends to,
    // and recorded only when Bynk created it.
    let dead_letters: Vec<String> = parsed
        .queues
        .consumers
        .iter()
        .filter_map(|c| c.dead_letter_queue.clone())
        .collect();
    let mut producer_queues = declared.producer_queues;
    producer_queues.extend(dead_letters);
    producer_queues.sort();
    producer_queues.dedup();
    let mut queues: Vec<String> = parsed
        .queues
        .consumers
        .into_iter()
        .map(|c| c.queue)
        .collect();
    // The emitter already sorts and dedups, but a queue is created by name and
    // creating one twice is pure noise — so make it this reader's property
    // rather than an emitter detail deploy happens to inherit.
    queues.sort();
    queues.dedup();
    let consumed_event_queues: BTreeSet<String> = queues
        .iter()
        .filter(|name| bynk_project::environment::reserved_queue_prefix(name).is_some())
        .cloned()
        .collect();
    let event_queues = take_event_queues(&mut queues, &mut producer_queues);
    // A `BTreeMap`, so already in class-name order. A live class always has
    // a backend: Wrangler's schema requires `storage` unless `state` is a
    // tombstone. One without is refused, not skipped (review of #1803):
    // skipping it would let the plan say the push declares nothing while the
    // config still declares the class.
    let mut durable_objects = Vec::new();
    let mut renamed_durable_objects = Vec::new();
    let mut deleted_durable_objects = Vec::new();
    for (class, export) in parsed.exports {
        if export.kind == "durable-object" {
            match (export.state.as_deref(), export.renamed_to) {
                (Some("renamed"), Some(to)) => {
                    renamed_durable_objects.push((class, to));
                    continue;
                }
                (Some("deleted"), _) => {
                    deleted_durable_objects.push(class);
                    continue;
                }
                _ => {}
            }
        }
        let live = export.kind == "durable-object"
            && export
                .state
                .as_deref()
                .is_none_or(|state| state == "created");
        if !live {
            continue;
        }
        let storage = export.storage.ok_or_else(|| {
            format!("`exports.{class}` declares a Durable Object with no `storage`")
        })?;
        let jurisdiction = declared.agent_jurisdictions.get(&class).cloned().flatten();
        durable_objects.push(DurableObject {
            class,
            storage,
            jurisdiction,
        });
    }
    let mut addresses = parsed.addresses;
    addresses.sort();
    let mut crons = parsed.triggers.crons;
    crons.sort();
    crons.dedup();
    let workers_dev = parsed.workers_dev;
    let static_assets = parsed.assets.is_some();
    Ok(Resources {
        binds_to: declared.binds_to,
        foreign_services: declared.foreign_services,
        queues,
        producer_queues,
        event_queues,
        signs_queue_to: declared.signs_queue_to,
        event_sends: declared.event_sends,
        consumed_event_queues,
        crons,
        static_assets,
        workers_dev,
        durable_objects,
        renamed_durable_objects,
        deleted_durable_objects,
        needs_kv: declared.needs_kv,
        kv_instances: declared.kv_instances,
        r2_buckets: declared.r2_buckets,
        vectorize_indexes: declared.vectorize_indexes,
        containers: declared.containers,
        d1_databases: declared.d1_databases,
        hyperdrive: declared.hyperdrive,
        ratelimits: declared.ratelimits,
        analytics_datasets: declared.analytics_datasets,
        stored_secrets: declared.stored_secrets,
        ai_search: declared.ai_search,
        mtls_certificates: declared.mtls_certificates,
        email_senders: declared.email_senders,
        // Told apart by `project_resources`, which knows the build's script names.
        tails_to: Vec::new(),
        foreign_tail_consumers: parsed
            .tail_consumers
            .iter()
            .map(|c| c.service.clone())
            .collect(),
        email_addresses: addresses,
        email_source: Vec::new(),
        declared_secrets: secrets.declared,
        read_secrets: secrets.read,
        reads_complete: secrets.read_complete,
        foreign_callers: secrets.foreign,
        session_keys: secrets.session,
        // Filled in by `project_resources`, from the layout and the agents manifest.
        members: Vec::new(),
        agent_contexts: BTreeMap::new(),
        agent_tombstones: BTreeMap::new(),
    })
}

/// Read the whole project's declared resources, one config read per worker.
/// `workers` is every Worker the build holds, and `model` the binding model of
/// the build that wrote `workers_dir` (1C.3b, #4040): each Worker's bindings
/// are what it declares, and a group Worker's members and its Service Bindings'
/// targets are from the layout the build used.
pub(crate) fn project_resources(
    workers_dir: &Path,
    workers: &[String],
    model: &bynk_emit::emit_model::WorkersBuild,
) -> Result<BTreeMap<String, Resources>, String> {
    // A Service Binding names its target's *script* name. That is the Worker's
    // directory unless a `[deploy.workers.<key>]` group overrides it with `name`
    // (#3562), so a foreign Service Binding is told from a project's by the
    // build's script names.
    let scripts = script_names(workers_dir, workers);
    let mut all = BTreeMap::new();
    for worker in workers {
        let declared = declared_bindings(
            workers_dir,
            worker,
            model.bindings.of_worker(worker),
            &model.layout,
            &scripts,
        )
        .map_err(|e| format!("could not read the bindings of `{worker}`: {e}"))?;
        let mut resources = read_worker(&workers_dir.join(worker).join("wrangler.toml"), declared)
            .map_err(|e| format!("could not read the configuration for `{worker}`: {e}"))?;
        // #3517: a Tail Worker consumer that is a Worker of the build is an edge that orders the
        // deploy; any other is foreign.
        for script in std::mem::take(&mut resources.foreign_tail_consumers) {
            match scripts.get(&script) {
                Some(dir) => resources.tails_to.push(dir.clone()),
                None => resources.foreign_tail_consumers.push(script),
            }
        }
        resources.agent_contexts =
            read_agent_contexts(&workers_dir.join(worker), worker, &resources)
                .map_err(|e| format!("could not read the agent classes of `{worker}`: {e}"))?;
        resources.agent_tombstones =
            read_agent_tombstones(&workers_dir.join(worker), &resources)
                .map_err(|e| format!("could not read the agent classes of `{worker}`: {e}"))?;
        // Each group Worker's members, which a push records in the version's
        // deploy facts (#3562).
        resources.members = model
            .layout
            .group_members(worker)
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        all.insert(worker.clone(), resources);
    }
    Ok(all)
}

/// #3562 (G5): the contexts of one Worker that host agents, with their classes. A group
/// stages `bynk-agents.json`; a Worker that is one context owns the durable-object classes
/// its `exports` declare (not the events fan-out or the dev inspection registry, which hold
/// no agent state).
fn read_agent_contexts(
    dir: &Path,
    worker: &str,
    resources: &Resources,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    #[derive(Deserialize)]
    struct File {
        agents: BTreeMap<String, Vec<String>>,
    }
    // A manifest that is there but does not read is an error: this is a data-loss guard, so it
    // must not fall silent.
    if let Ok(text) = std::fs::read_to_string(dir.join(bynk_emit::AGENTS_MANIFEST)) {
        return serde_json::from_str::<File>(&text)
            .map(|f| f.agents)
            .map_err(|e| format!("{}: {e}", bynk_emit::AGENTS_MANIFEST));
    }
    let own: Vec<String> = resources
        .durable_objects
        .iter()
        .map(|d| d.class.clone())
        .filter(|c| !c.starts_with("__") && c != "BynkInspectRegistry")
        .collect();
    Ok(if own.is_empty() {
        BTreeMap::new()
    } else {
        BTreeMap::from([(super::secrets::context_of(worker), own)])
    })
}

/// #3565: the contexts of one Worker that host agents and carry class tombstones, with the old
/// classes those name. A group's `bynk-agents.json` says so per context; a Worker that is one
/// context carries its own `renamed` and `deleted` tombstones.
fn read_agent_tombstones(
    dir: &Path,
    resources: &Resources,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    #[derive(Deserialize)]
    struct File {
        #[serde(default)]
        tombstones: BTreeMap<String, Vec<String>>,
    }
    if let Ok(text) = std::fs::read_to_string(dir.join(bynk_emit::AGENTS_MANIFEST)) {
        return serde_json::from_str::<File>(&text)
            .map(|f| f.tombstones)
            .map_err(|e| format!("{}: {e}", bynk_emit::AGENTS_MANIFEST));
    }
    let mut old: Vec<String> = resources
        .renamed_durable_objects
        .iter()
        .map(|(o, _)| o.clone())
        .chain(resources.deleted_durable_objects.iter().cloned())
        .collect();
    old.sort();
    old.dedup();
    Ok(match resources.agent_contexts.keys().next() {
        Some(context) if !old.is_empty() => BTreeMap::from([(context.clone(), old)]),
        _ => BTreeMap::new(),
    })
}

/// Each Worker's script name (`name` in its `wrangler.toml`, else its directory)
/// → its directory.
pub(super) fn script_names(workers_dir: &Path, workers: &[String]) -> BTreeMap<String, String> {
    workers
        .iter()
        .map(|dir| {
            let name = std::fs::read_to_string(workers_dir.join(dir).join("wrangler.toml"))
                .ok()
                .and_then(|text| text.parse::<toml::Table>().ok())
                .and_then(|table| table.get("name")?.as_str().map(str::to_string));
            (name.unwrap_or_else(|| dir.clone()), dir.clone())
        })
        .collect()
}

/// v0.177 (#643): the contract manifest a Worker's build emitted.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ContractsManifest {
    #[serde(default)]
    version: u32,
    /// This context's own hash per `on call` service — what its entry enforces.
    #[serde(default)]
    pub(crate) provides: BTreeMap<String, String>,
    /// This context's compiled view of each dependency's contract — the hash it
    /// stamps at each call site, keyed by the dependency's qualified name.
    #[serde(default)]
    pub(crate) expects: BTreeMap<String, BTreeMap<String, String>>,
    /// I4 (#1970): what each declared foreign caller's generated client
    /// embeds — actor → service → hash. Additive within version 1: absent for
    /// a context with no foreign caller, and for a build from an older
    /// compiler.
    #[serde(default)]
    pub(crate) foreign: BTreeMap<String, BTreeMap<String, String>>,
    /// #2485: the structured shape text behind each `provides` hash, by
    /// service. Additive within version 1: absent from a build by an older
    /// compiler, in which case a skew cannot be classified.
    #[serde(default)]
    pub(crate) provides_shapes: BTreeMap<String, String>,
    /// #2485: the same for each `expects` hash, dependency then service.
    #[serde(default)]
    pub(crate) expects_shapes: BTreeMap<String, BTreeMap<String, String>>,
    /// #2554: the older contract hashes this build also accepts for each
    /// service, from `bynk.contracts.lock`. Absent when it accepts only its
    /// own, and from a build by an older compiler.
    #[serde(default)]
    pub(crate) accepts: BTreeMap<String, Vec<String>>,
    /// #5025: for a `[deploy.workers]` group's merged manifest, the context that provides each
    /// `provides` service. Additive within version 1: absent for a Worker of one context, and from
    /// a build by an older compiler.
    #[serde(default)]
    pub(crate) provides_owners: BTreeMap<String, String>,
    /// #5129: each agent class's surface hash (`<context>.<Agent>` → hash). Additive within
    /// version 1: absent for a Worker with no agents, and from a build by an older compiler.
    #[serde(default)]
    pub(crate) agent_shapes: BTreeMap<String, String>,
    /// #5733: the agent classes that have timers (`<context>.<Agent>`). Additive within version 1:
    /// absent for a Worker with none, and from a build by an older compiler, which has none.
    #[serde(default)]
    pub(crate) agent_timers: Vec<String>,
}

const CONTRACTS_MANIFEST_VERSION: u32 = 1;

/// Read one Worker's contract manifest.
///
/// An absent file is the empty answer, not an error: a context that neither
/// exposes nor calls an `on call` service emits none, and a build tree from a
/// compiler predating this file has none either. An *unreadable* or
/// *unparseable* one is an error — it sits beside the config we just read, so a
/// failure there means the tree is damaged rather than merely old.
pub(crate) fn read_contracts_manifest(worker_dir: &Path) -> Result<ContractsManifest, String> {
    let path = worker_dir.join(bynk_emit::emitter::contracts::CONTRACTS_MANIFEST);
    if !path.exists() {
        return Ok(ContractsManifest::default());
    }
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let manifest: ContractsManifest = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if manifest.version != CONTRACTS_MANIFEST_VERSION {
        return Err(format!(
            "unsupported {} version {}",
            bynk_emit::emitter::contracts::CONTRACTS_MANIFEST,
            manifest.version
        ));
    }
    Ok(manifest)
}

// P7.4 (#1305): a thin wrapper over `bynk_emit::emitter::wrangler::
// materialise_kv_namespace_ids` — the structural read-modify-write closing
// R7.6/R8.20. `-> bool` and the read-then-write shape are kept unchanged:
// both callers (`deploy/provisioning.rs`, `deploy/ledger.rs`) already treat
// `false` uniformly as "could not write" and don't need to distinguish read
// failure from a malformed file from a write failure.
//
// S4b (#1967): by binding, so each of a Worker's namespaces gets its own id.
pub(crate) fn materialise_kv_ids(path: &Path, ids: &BTreeMap<String, String>) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(patched) = bynk_emit::emitter::wrangler::materialise_kv_namespace_ids(&text, ids) else {
        return false;
    };
    // Review of #1305, finding 3: `materialise_kv_namespace_ids` returning
    // `text` unchanged (no `[[kv_namespaces]]` at all, or already
    // materialised) is a no-op by design — skip the write rather than
    // reopening the file to write back what's already there, restoring the
    // old `materialise_kv_id`'s own contract (a guaranteed `true`, no write
    // attempted, for a project that needed nothing materialised).
    if patched == text {
        return true;
    }
    std::fs::write(path, patched).is_ok()
}

/// P3 (#2342): materialise the rate limiters' allocated `namespace_id`s into
/// the generated config at `path`, as [`materialise_kv_ids`] does KV ids.
pub(crate) fn materialise_ratelimit_ids(path: &Path, ids: &BTreeMap<String, String>) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(patched) = bynk_emit::emitter::wrangler::materialise_ratelimit_namespace_ids(&text, ids)
    else {
        return false;
    };
    if patched == text {
        return true;
    }
    std::fs::write(path, patched).is_ok()
}

// 1C.2 (Decision E of #4039): the names a deploy gives a resource in an environment are
// `bynk_project::environment`'s, one set for the plan, the push and the block `bynk-emit` renders.
pub(crate) use bynk_project::environment::{
    analytics_dataset_name, d1_database_name, deployed_worker_name, env_qualify, r2_bucket_name,
    vectorize_index_name,
};

/// The `bynk deploy` command a message suggests, for the environment the run
/// is deploying (#2047): `bynk deploy` for `default`, `bynk deploy --env
/// <env>` otherwise. A remedy that dropped `--env` would deploy the default
/// environment, not the one that needs it.
pub(crate) fn deploy_command(environment: &str) -> String {
    if environment == "default" {
        "bynk deploy".to_string()
    } else {
        format!("bynk deploy --env {environment}")
    }
}

/// #3479, #3496: why `name` cannot be an index name, or `None`. Cloudflare
/// takes 1 to 64 bytes of lowercase letters, digits, hyphens and underscores,
/// starting with a letter (observed against a real account on #3479:
/// `probe_underscore` is accepted; `9probe-leading-digit`, `Probe-Upper` and
/// `probe.dot` are refused). Checked on the qualified name, which the
/// environment suffix can push over the limit. A trailing hyphen was not
/// probed, so it stays refused.
pub(crate) fn vectorize_index_name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() || name.len() > 64 {
        return Some("it must be 1 to 64 bytes");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return Some("it may hold only lowercase letters, digits, hyphens and underscores");
    }
    if !name.starts_with(|c: char| c.is_ascii_lowercase()) {
        return Some("it must start with a lowercase letter");
    }
    if name.ends_with('-') {
        return Some("it may not end with a hyphen");
    }
    None
}

/// P4a (#2602): materialise each `D1` database's environment's name and
/// recorded id into the generated config at `path`, by binding, as
/// [`materialise_kv_ids`] does KV ids. A named environment's block copies the
/// stanza from here (`bynk_emit::emitter::wrangler::environment::render`).
pub(crate) fn materialise_d1_databases(
    path: &Path,
    databases: &BTreeMap<String, (String, String)>,
) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(patched) = bynk_emit::emitter::wrangler::materialise_d1_databases(&text, databases)
    else {
        return false;
    };
    if patched == text {
        return true;
    }
    std::fs::write(path, patched).is_ok()
}

/// #3898 (4b): the events fan-out Durable Object class is no longer built, so a Worker whose last
/// push hosted it (the ledger records each pushed class) pushes a tombstone for it: `state =
/// "deleted"` in the generated config, and in the Worker's declarations so the plan shows it. The
/// class is stateless (it stored nothing), so no data is deleted and no confirmation is asked
/// ([`plan::confirm_deletions`]). A Worker the ledger does not record as hosting it is left alone,
/// because a tombstone for a class that was never created has no defined meaning on Cloudflare.
pub(crate) fn retire_events_fanout(
    resources: &mut BTreeMap<String, Resources>,
    lock: &DeployLock,
    environment: &str,
    workers_dir: &Path,
) {
    use bynk_emit::emitter::wrangler::{EVENTS_FANOUT_CLASS_NAME as CLASS, add_deleted_class};
    for (worker, r) in resources.iter_mut() {
        let declared = r.durable_objects.iter().any(|d| d.class == CLASS)
            || r.deleted_durable_objects.iter().any(|d| d == CLASS);
        if declared || !lock.hosted_class(environment, worker, CLASS) {
            continue;
        }
        let path = workers_dir.join(worker).join("wrangler.toml");
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(patched) = add_deleted_class(&text, CLASS) else {
            continue;
        };
        if std::fs::write(&path, patched).is_ok() {
            r.deleted_durable_objects.push(CLASS.to_string());
            r.deleted_durable_objects.sort();
        }
    }
}

/// #3319: materialise each `Postgres` binding's Hyperdrive config id into the
/// generated config at `path`, by binding. A named environment's block copies
/// the stanza from here (`bynk_emit::emitter::wrangler::environment::render`). Only ids go in: the
/// connection string never reaches a generated file.
pub(crate) fn materialise_hyperdrive_ids(path: &Path, ids: &BTreeMap<String, String>) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(patched) = bynk_emit::emitter::wrangler::materialise_hyperdrive_ids(&text, ids) else {
        return false;
    };
    if patched == text {
        return true;
    }
    std::fs::write(path, patched).is_ok()
}

/// #3301: materialise each linked `StoredSecret`'s store id into the generated
/// config at `path`, by binding. A named environment's block copies the stanza
/// from here (`bynk_emit::emitter::wrangler::environment::render`).
pub(crate) fn materialise_stored_secret_stores(
    path: &Path,
    stores: &BTreeMap<String, String>,
) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(patched) = bynk_emit::emitter::wrangler::materialise_stored_secret_stores(&text, stores)
    else {
        return false;
    };
    if patched == text {
        return true;
    }
    std::fs::write(path, patched).is_ok()
}

/// #3513 A: materialise each linked `MtlsCertificate`'s certificate id into the generated config at
/// `path`, by binding. A named environment's block copies the stanza from here
/// (`bynk_emit::emitter::wrangler::environment::render`).
pub(crate) fn materialise_mtls_certificates(
    path: &Path,
    certificates: &BTreeMap<String, String>,
) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(patched) =
        bynk_emit::emitter::wrangler::materialise_mtls_certificates(&text, certificates)
    else {
        return false;
    };
    if patched == text {
        return true;
    }
    std::fs::write(path, patched).is_ok()
}

/// P5 (#2323): why `name` cannot be an R2 bucket's, or `None` when it can.
/// R2 takes 3 to 63 characters of lowercase letters, digits and hyphens, not
/// starting or ending with a hyphen. Checked at plan time, so a derived name
/// that breaks the rule is an error naming the instance, not a failed push.
pub(crate) fn r2_bucket_name_problem(name: &str) -> Option<&'static str> {
    if !(3..=63).contains(&name.len()) {
        return Some("it must be 3 to 63 characters");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Some("it may hold only lowercase letters, digits and hyphens");
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Some("it may not start or end with a hyphen");
    }
    None
}

/// The `[env.<name>]` block of a named-environment deploy, appended to `config_text` (a test
/// stand-in for the one call `ApplyWorker::environment_block` makes). It is `bynk-emit`'s
/// renderer (1C.2, Decision A of #4039).
#[cfg(test)]
pub(crate) fn environment_block(
    config_text: &str,
    environment: &str,
    kv_ids: &BTreeMap<String, String>,
    foreign_bindings: &BTreeSet<String>,
) -> Result<String, String> {
    bynk_emit::emitter::wrangler::environment::render(
        config_text,
        environment,
        &bynk_emit::emitter::wrangler::environment::Resolved {
            kv_ids,
            foreign_bindings,
            foreign_tail_consumers: &BTreeSet::new(),
        },
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use bynk_check::worker_bindings::{BindingSource, WorkerBinding};
    use bynk_project::worker_layout::WorkerLayout;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// A fluent literal for what one context declares, so a test names only the
    /// resources it is about: `Resources::default().needs_kv().exports(&["Cart"])`.
    impl Resources {
        pub(crate) fn binds(mut self, targets: &[&str]) -> Self {
            self.binds_to = names(targets);
            self
        }
        pub(crate) fn consumes(mut self, queues: &[&str]) -> Self {
            self.queues = names(queues);
            self
        }
        /// #3898 (3c): its subscribing services' event queues and event dead-letter queues.
        pub(crate) fn event_queues(mut self, queues: &[&str]) -> Self {
            self.event_queues = names(queues);
            self
        }
        /// P2 (#2578): the queues its `Queue` instances send to.
        pub(crate) fn produces(mut self, queues: &[&str]) -> Self {
            self.producer_queues = names(queues);
            self
        }
        /// SQLite-backed Durable Object classes — the only backend the
        /// emitter declares (#1796, ADR 0438).
        pub(crate) fn exports(mut self, classes: &[&str]) -> Self {
            self.durable_objects = classes
                .iter()
                .map(|class| DurableObject {
                    class: class.to_string(),
                    storage: "sqlite".to_string(),
                    jurisdiction: None,
                })
                .collect();
            self
        }
        pub(crate) fn needs_kv(mut self) -> Self {
            self.needs_kv = true;
            self
        }
        /// #3517: the Tail Workers of the build this one names as consumers.
        pub(crate) fn tails_to(mut self, workers: &[&str]) -> Self {
            self.tails_to = names(workers);
            self
        }
        /// Derived KV instances, by binding (S4b, #1967).
        pub(crate) fn kv_instances(mut self, bindings: &[&str]) -> Self {
            self.kv_instances = names(bindings);
            self
        }
        /// Derived `R2` instances, as `(binding, derived name, jurisdiction)`
        /// (P5, #2323).
        /// Derived `RateLimit` instances, by binding (P3, #2342).
        pub(crate) fn ratelimits(mut self, bindings: &[&str]) -> Self {
            self.ratelimits = names(bindings);
            self
        }
        pub(crate) fn analytics(mut self, datasets: &[(&str, &str)]) -> Self {
            self.analytics_datasets = datasets
                .iter()
                .map(|(binding, name)| AnalyticsDecl {
                    binding: binding.to_string(),
                    name: name.to_string(),
                })
                .collect();
            self
        }
        /// Derived `StoredSecret` instances, as `(binding, store, secret)`
        /// (#3301).
        pub(crate) fn stored_secrets(mut self, secrets: &[(&str, &str, &str)]) -> Self {
            self.stored_secrets = secrets
                .iter()
                .map(|(binding, store, secret)| StoredSecretDecl {
                    binding: binding.to_string(),
                    store: store.to_string(),
                    secret: secret.to_string(),
                })
                .collect();
            self
        }
        /// Derived `AiSearch` instances, as `(binding, instance)` (#3480).
        pub(crate) fn ai_search(mut self, instances: &[(&str, &str)]) -> Self {
            self.ai_search = instances
                .iter()
                .map(|(binding, instance)| AiSearchDecl {
                    binding: binding.to_string(),
                    instance: instance.to_string(),
                })
                .collect();
            self
        }
        /// Derived `MtlsCertificate` instances, as `(binding, certificate)` (#3513 A).
        pub(crate) fn mtls_certificates(mut self, instances: &[(&str, &str)]) -> Self {
            self.mtls_certificates = instances
                .iter()
                .map(|(binding, certificate)| MtlsCertificateDecl {
                    binding: binding.to_string(),
                    certificate: certificate.to_string(),
                })
                .collect();
            self
        }
        /// Derived `Email` instances with `@allowedSenders`, as `(binding,
        /// senders)` (#3302).
        pub(crate) fn email_senders(mut self, instances: &[(&str, &[&str])]) -> Self {
            self.email_senders = instances
                .iter()
                .map(|(binding, senders)| EmailSendersDecl {
                    binding: binding.to_string(),
                    senders: senders.iter().map(|s| s.to_string()).collect(),
                })
                .collect();
            self
        }
        /// Derived `Postgres` instances, as their bindings (#3319).
        pub(crate) fn hyperdrive(mut self, bindings: &[&str]) -> Self {
            self.hyperdrive = bindings
                .iter()
                .map(|binding| HyperdriveDecl {
                    binding: binding.to_string(),
                    kind: HyperdriveKind::Postgres,
                    tls: None,
                })
                .collect();
            self
        }
        /// Derived `D1` instances, as `(binding, derived name)` (P4a, #2602).
        pub(crate) fn d1_databases(mut self, databases: &[(&str, &str)]) -> Self {
            self.d1_databases = databases
                .iter()
                .map(|(binding, name)| D1Decl {
                    binding: binding.to_string(),
                    name: name.to_string(),
                    migrations: Vec::new(),
                    jurisdiction: None,
                })
                .collect();
            self
        }

        pub(crate) fn vectorize_indexes(
            mut self,
            indexes: &[(&str, &str, i64, &str, &[&str])],
        ) -> Self {
            self.vectorize_indexes = indexes
                .iter()
                .map(
                    |(binding, name, dimensions, metric, indexed)| VectorizeDecl {
                        binding: binding.to_string(),
                        name: name.to_string(),
                        dimensions: *dimensions,
                        metric: metric.to_string(),
                        indexed: indexed.iter().map(|s| s.to_string()).collect(),
                        adopt: None,
                    },
                )
                .collect();
            self
        }

        pub(crate) fn r2_buckets(mut self, buckets: &[(&str, &str, Option<&str>)]) -> Self {
            self.r2_buckets = buckets
                .iter()
                .map(|(binding, name, jurisdiction)| R2Decl {
                    binding: binding.to_string(),
                    name: name.to_string(),
                    jurisdiction: jurisdiction.map(str::to_string),
                })
                .collect();
            self
        }
        /// The secret names the emitted manifest carries — an `actor`'s `auth`
        /// secret, which the compiler proved this Worker reads.
        pub(crate) fn declares(mut self, secrets: &[&str]) -> Self {
            self.declared_secrets = names(secrets);
            self
        }
        /// Literal `bynk.Secrets` names the compiler saw this Worker read.
        pub(crate) fn reads(mut self, secrets: &[&str]) -> Self {
            self.read_secrets = names(secrets);
            self
        }
        /// Service Bindings to foreign Workers, as `(binding, worker)`
        /// (interop I5, #1972).
        pub(crate) fn foreign(mut self, services: &[(&str, &str)]) -> Self {
            self.foreign_services = services
                .iter()
                .map(|(binding, worker)| ForeignService {
                    binding: binding.to_string(),
                    worker: worker.to_string(),
                })
                .collect();
            self
        }
        /// #3386: the signing key each `SignedCookie` actor of this context holds, as
        /// `(actor, binding)`.
        pub(crate) fn session_keys(mut self, keys: &[(&str, &str)]) -> Self {
            self.session_keys = keys
                .iter()
                .map(|(actor, binding)| SessionKey {
                    actor: actor.to_string(),
                    binding: binding.to_string(),
                    kind: SessionKeyKind::Cookie,
                    previous: None,
                })
                .collect();
            self
        }
        /// #3939: the pepper each `ApiKey` actor of this context holds, as `(actor, binding)`.
        pub(crate) fn api_key_peppers(mut self, keys: &[(&str, &str)]) -> Self {
            self.session_keys
                .extend(keys.iter().map(|(actor, binding)| SessionKey {
                    actor: actor.to_string(),
                    binding: binding.to_string(),
                    kind: SessionKeyKind::Pepper,
                    previous: None,
                }));
            self
        }
        /// #3328: this context's `from email` addresses.
        pub(crate) fn email_addresses(mut self, addresses: &[&str]) -> Self {
            self.email_addresses = addresses.iter().map(|a| a.to_string()).collect();
            self
        }
        /// This context reads at least one secret the compiler cannot name.
        pub(crate) fn reads_incompletely(mut self) -> Self {
            self.reads_complete = false;
            self
        }
    }

    pub(crate) fn project(specs: Vec<(&str, Resources)>) -> BTreeMap<String, Resources> {
        specs
            .into_iter()
            .map(|(worker, r)| (worker.to_string(), r))
            .collect()
    }

    /// A temp path unique to this process and call site.
    fn temp_config(label: &str) -> std::path::PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("bynk-{label}-{}-{unique}.toml", std::process::id()))
    }

    /// The Workers the tests' configs are built beside: a `[[services]]`
    /// target among them is a project context, any other a foreign Worker.
    const PROJECT_WORKERS: &[&str] = &["payment", "commerce-payment"];

    /// Parse `config` as `deploy` does. The literals in these tests are the
    /// emitter's real output (`bynk-emit/src/emitter/wrangler.rs`), pinned
    /// fixture-side by `bynk-tests/tests/fixtures/positive/` — 121 (an agent), 151
    /// (a queue) and 372 (KV + agent + queue in one context). Deploy reads what
    /// the emitter writes, so the two must depict the same file.
    fn parse_config(label: &str, text: &str) -> Resources {
        parse_with(label, text, "shop", &[])
    }

    /// A binding of `source`, named `name`.
    fn bnd(name: &str, source: BindingSource) -> WorkerBinding {
        WorkerBinding {
            name: name.to_string(),
            source,
        }
    }

    /// What the Worker in directory `dir` declares from `bindings`, over the
    /// tests' project Workers, with no staged migrations.
    fn declare(dir: &str, bindings: &[WorkerBinding]) -> DeclaredBindings {
        let scripts = PROJECT_WORKERS
            .iter()
            .map(|w| (w.to_string(), w.to_string()))
            .collect();
        declared_bindings(
            Path::new("/nowhere"),
            dir,
            bindings,
            &WorkerLayout::identity(),
            &scripts,
        )
        .unwrap()
    }

    /// [`parse_config`] with the bindings `bindings` gives the Worker in
    /// directory `dir`: the settings are read from `text` and the bindings
    /// from the model, as `deploy` reads a Worker.
    fn parse_with(label: &str, text: &str, dir: &str, bindings: &[WorkerBinding]) -> Resources {
        let path = temp_config(label);
        std::fs::write(&path, text).unwrap();
        let resources = read_worker(&path, declare(dir, bindings)).expect("the config parses");
        let _ = std::fs::remove_file(&path);
        resources
    }

    /// #3302: only an `Email` instance with `@allowedSenders` is declared, with
    /// its addresses, in binding order; an unrestricted one asks nothing.
    #[test]
    fn email_senders_are_the_restricted_email_instances() {
        let email = |name: &str, to: Option<&str>, senders: &[&str]| {
            bnd(
                name,
                BindingSource::Email {
                    capability: "Cap".into(),
                    to: to.map(str::to_string),
                    allowed_recipients: Vec::new(),
                    allowed_senders: names(senders),
                },
            )
        };
        let resources = parse_with(
            "email-senders",
            "name = \"shop\"\n",
            "shop",
            &[
                email("EMAIL_OPS", Some("ops@shop.example"), &[]),
                email(
                    "EMAIL_MAIL",
                    None,
                    &["orders@shop.example", "billing@shop.example"],
                ),
                email("EMAIL_ALERTS", None, &[]),
            ],
        );
        assert_eq!(
            resources.email_senders,
            [EmailSendersDecl {
                binding: "EMAIL_MAIL".to_string(),
                senders: vec![
                    "orders@shop.example".to_string(),
                    "billing@shop.example".to_string()
                ],
            }]
        );
    }

    /// #3328: the top-level `addresses` are read, sorted.
    #[test]
    fn email_addresses_are_read_from_the_top_level_addresses() {
        let resources = parse_config(
            "email-addresses",
            "name = \"shop\"\naddresses = [\"support@shop.example\", \"*@shop.example\"]\n",
        );
        assert_eq!(
            resources.email_addresses,
            ["*@shop.example", "support@shop.example"]
        );
        assert!(
            parse_config("no-addresses", "name = \"shop\"\n")
                .email_addresses
                .is_empty()
        );
    }

    /// #5130: a Worker serves static assets exactly when its config has an `[assets]` table.
    #[test]
    fn an_assets_table_marks_a_worker_that_serves_static_assets() {
        assert!(!parse_config("none", "name = \"shop\"\n").static_assets);
        assert!(
            parse_config(
                "assets",
                "name = \"shop\"\n\n[assets]\ndirectory = \"assets\"\n"
            )
            .static_assets
        );
    }

    /// A config carrying every v1 binding kind — mirrors what
    /// `emit_wrangler_toml` actually writes (`bynk-emit/src/emitter/
    /// wrangler.rs`), so a gap here is a gap the real emitter output would
    /// hit too.
    const FULL_CONFIG: &str = r#"
# Generated by bynk — do not edit by hand.
name = "api"
main = "index.ts"
compatibility_date = "2026-08-11"
compatibility_flags = ["global_fetch_strictly_public"]
addresses = ["support@shop.example"]

[[services]]
binding = "PAYMENT"
service = "payment"

[[kv_namespaces]]
binding = "KV"
id = "<KV_NAMESPACE_ID>" # set at deploy time

[version_metadata]
binding = "CF_VERSION_METADATA"

[images]
binding = "IMAGES"

[[send_email]]
name = "EMAIL_MAIL"
allowed_sender_addresses = ["orders@shop.example"]

[[secrets_store_secrets]]
binding = "SECRET_STRIPE_KEY"
store_id = "0b5e1c2a3d4f45678901234567890abc" # the id the deploy resolved
secret_name = "stripe-live"

[[durable_objects.bindings]]
name = "ORDER_ENTITY"
class_name = "OrderEntity"

[exports.OrderEntity]
type = "durable-object"
storage = "sqlite"

[triggers]
crons = ["*/5 * * * *"]

[[queues.consumers]]
queue = "jobs"
max_batch_size = 10
"#;

    fn kv_ids(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(b, i)| (b.to_string(), i.to_string()))
            .collect()
    }

    // ---- #835 slice 4: environments -------------------------------------

    /// S4b (#1967): each namespace in the `[env.<name>]` block gets its own
    /// id, by binding, never another's.
    #[test]
    fn the_environment_block_gives_each_kv_namespace_its_own_id() {
        let config = "name = \"shop-cart\"\n\n[[kv_namespaces]]\nbinding = \"KV\"\nid = \"<KV_NAMESPACE_ID>\"\n\n[[kv_namespaces]]\nbinding = \"KV_SESSIONS\"\nid = \"<KV_SESSIONS_ID>\"\n";
        let out = environment_block(
            config,
            "staging",
            &kv_ids(&[("KV", "bare-staging"), ("KV_SESSIONS", "sessions-staging")]),
            &BTreeSet::new(),
        )
        .unwrap();
        let doc: toml::Table = out.parse().unwrap();
        let namespaces = doc["env"]["staging"]["kv_namespaces"].as_array().unwrap();
        let ids: Vec<(&str, &str)> = namespaces
            .iter()
            .map(|ns| (ns["binding"].as_str().unwrap(), ns["id"].as_str().unwrap()))
            .collect();
        assert_eq!(
            ids,
            [("KV", "bare-staging"), ("KV_SESSIONS", "sessions-staging")]
        );
    }

    #[test]
    fn the_environment_block_covers_every_binding_kind() {
        let out = environment_block(
            FULL_CONFIG,
            "staging",
            &kv_ids(&[("KV", "kv-staging-id")]),
            &BTreeSet::new(),
        )
        .expect("valid TOML in, valid TOML out");

        // The top level is untouched — it still serves a plain `bynk deploy`.
        assert!(
            out.starts_with(FULL_CONFIG),
            "the original bytes must survive verbatim: {out}"
        );

        // Parsed back, not string-matched: proves the appended block is valid
        // TOML with the right shape, not merely text that looks right.
        let doc: toml::Table = out.parse().expect("synthesised output is valid TOML");
        let env = doc["env"]["staging"].as_table().expect("env.staging");

        // #1890: `compatibility_flags` is inheritable, so the environment
        // takes the top level's rather than a copy.
        assert!(!env.contains_key("compatibility_flags"));

        assert_eq!(env["kv_namespaces"][0]["binding"].as_str(), Some("KV"));
        assert_eq!(
            env["kv_namespaces"][0]["id"].as_str(),
            Some("kv-staging-id"),
            "the KV id is this environment's resolved id, not the placeholder"
        );

        assert_eq!(
            env["services"][0]["binding"].as_str(),
            Some("PAYMENT"),
            "the binding name carries over unqualified"
        );
        // #3301: bindings are not inherited, so the environment repeats the
        // linked secret with the store id the deploy resolved, or a Worker in
        // the environment has no `SECRET_STRIPE_KEY` to read.
        let secrets = env["secrets_store_secrets"].as_array().unwrap();
        assert_eq!(secrets.len(), 1);
        assert_eq!(secrets[0]["binding"].as_str(), Some("SECRET_STRIPE_KEY"));
        assert_eq!(
            secrets[0]["store_id"].as_str(),
            Some("0b5e1c2a3d4f45678901234567890abc")
        );
        assert_eq!(secrets[0]["secret_name"].as_str(), Some("stripe-live"));
        // #3328: `addresses` applies to every environment, so it stays top-level
        // and is never copied into the environment's block.
        assert!(env.get("addresses").is_none(), "{env:?}");
        // #3302: the email binding is repeated with its restrictions.
        let mail = env["send_email"].as_array().unwrap();
        assert_eq!(mail.len(), 1);
        assert_eq!(mail[0]["name"].as_str(), Some("EMAIL_MAIL"));
        assert_eq!(
            mail[0]["allowed_sender_addresses"][0].as_str(),
            Some("orders@shop.example")
        );
        // #3300: bindings are not inherited, and Version metadata names no
        // resource, so the environment repeats it as it is.
        assert_eq!(
            env["version_metadata"]["binding"].as_str(),
            Some("CF_VERSION_METADATA"),
            "the Version metadata binding is repeated, or `Version.current()` faults in the environment"
        );
        // #3515: likewise the Images binding.
        assert_eq!(
            env["images"]["binding"].as_str(),
            Some("IMAGES"),
            "the Images binding is repeated, or `Images.transform` faults in the environment"
        );
        assert_eq!(
            env["services"][0]["service"].as_str(),
            Some("payment-staging"),
            "the target is environment-qualified — DECISION C's Service Binding half"
        );
        assert_eq!(
            env["name"].as_str(),
            Some("api-staging"),
            "#2028: the deployed name is stated, from the plan's own function"
        );

        assert_eq!(
            env["queues"]["consumers"][0]["queue"].as_str(),
            Some("jobs-staging"),
            "the physical queue name is environment-qualified — DECISION C's queue half"
        );
        assert_eq!(
            env["queues"]["consumers"][0]["max_batch_size"].as_integer(),
            Some(10)
        );

        assert_eq!(
            env["durable_objects"]["bindings"][0]["class_name"].as_str(),
            Some("OrderEntity"),
            "DO bindings carry no per-environment identity — copied verbatim"
        );
        // #1796: Wrangler would inherit `exports` into the environment anyway,
        // but the block states it beside the bindings that rely on it.
        assert_eq!(
            env["exports"]["OrderEntity"]["type"].as_str(),
            Some("durable-object"),
            "exports carry no per-environment identity — copied verbatim"
        );
        assert_eq!(
            env["exports"]["OrderEntity"]["storage"].as_str(),
            Some("sqlite")
        );
        assert!(
            env.get("migrations").is_none(),
            "`migrations` and `exports` are mutually exclusive in one environment"
        );
        assert_eq!(
            env["triggers"]["crons"][0].as_str(),
            Some("*/5 * * * *"),
            "crons carry no per-environment identity — copied verbatim"
        );
    }

    #[test]
    fn the_environment_block_is_unchanged_for_the_default_environment() {
        // The apply only calls this for a non-default environment, but the
        // function itself staying a faithful no-op at the boundary is worth
        // pinning: "default" must never gain a synthesised block.
        let out = environment_block(
            FULL_CONFIG,
            "default",
            &kv_ids(&[("KV", "kv-id")]),
            &BTreeSet::new(),
        )
        .unwrap();
        let doc: toml::Table = out.parse().unwrap();
        assert_eq!(
            doc["env"]["default"]["queues"]["consumers"][0]["queue"].as_str(),
            Some("jobs"),
            "\"default\" qualifies to itself, so this is still a no-op in effect"
        );
    }

    #[test]
    fn the_environment_block_names_the_worker_even_with_nothing_to_bind() {
        // #2028: the deployed name is stated whether or not anything needs
        // binding, so the push never leans on Wrangler's default for it.
        let bare = "name = \"api\"\nmain = \"index.ts\"\n";
        let out = environment_block(bare, "staging", &BTreeMap::new(), &BTreeSet::new()).unwrap();
        assert!(out.starts_with(bare), "the top level is untouched: {out}");
        let doc: toml::Table = out.parse().unwrap();
        let block = doc["env"]["staging"].as_table().unwrap();
        assert_eq!(block["name"].as_str(), Some("api-staging"));
        assert_eq!(block.len(), 1, "a name and nothing else: {out}");
    }

    /// One binding of every [`BindingSource`] kind. The `match` has no
    /// wildcard, so a new kind is a compile error here until it is added to
    /// the list, and the guard below then sees the tables it writes.
    fn one_binding_of_every_kind() -> Vec<WorkerBinding> {
        let sample = |name: &str, source: BindingSource| WorkerBinding {
            name: name.to_string(),
            source,
        };
        let cap = || "Cap".to_string();
        let bindings = vec![
            sample(
                "SVC",
                BindingSource::Service {
                    context: "other".into(),
                },
            ),
            sample("KV", BindingSource::Kv),
            sample("KV_X", BindingSource::KvInstance { capability: cap() }),
            sample(
                "FOREIGN",
                BindingSource::ForeignService {
                    capability: cap(),
                    worker: "legacy".into(),
                },
            ),
            sample(
                "R2_X",
                BindingSource::R2Instance {
                    capability: cap(),
                    jurisdiction: None,
                },
            ),
            sample(
                "RL_X",
                BindingSource::RateLimitInstance {
                    capability: cap(),
                    limit: 10,
                    period: 60,
                },
            ),
            sample(
                "Q_X",
                BindingSource::QueueProducer {
                    capability: cap(),
                    queue: "jobs".into(),
                    signs_to: None,
                },
            ),
            sample(
                "AE_X",
                BindingSource::AnalyticsDataset { capability: cap() },
            ),
            sample(
                "D1_X",
                BindingSource::D1Database {
                    capability: cap(),
                    jurisdiction: None,
                },
            ),
            sample(
                "SECRET_X",
                BindingSource::StoredSecret {
                    capability: cap(),
                    store: "store".into(),
                    secret: "secret".into(),
                },
            ),
            sample(
                "EMAIL_X",
                BindingSource::Email {
                    capability: cap(),
                    to: None,
                    allowed_recipients: vec![],
                    allowed_senders: vec![],
                },
            ),
            sample("PG_X", BindingSource::Postgres { capability: cap() }),
            sample(
                "MYSQL_X",
                BindingSource::MySql {
                    capability: cap(),
                    tls: None,
                },
            ),
            sample(
                "VEC_X",
                BindingSource::VectorizeIndex {
                    capability: cap(),
                    dimensions: 8,
                    metric: "cosine".into(),
                    indexed: vec![],
                },
            ),
            sample(
                "CONTAINER_X",
                BindingSource::ContainerInstance {
                    capability: cap(),
                    class_name: "BoxClass".into(),
                    build: "box".into(),
                    root_from_worker: "../../..".into(),
                    port: 8080,
                    sleep_after: None,
                    instance_type: None,
                    forward: vec![],
                },
            ),
            sample(
                "AI_SEARCH_X",
                BindingSource::AiSearchInstance {
                    capability: cap(),
                    instance: "docs".into(),
                },
            ),
            sample(
                "MTLS_X",
                BindingSource::MtlsCertificate {
                    capability: cap(),
                    certificate: "acme-client".into(),
                },
            ),
            sample(
                "AGENT",
                BindingSource::Agent {
                    class_name: "Counter".into(),
                    jurisdiction: None,
                },
            ),
        ];
        for b in &bindings {
            match &b.source {
                BindingSource::Service { .. }
                | BindingSource::Kv
                | BindingSource::KvInstance { .. }
                | BindingSource::ForeignService { .. }
                | BindingSource::R2Instance { .. }
                | BindingSource::RateLimitInstance { .. }
                | BindingSource::QueueProducer { .. }
                | BindingSource::QueueDeadLetter { .. }
                | BindingSource::EventQueueProducer { .. }
                | BindingSource::AnalyticsDataset { .. }
                | BindingSource::D1Database { .. }
                | BindingSource::StoredSecret { .. }
                | BindingSource::Email { .. }
                | BindingSource::Postgres { .. }
                | BindingSource::MySql { .. }
                | BindingSource::VectorizeIndex { .. }
                | BindingSource::ContainerInstance { .. }
                | BindingSource::AiSearchInstance { .. }
                | BindingSource::MtlsCertificate { .. }
                | BindingSource::Agent { .. } => {}
                // Every registered singleton is added by the caller.
                BindingSource::Singleton { .. } => unreachable!(),
            }
        }
        bindings
    }

    /// The top-level tables `emit_wrangler_toml` writes for `bindings`, less
    /// those it writes for a Worker with no bindings at all (`name`, `main`,
    /// the compatibility keys, `triggers`, ...), which are not bindings.
    fn emitted_binding_tables(bindings: &[WorkerBinding]) -> BTreeSet<String> {
        use bynk_emit::emitter::{toml_doc::print_toml_document, wrangler::emit_wrangler_toml};
        let emit = |bindings: &[WorkerBinding]| -> toml::Table {
            let doc = emit_wrangler_toml(
                "shop",
                &bynk_project::worker_layout::WorkerLayout::identity(),
                bindings,
                &["0 * * * *".to_string()],
                &[],
                &[],
                &["orders@shop.example".to_string()],
                &[],
                Some(true),
                &Default::default(),
                &Default::default(),
            );
            print_toml_document(&doc)
                .parse()
                .expect("emitted TOML parses")
        };
        let base = emit(&[]);
        emit(bindings)
            .keys()
            .filter(|k| !base.contains_key(*k))
            .cloned()
            .collect()
    }

    /// #3577: `[env.*]` does not inherit bindings, so a table the emitter
    /// writes at the top level and the environment block does not copy leaves
    /// that binding unbound in the deployed environment. The tables are read
    /// from a real emission of every binding kind (and every registered
    /// singleton), so a new kind is held to the same rule without a list to
    /// update.
    #[test]
    fn every_table_the_emitter_writes_has_an_environment_rule_and_reaches_the_block() {
        let mut bindings = one_binding_of_every_kind();
        let cloudflare = bynk_check::firstparty::unit(bynk_check::firstparty::CLOUDFLARE_UNIT)
            .expect("the Cloudflare unit is registered");
        bindings.extend(cloudflare.singletons.iter().map(|s| WorkerBinding {
            name: s.binding.to_string(),
            source: BindingSource::Singleton {
                capability: s.capability.to_string(),
            },
        }));
        // Every top-level key of the emission has an environment rule: a key outside the
        // vocabulary would be dropped from `[env.*]` without a word (#3577, #3586).
        {
            let cloudflare = bynk_check::firstparty::unit(bynk_check::firstparty::CLOUDFLARE_UNIT)
                .expect("the Cloudflare unit is registered");
            let emitted: toml::Table = every_kind_config().parse().expect("valid TOML");
            let unruled: Vec<&String> = emitted
                .keys()
                .filter(|key| {
                    bynk_project::wrangler_keys::WranglerKey::from_top_key(key).is_none()
                        && !cloudflare
                            .singletons
                            .iter()
                            .any(|s| s.wrangler_table == key.as_str())
                })
                .collect();
            assert!(
                unruled.is_empty(),
                "the emitter writes these top-level keys, but `WranglerKey` has no environment rule for them: {unruled:?}"
            );
        }
        let tables = emitted_binding_tables(&bindings);
        assert!(
            tables.len() >= 10 && tables.contains("ai") && tables.contains("version_metadata"),
            "the emission should write every binding table: {tables:?}"
        );

        let config = {
            use bynk_emit::emitter::{toml_doc::print_toml_document, wrangler::emit_wrangler_toml};
            print_toml_document(&emit_wrangler_toml(
                "shop",
                &bynk_project::worker_layout::WorkerLayout::identity(),
                &bindings,
                &[],
                &[],
                &[],
                &[],
                &[],
                None,
                &Default::default(),
                &Default::default(),
            ))
        };
        let out = environment_block(
            &config,
            "staging",
            &kv_ids(&[("KV", "kv-id"), ("KV_X", "kv-x-id")]),
            &BTreeSet::new(),
        )
        .expect("valid TOML in, valid TOML out");
        let parsed: toml::Table = out.parse().expect("valid TOML out");
        let env = parsed["env"]["staging"]
            .as_table()
            .expect("an [env.staging] block");
        // `images` (#3578) needs no special case: it is checked as soon as the
        // emitter writes it, and its copy lands with that change.
        let missing: Vec<&String> = tables.iter().filter(|t| !env.contains_key(*t)).collect();
        assert!(
            missing.is_empty(),
            "the emitter writes these tables at the top level but `synthesise_environment_block` \
             does not copy them into `[env.*]`, so the binding is unbound in the environment: {missing:?}"
        );
    }

    /// The text of every-kind emission: one binding of every kind and every singleton, with
    /// crons, a queue consumer, a dataset `[vars]` entry, and the inherited tables a named
    /// environment leaves out (`[assets]`, `[cache]`, `[[rules]]`), as `bynk build` leaves it.
    fn every_kind_config() -> String {
        use bynk_emit::emitter::{toml_doc::print_toml_document, wrangler::emit_wrangler_toml};
        let mut bindings = one_binding_of_every_kind();
        let cloudflare = bynk_check::firstparty::unit(bynk_check::firstparty::CLOUDFLARE_UNIT)
            .expect("the Cloudflare unit is registered");
        bindings.extend(cloudflare.singletons.iter().map(|s| WorkerBinding {
            name: s.binding.to_string(),
            source: BindingSource::Singleton {
                capability: s.capability.to_string(),
            },
        }));
        let mut config = print_toml_document(&emit_wrangler_toml(
            "shop",
            &bynk_project::worker_layout::WorkerLayout::identity(),
            &bindings,
            &["0 * * * *".to_string()],
            &["jobs".to_string()],
            &[],
            &[],
            &[],
            None,
            &Default::default(),
            &Default::default(),
        ));
        config.push_str(
            "\n[assets]\ndirectory = \"assets\"\n\n[cache]\nenabled = true\n\n[[rules]]\ntype = \"CompiledWasm\"\nglobs = [\"**/*.wasm\"]\n",
        );
        config
    }

    /// Back-half paydown 1C.2, Decision C of #4039: the `[env.*]` block's bytes are pinned before
    /// anything moves. The config and the block `staging` and `eu-staging` append to it (the
    /// second for the dataset form), with a KV id resolved for each KV binding and `FOREIGN` a
    /// foreign Service Binding. A diff here is a stop-and-report, never a bless.
    #[test]
    fn the_environment_block_bytes_are_pinned() {
        let config = every_kind_config();
        let mut out = String::new();
        for environment in ["staging", "eu-staging"] {
            out.push_str(&format!("# == {environment} ==\n"));
            out.push_str(
                &environment_block(
                    &config,
                    environment,
                    &kv_ids(&[("KV", "kv-id"), ("KV_X", "kv-x-id")]),
                    &["FOREIGN".to_string()].into_iter().collect(),
                )
                .expect("valid TOML in, valid TOML out"),
            );
        }
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/deploy/fixtures/every_kind.env.toml");
        if std::env::var_os("BYNK_WRITE_ENV_FIXTURE").is_some() {
            std::fs::write(&path, &out).unwrap();
            return;
        }
        assert_eq!(
            out,
            include_str!("fixtures/every_kind.env.toml"),
            "the `[env.*]` block's bytes changed: 1C.2 must not change what `bynk deploy` hands Wrangler"
        );
    }

    #[test]
    fn the_environment_block_is_a_true_no_op_with_nothing_to_state() {
        let nameless = "main = \"index.ts\"\n";
        let out =
            environment_block(nameless, "staging", &BTreeMap::new(), &BTreeSet::new()).unwrap();
        assert_eq!(
            out, nameless,
            "no name and no binding appends nothing, not an empty [env.staging]"
        );
    }

    #[test]
    fn the_environment_block_rejects_unparseable_config() {
        assert!(
            environment_block(
                "not = valid = toml = =",
                "staging",
                &BTreeMap::new(),
                &BTreeSet::new()
            )
            .is_err()
        );
    }

    #[test]
    fn service_targets_are_the_models_service_bindings() {
        // The graph is the model's `Service` bindings, the list the config's
        // `[[services]]` is rendered from.
        assert_eq!(
            parse_with(
                "services",
                "name = \"commerce-orders\"\nmain = \"index.ts\"\n",
                "commerce-orders",
                &[bnd(
                    "COMMERCE_PAYMENT",
                    BindingSource::Service {
                        context: "commerce.payment".into()
                    }
                )],
            ),
            Resources::default().binds(&["commerce-payment"]),
        );

        // A config with no bindings is the common single-context case, and
        // declares nothing else either.
        assert_eq!(
            parse_config("bare", "name = \"api\"\nmain = \"index.ts\"\n"),
            Resources::default(),
        );
    }

    #[test]
    fn a_queue_only_context_declares_its_queues_by_name() {
        // `bynk-tests/tests/fixtures/positive/153_queue_multiple` — two
        // `from queue(...)` services in one context.
        assert_eq!(
            parse_config(
                "queues",
                r#"
name = "jobs"
main = "index.ts"
compatibility_date = "2026-08-11"
compatibility_flags = ["global_fetch_strictly_public"]

[[queues.consumers]]
queue = "high-priority"
max_batch_size = 10

[[queues.consumers]]
queue = "low-priority"
max_batch_size = 10
"#,
            ),
            Resources::default().consumes(&["high-priority", "low-priority"]),
        );
    }

    #[test]
    fn a_producer_declares_the_queues_it_sends_to_apart_from_those_it_consumes() {
        // P2 (#2578): `capability OrderEvents = Queue @name("order-events")`
        // beside a consumer of another queue, and a second producer to it.
        let producer = |name: &str, queue: &str| {
            bnd(
                name,
                BindingSource::QueueProducer {
                    capability: "Cap".into(),
                    queue: queue.into(),
                    signs_to: None,
                },
            )
        };
        let declared = parse_with(
            "producers",
            r#"
name = "shop"
main = "index.ts"

[[queues.consumers]]
queue = "order-events"
max_batch_size = 10
"#,
            "shop",
            &[
                producer("QUEUE_ORDER_EVENTS", "order-events"),
                producer("QUEUE_AUDIT", "audit"),
            ],
        );
        assert_eq!(
            declared,
            Resources::default()
                .consumes(&["order-events"])
                .produces(&["audit", "order-events"]),
        );
        assert_eq!(declared.all_queues(), names(&["audit", "order-events"]));
    }

    #[test]
    fn the_environment_block_qualifies_a_producer_queue() {
        // P2 (#2578): unqualified, staging would send into the default
        // environment's queue.
        let config = "name = \"shop\"\n\n[[queues.producers]]\nbinding = \"QUEUE_ORDER_EVENTS\"\nqueue = \"order-events\"\n";
        let out = environment_block(config, "staging", &kv_ids(&[]), &BTreeSet::new()).unwrap();
        let doc: toml::Table = out.parse().unwrap();
        let producer = &doc["env"]["staging"]["queues"]["producers"][0];
        assert_eq!(producer["queue"].as_str(), Some("order-events-staging"));
        assert_eq!(producer["binding"].as_str(), Some("QUEUE_ORDER_EVENTS"));
    }

    #[test]
    fn a_dead_letter_queue_is_created_like_a_queue_the_context_sends_to() {
        // #3877: the dead-letter queue is read from the consumer's table, so it is made before
        // the push and recorded only when Bynk made it (a producer-style queue).
        let declared = parse_with(
            "dead-letter",
            r#"
name = "shop"
main = "index.ts"

[[queues.consumers]]
queue = "outbound-email"
max_batch_size = 10
dead_letter_queue = "outbound-email-dlq"
"#,
            "shop",
            &[],
        );
        assert_eq!(
            declared,
            Resources::default()
                .consumes(&["outbound-email"])
                .produces(&["outbound-email-dlq"]),
        );
        assert_eq!(
            declared.all_queues(),
            names(&["outbound-email", "outbound-email-dlq"])
        );
    }

    /// #3898 (3c): a subscriber's event queue and event dead-letter queue are the `EventQueue`
    /// kind's, not the queues the project consumes or sends to; and the environment block names
    /// them as the deploy and the Worker's entry do, hash kept and slug cut to fit.
    #[test]
    fn a_subscribers_event_queues_are_taken_out_of_its_queues() {
        let ev =
            bynk_project::environment::event_queue_name("default", "shop", "OnPlaced").unwrap();
        let dl =
            bynk_project::environment::event_dead_letter_queue_name("default", "shop", "OnPlaced")
                .unwrap();
        let config = format!(
            "name = \"shop\"\nmain = \"index.ts\"\n\n[[queues.consumers]]\nqueue = \"jobs\"\n\n[[queues.consumers]]\nqueue = \"{ev}\"\nmax_retries = 3\ndead_letter_queue = \"{dl}\"\n"
        );
        let declared = parse_with("event-queues", &config, "shop", &[]);
        assert_eq!(declared.queues, names(&["jobs"]));
        assert!(declared.producer_queues.is_empty());
        // #3898 (4a): the consumed event queue, and only it (the dead-letter queue is sent to).
        assert_eq!(declared.consumed_event_queues, BTreeSet::from([ev.clone()]));
        let mut both = vec![ev.clone(), dl.clone()];
        both.sort();
        assert_eq!(declared.event_queues, both);
        let out = environment_block(&config, "staging", &kv_ids(&[]), &BTreeSet::new()).unwrap();
        let doc: toml::Table = out.parse().unwrap();
        let consumer = &doc["env"]["staging"]["queues"]["consumers"][1];
        assert_eq!(
            consumer["queue"].as_str(),
            bynk_project::environment::qualify_event_queue("staging", &ev).as_deref()
        );
        assert_eq!(
            consumer["dead_letter_queue"].as_str(),
            bynk_project::environment::qualify_event_queue("staging", &dl).as_deref()
        );
        // The Worker is told its environment, so its entry routes the queue's exact name there.
        assert_eq!(
            doc["env"]["staging"]["vars"]["__BYNK_ENVIRONMENT"].as_str(),
            Some("staging")
        );
    }

    /// #4652 follow-up: a Worker that consumes only its own queues is told its environment too, so
    /// its entry routes `jobs-staging` to `jobs` exactly, never by a prefix; a Worker that
    /// consumes no queue, and any Worker in `default`, is told nothing.
    #[test]
    fn a_queue_consumer_is_told_its_environment() {
        let plain = "name = \"shop\"\n\n[[queues.consumers]]\nqueue = \"jobs\"\n";
        let out = environment_block(plain, "staging", &kv_ids(&[]), &BTreeSet::new()).unwrap();
        let doc: toml::Table = out.parse().unwrap();
        assert_eq!(
            doc["env"]["staging"]["vars"]["__BYNK_ENVIRONMENT"].as_str(),
            Some("staging"),
            "{out}"
        );
        let producer =
            "name = \"shop\"\n\n[[queues.producers]]\nqueue = \"jobs\"\nbinding = \"JOBS\"\n";
        let out = environment_block(producer, "staging", &kv_ids(&[]), &BTreeSet::new()).unwrap();
        assert!(!out.contains("__BYNK_ENVIRONMENT"), "{out}");
        let out = environment_block(plain, "default", &kv_ids(&[]), &BTreeSet::new()).unwrap();
        assert!(!out.contains("__BYNK_ENVIRONMENT"), "{out}");
    }

    #[test]
    fn the_environment_block_qualifies_a_dead_letter_queue() {
        let config = "name = \"shop\"\n\n[[queues.consumers]]\nqueue = \"outbound-email\"\nmax_batch_size = 10\ndead_letter_queue = \"outbound-email-dlq\"\n";
        let out = environment_block(config, "staging", &kv_ids(&[]), &BTreeSet::new()).unwrap();
        let doc: toml::Table = out.parse().unwrap();
        let consumer = &doc["env"]["staging"]["queues"]["consumers"][0];
        assert_eq!(consumer["queue"].as_str(), Some("outbound-email-staging"));
        assert_eq!(
            consumer["dead_letter_queue"].as_str(),
            Some("outbound-email-dlq-staging")
        );
        assert_eq!(consumer["max_batch_size"].as_integer(), Some(10));
    }

    #[test]
    fn a_do_only_context_declares_the_classes_the_push_will_export() {
        // `bynk-tests/tests/fixtures/positive/121_workers_with_agent` — an agent, so
        // a DO binding and the `exports` entry that registers its class.
        assert_eq!(
            parse_config(
                "durable-objects",
                r#"
name = "cart"
main = "index.ts"
compatibility_date = "2026-08-11"
compatibility_flags = ["global_fetch_strictly_public"]

[[durable_objects.bindings]]
name = "CART_ENTITY"
class_name = "CartEntity"

[exports.CartEntity]
type = "durable-object"
storage = "sqlite"
"#,
            ),
            Resources::default().exports(&["CartEntity"]),
        );
    }

    #[test]
    fn a_context_declaring_every_v1_resource_is_read_whole() {
        // `bynk-tests/tests/fixtures/positive/372_kv_agent_queue_workers` — the
        // combination slice 1 completes: KV (slice 0), an agent's export and
        // a queue, in one context. Each kind is read independently, so one
        // present must not mask another.
        assert_eq!(
            parse_with(
                "everything",
                r#"
name = "ops-hub"
main = "index.ts"
compatibility_date = "2026-08-11"
compatibility_flags = ["global_fetch_strictly_public"]

[[durable_objects.bindings]]
name = "JOB_LEDGER"
class_name = "JobLedger"

[exports.JobLedger]
type = "durable-object"
storage = "sqlite"

[[queues.consumers]]
queue = "job-intake"
max_batch_size = 10
"#,
                "ops-hub",
                &[bnd("KV", BindingSource::Kv)],
            ),
            Resources::default()
                .needs_kv()
                .exports(&["JobLedger"])
                .consumes(&["job-intake"]),
        );
    }

    #[test]
    fn only_live_durable_object_exports_are_read() {
        // #1796: `exports` is Cloudflare's map for more than Durable Objects
        // (a `type = "worker"` entrypoint), and a tombstone (`deleted`,
        // `renamed`) names a class the push *retires*. Neither is a class the plan may claim is declared.
        // The emitter writes only the first kind today; the rule is written
        // for the file, not for the emitter's current habit. The storage is
        // read, not assumed, so a hand-edited `legacy-kv` shows as one.
        assert_eq!(
            parse_config(
                "exports-kinds",
                r#"
name = "cart"
main = "index.ts"

[exports.Basket]
type = "durable-object"
state = "created"
storage = "legacy-kv"

[exports.Cart]
type = "durable-object"
storage = "sqlite"

[exports.Gone]
type = "durable-object"
state = "deleted"

[exports.Old]
type = "durable-object"
state = "renamed"
renamed_to = "Cart"

[exports.Entry]
type = "worker"
"#,
            )
            .durable_objects,
            vec![
                DurableObject {
                    class: "Basket".to_string(),
                    storage: "legacy-kv".to_string(),
                    jurisdiction: None,
                },
                DurableObject {
                    class: "Cart".to_string(),
                    storage: "sqlite".to_string(),
                    jurisdiction: None,
                },
            ],
        );
    }

    /// State-migrations S3 (#2248): tombstones are read as what they do — a
    /// rename (old → new) and a deletion — never as declared classes.
    #[test]
    fn tombstones_are_read_as_renames_and_deletions() {
        let resources = parse_config(
            "exports-tombstones",
            r#"
name = "shop"
main = "index.ts"

[exports.Basket]
type = "durable-object"
storage = "sqlite"

[exports.Cart]
type = "durable-object"
state = "renamed"
renamed_to = "Basket"

[exports.Wishlist]
type = "durable-object"
state = "deleted"
"#,
        );
        assert_eq!(
            resources.renamed_durable_objects,
            vec![("Cart".to_string(), "Basket".to_string())]
        );
        assert_eq!(
            resources.deleted_durable_objects,
            vec!["Wishlist".to_string()]
        );
        assert_eq!(resources.durable_objects.len(), 1);
    }

    /// #3898 (4b): a Worker whose last push hosted the events fan-out class is told to retire it:
    /// the tombstone goes into its generated config and its declarations. A Worker the ledger does
    /// not record as hosting it, or one that declares the class, is left alone.
    #[test]
    fn the_fan_out_class_is_retired_only_where_the_ledger_hosted_it() {
        use bynk_emit::emitter::wrangler::EVENTS_FANOUT_CLASS_NAME as CLASS;
        let dir = std::env::temp_dir().join(format!("bynk-retire-fanout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = "name = \"shop\"\nmain = \"index.ts\"\n";
        for worker in ["hosted", "never", "declared"] {
            std::fs::create_dir_all(dir.join(worker)).unwrap();
            std::fs::write(dir.join(worker).join("wrangler.toml"), config).unwrap();
        }
        let mut lock = DeployLock::default();
        for worker in ["hosted", "declared"] {
            lock.record_agent_jurisdictions(
                "default",
                worker,
                BTreeMap::from([(CLASS.to_string(), "none".to_string())]),
            );
        }
        let mut resources = BTreeMap::from([
            ("hosted".to_string(), Resources::default()),
            ("never".to_string(), Resources::default()),
            (
                "declared".to_string(),
                Resources::default().exports(&[CLASS]),
            ),
        ]);
        retire_events_fanout(&mut resources, &lock, "default", &dir);
        assert_eq!(resources["hosted"].deleted_durable_objects, [CLASS]);
        let text = std::fs::read_to_string(dir.join("hosted/wrangler.toml")).unwrap();
        assert!(
            text.contains(&format!("[exports.{CLASS}]"))
                && text.contains("type = \"durable-object\"")
                && text.contains("state = \"deleted\""),
            "{text}"
        );
        // Not recorded as hosted: untouched, file and declarations.
        assert!(resources["never"].deleted_durable_objects.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.join("never/wrangler.toml")).unwrap(),
            config
        );
        // Declared live by the build: nothing to retire.
        assert!(resources["declared"].deleted_durable_objects.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.join("declared/wrangler.toml")).unwrap(),
            config
        );
        // Another environment has no record.
        let mut other = BTreeMap::from([("hosted".to_string(), Resources::default())]);
        retire_events_fanout(&mut other, &lock, "staging", &dir);
        assert!(other["hosted"].deleted_durable_objects.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rate_limiters_are_declared_by_binding_name() {
        // P3 (#2342): a limiter is declared under its binding name.
        let limiter = |name: &str, limit, period| {
            bnd(
                name,
                BindingSource::RateLimitInstance {
                    capability: "Cap".into(),
                    limit,
                    period,
                },
            )
        };
        let resources = parse_with(
            "ratelimits",
            "name = \"registry-publish\"\n",
            "registry-publish",
            &[
                limiter("RATELIMIT_READ_LIMIT", 1000, 10),
                limiter("RATELIMIT_PUBLISH_LIMIT", 20, 60),
            ],
        );
        assert_eq!(
            resources.ratelimits,
            ["RATELIMIT_PUBLISH_LIMIT", "RATELIMIT_READ_LIMIT"]
        );
        assert!(!resources.needs_kv && resources.r2_buckets.is_empty());
    }

    #[test]
    fn analytics_datasets_are_declared_and_qualified_per_environment() {
        // P3b (#2582): read in binding order, and qualified with `_`.
        let config = "name = \"shop-cart\"\n\n[[analytics_engine_datasets]]\nbinding = \"ANALYTICS_SIGNUPS\"\ndataset = \"shop_cart_signups\"\n";
        assert_eq!(
            parse_with(
                "analytics",
                config,
                "shop-cart",
                &[bnd(
                    "ANALYTICS_SIGNUPS",
                    BindingSource::AnalyticsDataset {
                        capability: "Cap".into()
                    }
                )]
            )
            .analytics_datasets,
            [AnalyticsDecl {
                binding: "ANALYTICS_SIGNUPS".into(),
                name: "shop_cart_signups".into(),
            }]
        );
        let out =
            environment_block(config, "eu-staging", &BTreeMap::new(), &BTreeSet::new()).unwrap();
        let doc: toml::Table = out.parse().unwrap();
        let datasets = doc["env"]["eu-staging"]["analytics_engine_datasets"]
            .as_array()
            .unwrap();
        assert_eq!(
            datasets[0]["dataset"].as_str(),
            Some("shop_cart_signups_eu_staging")
        );
        assert_eq!(datasets[0]["binding"].as_str(), Some("ANALYTICS_SIGNUPS"));
        assert_eq!(
            analytics_dataset_name("default", "shop_cart_signups"),
            "shop_cart_signups"
        );
    }

    #[test]
    fn the_dataset_var_is_qualified_per_environment_and_merged_into_the_vars_there() {
        // #3513 B: `Analytics.dataset()` reads `BYNK_DATASET_<BINDING>`, so a staging block
        // carries the staging name, beside any other variable the config has (kept as written).
        let config = "name = \"shop-cart\"\n\n[vars]\nBYNK_DATASET_ANALYTICS_SIGNUPS = \"shop_cart_signups\"\nGREETING = \"hello\"\n\n[[analytics_engine_datasets]]\nbinding = \"ANALYTICS_SIGNUPS\"\ndataset = \"shop_cart_signups\"\n";
        let out = environment_block(config, "staging", &BTreeMap::new(), &BTreeSet::new()).unwrap();
        let doc: toml::Table = out.parse().unwrap();
        let vars = &doc["env"]["staging"]["vars"];
        assert_eq!(
            vars["BYNK_DATASET_ANALYTICS_SIGNUPS"].as_str(),
            Some("shop_cart_signups_staging")
        );
        assert_eq!(vars["GREETING"].as_str(), Some("hello"));
        // The dataset the binding writes to is the same name the var reads.
        assert_eq!(
            doc["env"]["staging"]["analytics_engine_datasets"][0]["dataset"].as_str(),
            Some("shop_cart_signups_staging")
        );
    }

    #[test]
    fn r2_buckets_are_declared_with_their_names_and_jurisdictions() {
        // P5 (#2323): fixture `2323_r2_workers`'s buckets, in binding order.
        let bucket = |name: &str, jurisdiction: Option<&str>| {
            bnd(
                name,
                BindingSource::R2Instance {
                    capability: "Cap".into(),
                    jurisdiction: jurisdiction.map(str::to_string),
                },
            )
        };
        let resources = parse_with(
            "r2-buckets",
            "name = \"registry-store\"\n",
            "registry-store",
            &[
                bucket("R2_INDEXES", Some("eu")),
                bucket("R2_ARCHIVES", None),
            ],
        );
        assert_eq!(
            resources.r2_buckets,
            [
                R2Decl {
                    binding: "R2_ARCHIVES".into(),
                    name: "registry-store-archives".into(),
                    jurisdiction: None
                },
                R2Decl {
                    binding: "R2_INDEXES".into(),
                    name: "registry-store-indexes".into(),
                    jurisdiction: Some("eu".into())
                },
            ]
        );
        assert!(!resources.needs_kv && resources.kv_instances.is_empty());
    }

    #[test]
    fn a_databases_migrations_are_read_in_order_from_its_copied_directory() {
        // P4b (#2608): the files beside the config, as wrangler will apply them.
        let dir = std::env::temp_dir().join(format!(
            "bynk-d1-migrations-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let migrations = dir.join("shop/migrations/shop-orders");
        std::fs::create_dir_all(&migrations).unwrap();
        for file in ["0002_more.sql", "0001_create.sql"] {
            std::fs::write(migrations.join(file), "SELECT 1;").unwrap();
        }
        let declared = declared_bindings(
            &dir,
            "shop",
            &[bnd(
                "D1_ORDERS",
                BindingSource::D1Database {
                    capability: "Cap".into(),
                    jurisdiction: None,
                },
            )],
            &WorkerLayout::identity(),
            &BTreeMap::new(),
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            declared.unwrap().d1_databases[0].migrations,
            ["0001_create.sql", "0002_more.sql"]
        );
    }

    #[test]
    fn d1_databases_are_declared_in_binding_order_and_copied_into_a_named_environment() {
        // P4a (#2602).
        let config = "name = \"shop-cart\"\n\n[[d1_databases]]\nbinding = \"D1_ORDERS\"\ndatabase_name = \"shop-cart-orders\"\ndatabase_id = \"<D1_ORDERS_ID>\"\n\n[[d1_databases]]\nbinding = \"D1_AUDIT\"\ndatabase_name = \"shop-cart-audit\"\ndatabase_id = \"<D1_AUDIT_ID>\"\n";
        let database = |name: &str| {
            bnd(
                name,
                BindingSource::D1Database {
                    capability: "Cap".into(),
                    jurisdiction: None,
                },
            )
        };
        let resources = parse_with(
            "d1-databases",
            config,
            "shop-cart",
            &[database("D1_ORDERS"), database("D1_AUDIT")],
        );
        assert_eq!(
            resources.d1_databases,
            [
                D1Decl {
                    binding: "D1_AUDIT".into(),
                    name: "shop-cart-audit".into(),
                    migrations: Vec::new(),
                    jurisdiction: None,
                },
                D1Decl {
                    binding: "D1_ORDERS".into(),
                    name: "shop-cart-orders".into(),
                    migrations: Vec::new(),
                    jurisdiction: None,
                },
            ]
        );
        assert_eq!(
            d1_database_name("staging", "shop-cart-orders"),
            "shop-cart-orders-staging"
        );
        let materialised = bynk_emit::emitter::wrangler::materialise_d1_databases(
            config,
            &BTreeMap::from([(
                "D1_ORDERS".to_string(),
                ("shop-cart-orders-staging".to_string(), "id-9".to_string()),
            )]),
        )
        .unwrap();
        let out = environment_block(&materialised, "staging", &BTreeMap::new(), &BTreeSet::new())
            .unwrap();
        let doc: toml::Table = out.parse().unwrap();
        let databases = doc["env"]["staging"]["d1_databases"].as_array().unwrap();
        assert_eq!(
            databases[0]["database_name"].as_str(),
            Some("shop-cart-orders-staging")
        );
        assert_eq!(databases[0]["database_id"].as_str(), Some("id-9"));
        // An entry not named is left as the emitter wrote it.
        assert_eq!(databases[1]["database_id"].as_str(), Some("<D1_AUDIT_ID>"));
    }

    #[test]
    fn a_named_environment_qualifies_each_bucket_and_keeps_its_jurisdiction() {
        let config = "name = \"registry-store\"\n\n[[r2_buckets]]\nbinding = \"R2_INDEXES\"\nbucket_name = \"registry-store-indexes\"\njurisdiction = \"eu\"\n";
        let out = environment_block(config, "staging", &BTreeMap::new(), &BTreeSet::new()).unwrap();
        let doc: toml::Table = out.parse().unwrap();
        let buckets = doc["env"]["staging"]["r2_buckets"].as_array().unwrap();
        assert_eq!(
            buckets[0]["bucket_name"].as_str(),
            Some("registry-store-indexes-staging")
        );
        assert_eq!(buckets[0]["jurisdiction"].as_str(), Some("eu"));
        // The top level still serves the plain `bynk deploy`.
        assert!(out.starts_with(config));
        assert_eq!(
            r2_bucket_name("default", "registry-store-indexes"),
            "registry-store-indexes"
        );
    }

    #[test]
    fn vectorize_names_follow_cloudflares_observed_rules() {
        // #3496: the verdicts Cloudflare gave a real account (#3479).
        // A trailing underscore was not probed; it is accepted deliberately.
        for ok in [
            "revertprobe-app-docs",
            "probe_underscore",
            "my_index",
            "a",
            "a_",
        ] {
            assert_eq!(vectorize_index_name_problem(ok), None, "{ok}");
        }
        for bad in [
            "9probe-leading-digit",
            "Probe-Upper",
            "probe.dot",
            "",
            "-a",
            "a-",
            "_a",
        ] {
            assert!(vectorize_index_name_problem(bad).is_some(), "{bad}");
        }
        assert!(vectorize_index_name_problem(&"a".repeat(65)).is_some());
        assert_eq!(vectorize_index_name_problem(&"a".repeat(64)), None);
    }

    #[test]
    fn r2_names_are_held_to_r2s_rules() {
        assert_eq!(r2_bucket_name_problem("shop-cart-archives"), None);
        assert_eq!(r2_bucket_name_problem("a1b"), None);
        assert!(r2_bucket_name_problem("ab").is_some());
        assert!(r2_bucket_name_problem(&"a".repeat(64)).is_some());
        assert_eq!(r2_bucket_name_problem(&"a".repeat(63)), None);
        assert!(r2_bucket_name_problem("shop_cart-archives").is_some());
        assert!(r2_bucket_name_problem("Shop-cart").is_some());
        assert!(r2_bucket_name_problem("-shop").is_some());
        assert!(r2_bucket_name_problem("shop-").is_some());
    }

    #[test]
    fn the_bare_namespace_and_each_instance_are_declared_apart() {
        // S4b (#1967): fixture `1966_derived_kv_workers`'s namespaces beside
        // the bare `KV`. The config lists them in emission order; the
        // instances come back in binding order.
        let instance = |name: &str| {
            bnd(
                name,
                BindingSource::KvInstance {
                    capability: "Cap".into(),
                },
            )
        };
        let resources = parse_with(
            "kv-instances",
            "name = \"shop-cart\"\n",
            "shop-cart",
            &[
                bnd("KV", BindingSource::Kv),
                instance("KV_SESSIONS"),
                instance("KV_PRICE_CACHE"),
            ],
        );
        assert!(resources.needs_kv);
        assert_eq!(
            resources.kv_instances,
            names(&["KV_PRICE_CACHE", "KV_SESSIONS"])
        );
        let instances_only = parse_with(
            "kv-instances-only",
            "name = \"shop-cart\"\n",
            "shop-cart",
            &[instance("KV_SESSIONS")],
        );
        assert!(
            !instances_only.needs_kv,
            "an instance is not the bare namespace"
        );
        assert_eq!(instances_only.kv_instances, names(&["KV_SESSIONS"]));
    }

    #[test]
    fn a_live_durable_object_export_without_storage_is_refused() {
        // Review of #1803: dropping it would understate the plan. The config
        // is the one the push sends, so a malformed entry stops the deploy
        // here, naming the class, before wrangler is ever asked.
        let path = temp_config("exports-no-storage");
        std::fs::write(
            &path,
            "name = \"cart\"\n\n[exports.Cart]\ntype = \"durable-object\"\n",
        )
        .unwrap();
        let err = read_worker(&path, DeclaredBindings::default())
            .expect_err("a live class with no backend is refused");
        let _ = std::fs::remove_file(&path);
        assert!(
            err.contains("`exports.Cart`") && err.contains("`storage`"),
            "{err}"
        );
    }

    /// #3477: a container is declared from the model's `ContainerInstance`,
    /// which states what the config's `[[containers]]` stanza does not; the
    /// `[env.<name>]` block copies the application, and the config alone does
    /// not describe a container.
    #[test]
    fn a_container_is_declared_from_the_model() {
        let declared = declare(
            "shop",
            &[bnd(
                "CONTAINER_RENDERER",
                BindingSource::ContainerInstance {
                    capability: "Renderer".into(),
                    class_name: "__Container_Renderer".into(),
                    build: "containers/render".into(),
                    root_from_worker: "../../..".into(),
                    port: 8080,
                    sleep_after: None,
                    instance_type: Some("standard-1".into()),
                    forward: Vec::new(),
                },
            )],
        );
        assert_eq!(
            declared.containers,
            [ContainerDecl {
                capability: "Renderer".into(),
                class: "__Container_Renderer".into(),
                build: "containers/render".into(),
                instance_type: Some("standard-1".into()),
                adopt: None,
            }]
        );
        let text = "name = \"shop\"\n\n[[containers]]\nclass_name = \"__Container_Renderer\"\nscheduling_policy = \"durable_object\"\n\n[containers.images.Renderer]\ndockerfile = \"../../../containers/render/Dockerfile\"\nbuild_context = \"../../../containers/render\"\n";
        let synthesised =
            environment_block(text, "staging", &BTreeMap::new(), &BTreeSet::new()).unwrap();
        let doc: toml::Table = synthesised.parse().unwrap();
        let copied = &doc["env"]["staging"]["containers"][0];
        assert_eq!(copied["scheduling_policy"].as_str(), Some("durable_object"));
        assert!(copied["images"]["Renderer"].get("dockerfile").is_some());
    }

    /// #3479: an index's name and configuration are declared from the model's
    /// `VectorizeIndex` (an index made with a guessed shape cannot be
    /// corrected), and a named environment's block carries the qualified name.
    #[test]
    fn a_vectorize_index_is_declared_from_the_model() {
        let declared = declare(
            "shop",
            &[bnd(
                "VECTORIZE_DOCS",
                BindingSource::VectorizeIndex {
                    capability: "Cap".into(),
                    dimensions: 768,
                    metric: "cosine".into(),
                    indexed: vec!["category:string".into()],
                },
            )],
        );
        assert_eq!(
            declared.vectorize_indexes,
            [VectorizeDecl {
                binding: "VECTORIZE_DOCS".into(),
                name: "shop-docs".into(),
                dimensions: 768,
                metric: "cosine".into(),
                indexed: vec!["category:string".into()],
                adopt: None,
            }]
        );
        let text = "name = \"shop\"\n\n[[vectorize]]\nbinding = \"VECTORIZE_DOCS\"\nindex_name = \"shop-docs\"\n";
        let synthesised =
            environment_block(text, "staging", &BTreeMap::new(), &BTreeSet::new()).unwrap();
        assert!(
            synthesised.contains("index_name = \"shop-docs-staging\""),
            "{synthesised}"
        );
    }

    /// Hyperdrive H5 (#3322): a `MySql` binding is MySQL's, with its `@tls`
    /// mode; a `Postgres` one is Postgres'.
    #[test]
    fn a_hyperdrive_binding_is_mysql_or_postgres_by_its_source() {
        let declared = declare(
            "shop",
            &[
                bnd(
                    "HYPERDRIVE_MAIN",
                    BindingSource::Postgres {
                        capability: "Main".into(),
                    },
                ),
                bnd(
                    "HYPERDRIVE_LEGACY",
                    BindingSource::MySql {
                        capability: "Legacy".into(),
                        tls: Some("verify-ca".into()),
                    },
                ),
            ],
        );
        let kinds: Vec<_> = declared
            .hyperdrive
            .iter()
            .map(|h| (h.binding.as_str(), h.kind, h.tls.as_deref()))
            .collect();
        assert_eq!(
            kinds,
            [
                (
                    "HYPERDRIVE_LEGACY",
                    HyperdriveKind::MySql,
                    Some("verify-ca")
                ),
                ("HYPERDRIVE_MAIN", HyperdriveKind::Postgres, None),
            ]
        );
    }

    #[test]
    fn the_manifest_is_absent_empty_or_versioned() {
        let dir = std::env::temp_dir().join(format!(
            "bynk-secrets-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(bynk_emit::emitter::secrets::SECRETS_MANIFEST);

        // Absent is the empty answer, not an error: a context with no secrets of
        // any kind emits no file. `read_complete` is true *vacuously* — such a
        // context names nothing, computed or otherwise.
        let absent = read_secrets_manifest(&dir).expect("an absent manifest is not an error");
        assert!(absent.declared.is_empty() && absent.read.is_empty());
        assert!(absent.read_complete);

        std::fs::write(
            &path,
            r#"{"version":2,"declared":["AUTH_JWT_SECRET"],"read":["API_KEY"],"read_complete":false}"#,
        )
        .unwrap();
        let read = read_secrets_manifest(&dir).expect("a v2 manifest parses");
        assert_eq!(read.declared, vec!["AUTH_JWT_SECRET".to_string()]);
        assert_eq!(read.read, vec!["API_KEY".to_string()]);
        assert!(!read.read_complete);

        // #3939 (K1): a pepper's entry says so; an entry without `kind` is a signing key, as every
        // older manifest's is.
        std::fs::write(
            &path,
            r#"{"version":2,"declared":[],"session":[{"actor":"User","secret":"SESSION_KEY"},{"actor":"Client","secret":"CLIENT_KEY_PEPPER","kind":"pepper"}]}"#,
        )
        .unwrap();
        let read = read_secrets_manifest(&dir).expect("a v2 manifest with session keys parses");
        let kinds: Vec<(&str, SessionKeyKind)> = read
            .session
            .iter()
            .map(|k| (k.binding.as_str(), k.kind))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("SESSION_KEY", SessionKeyKind::Cookie),
                ("CLIENT_KEY_PEPPER", SessionKeyKind::Pepper)
            ]
        );

        // v1 is refused rather than read with defaults, and that is the point:
        // a v1 file carries no evidence either way about computed names, so
        // defaulting `read_complete` to true for it would make the driver claim
        // a completeness nothing established (ADR 0196 D2). The two constants
        // are independent — the emitter's `MANIFEST_VERSION` and this one — so
        // a stale build tree is exactly what this catches.
        std::fs::write(&path, r#"{"version":1,"declared":["AUTH_JWT_SECRET"]}"#).unwrap();
        assert!(read_secrets_manifest(&dir).is_err());

        // A version from the future is refused for the same reason.
        std::fs::write(&path, r#"{"version":3,"declared":[]}"#).unwrap();
        assert!(read_secrets_manifest(&dir).is_err());

        // Damaged rather than merely old — it sits beside a config we just read.
        std::fs::write(&path, "{not json").unwrap();
        assert!(read_secrets_manifest(&dir).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod foreign_service_tests {
    use super::*;
    use bynk_check::worker_bindings::{BindingSource, WorkerBinding};
    use bynk_project::worker_groups::{WorkerGroup, WorkerGroups};
    use bynk_project::worker_layout::WorkerLayout;

    fn bnd(name: &str, source: BindingSource) -> WorkerBinding {
        WorkerBinding {
            name: name.to_string(),
            source,
        }
    }

    fn foreign(name: &str, worker: &str) -> WorkerBinding {
        bnd(
            name,
            BindingSource::ForeignService {
                capability: "Cap".into(),
                worker: worker.into(),
            },
        )
    }

    const WITH_FOREIGN: &str = r#"
name = "shop-billing"
main = "index.ts"
compatibility_date = "2026-08-11"
compatibility_flags = ["global_fetch_strictly_public"]

[[services]]
binding = "PAYMENT"
service = "payment"

[[services]]
binding = "SERVICE_LEDGER"
service = "ledger"

[[services]]
binding = "SERVICE_BILLING"
service = "legacy-billing"
"#;

    /// Interop I5 (#1972): a `[[services]]` target that is none of the
    /// build's Workers is a foreign Worker, kept out of the deploy graph.
    #[test]
    fn a_service_to_a_worker_outside_the_build_is_foreign() {
        let resources = declared_bindings(
            Path::new("/nowhere"),
            "shop-billing",
            &[
                bnd(
                    "PAYMENT",
                    BindingSource::Service {
                        context: "payment".into(),
                    },
                ),
                foreign("SERVICE_LEDGER", "ledger"),
                foreign("SERVICE_BILLING", "legacy-billing"),
            ],
            &WorkerLayout::identity(),
            &BTreeMap::from([("payment".to_string(), "payment".to_string())]),
        )
        .unwrap();
        assert_eq!(resources.binds_to, ["payment"]);
        assert_eq!(
            resources.foreign_services,
            [
                ForeignService {
                    binding: "SERVICE_BILLING".into(),
                    worker: "legacy-billing".into()
                },
                ForeignService {
                    binding: "SERVICE_LEDGER".into(),
                    worker: "ledger".into()
                },
            ]
        );
    }

    /// Interop I5 (#1972): under `--env`, a project context's target is
    /// qualified and a foreign Worker's is copied as declared — Bynk did not
    /// name it, so `legacy-billing-staging` would be a Worker nobody made.
    #[test]
    fn the_environment_block_leaves_a_foreign_target_as_declared() {
        let foreign: BTreeSet<String> = ["SERVICE_BILLING", "SERVICE_LEDGER"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let out = environment_block(WITH_FOREIGN, "staging", &BTreeMap::new(), &foreign).unwrap();
        let doc: toml::Table = out.parse().unwrap();
        let services: Vec<(&str, &str)> = doc["env"]["staging"]["services"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["binding"].as_str().unwrap(),
                    s["service"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            services,
            [
                ("PAYMENT", "payment-staging"),
                ("SERVICE_LEDGER", "ledger"),
                ("SERVICE_BILLING", "legacy-billing"),
            ]
        );
    }

    /// #3562 (G4-0): a `[deploy.workers.<key>]` group is one Worker, keyed by its
    /// directory. A Service Binding names its target's *script* name, which a
    /// group's `name` makes differ from the directory; and a member calling another
    /// member is the Worker binding to itself, which is no edge.
    #[test]
    fn a_group_is_one_node_in_the_deploy_graph() {
        let root = std::env::temp_dir().join(format!("bynk-group-graph-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (dir, name) in [
            ("core", "core-script"),
            ("web", "web"),
            ("pay", "pay"),
            ("odd", "odd"),
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(
                root.join(dir).join("wrangler.toml"),
                format!("name = \"{name}\"\n"),
            )
            .unwrap();
        }
        // `core` is a group renamed `core-script`; it binds to itself and to `pay`.
        // `web` binds to the group by its script name. `odd` names the group's
        // *directory*, which is not a script on Cloudflare.
        let model = bynk_emit::emit_model::WorkersBuild {
            bindings: bynk_emit::emitter::WorkerBindings::of_workers(BTreeMap::from([
                (
                    "core".to_string(),
                    vec![foreign("B0", "core-script"), foreign("B1", "pay")],
                ),
                ("web".to_string(), vec![foreign("B0", "core-script")]),
                ("pay".to_string(), Vec::new()),
                ("odd".to_string(), vec![foreign("B0", "core")]),
            ])),
            layout: WorkerLayout::from_groups(&WorkerGroups::from([(
                "core".to_string(),
                WorkerGroup {
                    contexts: vec!["shop.orders".to_string(), "shop.pricing".to_string()],
                    name: Some("core-script".to_string()),
                    ..WorkerGroup::default()
                },
            )])),
        };
        let workers: Vec<String> = ["core", "odd", "pay", "web"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let resources = project_resources(&root, &workers, &model).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(resources["core"].binds_to, ["pay"], "no edge to itself");
        assert_eq!(resources["web"].binds_to, ["core"], "by directory");
        assert!(resources["web"].foreign_services.is_empty());
        assert!(
            resources["odd"].binds_to.is_empty(),
            "a directory is no target"
        );
        assert_eq!(resources["odd"].foreign_services.len(), 1);
        let graph = crate::deploy::graph::service_graph(&resources);
        assert_eq!(
            crate::deploy::graph::deploy_order(&workers, &graph).unwrap(),
            ["pay", "core", "odd", "web"]
        );
    }

    /// #3562 (G5): the agent-move guard reads a group's `bynk-agents.json`; one that is there but
    /// unreadable is an error, never an empty answer that turns the guard off.
    #[test]
    fn a_malformed_agents_manifest_is_an_error() {
        let dir = std::env::temp_dir().join(format!("bynk-agents-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let resources = Resources::default();
        std::fs::write(dir.join(bynk_emit::AGENTS_MANIFEST), "{ not json").unwrap();
        let err = read_agent_contexts(&dir, "core", &resources).unwrap_err();
        assert!(err.contains("bynk-agents.json"), "{err}");
        std::fs::write(
            dir.join(bynk_emit::AGENTS_MANIFEST),
            r#"{"agents":{"shop.orders":["Cart"]}}"#,
        )
        .unwrap();
        let read = read_agent_contexts(&dir, "core", &resources).unwrap();
        assert_eq!(read["shop.orders"], ["Cart"]);
        // #3565: a manifest without `tombstones` carries none; one with names them per context.
        assert!(read_agent_tombstones(&dir, &resources).unwrap().is_empty());
        std::fs::write(
            dir.join(bynk_emit::AGENTS_MANIFEST),
            r#"{"agents":{"shop.orders":["Cart"]},"tombstones":{"shop.orders":["Trolley"]}}"#,
        )
        .unwrap();
        assert_eq!(
            read_agent_tombstones(&dir, &resources).unwrap()["shop.orders"],
            ["Trolley"]
        );
        // An older bynk reads the agents as before: its reader knows no `tombstones` and skips it.
        assert_eq!(
            read_agent_contexts(&dir, "core", &resources).unwrap()["shop.orders"],
            ["Cart"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
