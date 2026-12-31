//! #2096: the JSON Schema types for the `bynk.toml` tables this crate checks.
//!
//! `[project]`, `[paths]`, `[workers]`, `[unstable]` and the packaging tables
//! are read by hand, from a `toml::Table`, against
//! [`MANIFEST_TABLES`](crate::MANIFEST_TABLES) and
//! [`MANIFEST_MAP_TABLES`](crate::MANIFEST_MAP_TABLES), so there is no serde
//! struct to derive a schema from. These types describe them for an
//! editor instead: each field's doc comment is the description a TOML extension
//! shows on hover. `[lsp]` is here too, because its reader lives in `bynk-lsp`,
//! which nothing that assembles the schema can depend on; `bynk-lsp`'s own test
//! holds its `LspSection` to this one. `[fmt]` is not here: `bynk-fmt` derives it
//! from the struct that reads it (`bynk_fmt::fmt_table_schema`).
//!
//! `cargo xtask manifest-schema` assembles the whole schema, and its test fails
//! when a table or key here disagrees with
//! [`MANIFEST_TABLES`](crate::MANIFEST_TABLES) or the committed
//! schema is stale. Only built with the `schema` feature.

use schemars::{JsonSchema, Schema, SchemaGenerator};

use crate::manifest::EDITIONS;

/// A list of paths, or one path on its own (`include = "src"`).
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
enum PathList {
    One(String),
    Many(Vec<String>),
}

/// Project metadata. `name` and `version` are for display only, and have no
/// default.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct ProjectTable {
    /// Display name for the project.
    name: Option<String>,
    /// Version string for the project.
    version: Option<String>,
    /// The language edition the project is written for. `"2027"` is the only
    /// one, so the key changes nothing yet. Default: `"2027"`.
    #[schemars(extend("enum" = EDITIONS, "default" = "2027"))]
    edition: Option<String>,
}

/// The project's source trees. Each path is relative to the directory holding
/// `bynk.toml`. A conventional `src/` (and `tests/`) project, or a flat one with
/// its `.bynk` files at the root, needs no `[paths]` table.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct PathsTable {
    /// Trees to compile. Default: the conventional roots that exist (`src`, and
    /// `tests` when present), or the project root itself when neither does.
    include: Option<PathList>,
    /// Subtrees to skip during discovery (monorepo, vendored or generated
    /// `.bynk`). The tool's own `out` and `node_modules` caches and
    /// dot-directories are always skipped. Default: `[]`.
    #[schemars(extend("default" = []))]
    exclude: Option<PathList>,
}

/// Language-server settings, read by `bynk-lsp`.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LspTable {
    /// When diagnostics are computed: `"live"` (as you type) or `"on_save"`.
    /// Default: `"live"`.
    #[schemars(extend("enum" = ["live", "on_save"], "default" = "live"))]
    diagnostics_mode: Option<String>,
    /// Debounce interval, in milliseconds, for live diagnostics. Default: `300`.
    #[schemars(extend("default" = 300))]
    diagnostics_debounce_ms: Option<u64>,
}

/// Settings for the Cloudflare Workers a Workers build emits (`bynk compile
/// --target workers`, `bynk dev`, `bynk deploy`).
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct WorkersTable {
    /// Extra Cloudflare compatibility flags for every Worker's `wrangler.toml`,
    /// after the default set (`global_fetch_strictly_public`). Names aren't
    /// checked; a flag listed twice, or one already on by default, is dropped
    /// with a warning. Default: `[]`.
    #[schemars(extend("default" = []))]
    compatibility_flags: Option<Vec<String>>,
    /// Whether every Worker is served on its `*.workers.dev` URL: written as
    /// `workers_dev` in each `wrangler.toml`. Set `false` to take the Workers
    /// off `workers.dev`. Unset leaves the key out, so Cloudflare's default
    /// (on) applies.
    workers_dev: Option<bool>,
    /// Workers Logs, so `Logger.log`'s structured fields are queryable on
    /// Cloudflare. On by default; written as `[observability]` into every
    /// `wrangler.toml`, which each environment inherits. A worker group
    /// overrides it key by key under `[deploy.workers.<key>.observability]`.
    observability: Option<ObservabilityTable>,
    /// The CPU time each Worker may use per request, in milliseconds, written as
    /// `[limits] cpu_ms`: raise it for CPU-heavy work such as password hashing.
    /// From `1` to `300000`; a limit above the account's plan is Cloudflare's
    /// error at deploy. Unset leaves Cloudflare's default. A worker group
    /// overrides it.
    #[schemars(extend("minimum" = 1, "maximum" = 300000))]
    cpu_ms: Option<u32>,
    /// `"smart"` turns on Smart Placement for every Worker (written as
    /// `[placement] mode = "smart"`): the Worker runs near the back end it
    /// talks to, such as a `D1` database, rather than near the user. `"off"`
    /// (the default) leaves Cloudflare's default placement. A worker group
    /// overrides it.
    #[schemars(extend("enum" = ["smart", "off"], "default" = "off"))]
    placement: Option<String>,
}

/// `[workers.observability]` (and a worker group's own `observability`).
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct ObservabilityTable {
    /// Whether Workers Logs collects the Worker's logs. Default: `true`.
    #[schemars(extend("default" = true))]
    enabled: Option<bool>,
    /// The fraction of invocations whose logs are kept, from `0` to `1`: lower
    /// it for a noisy Worker. Default: `1`.
    #[schemars(extend("default" = 1, "minimum" = 0, "maximum" = 1))]
    head_sampling_rate: Option<f64>,
    /// Whether Cloudflare's Issues groups the Worker's failures and alerts on
    /// them. Unset, a deploy leaves the setting out, which turns Issues off.
    issues: Option<bool>,
}

/// Where `bynk deploy` gets each `Postgres` capability's Hyperdrive config.
/// No table holds a connection string: it is a secret, and `bynk.toml` is
/// committed.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DeployTable {
    /// Hyperdrive settings, keyed by the `Postgres` capability's name
    /// (`capability Main = Postgres` is `Main`).
    hyperdrive: Option<std::collections::BTreeMap<String, DeployHyperdriveEntry>>,
    /// Vectorize settings, keyed by the `Vectorize` capability's name
    /// (`capability Docs = Vectorize …` is `Docs`).
    vectorize: Option<std::collections::BTreeMap<String, DeployVectorizeEntry>>,
    /// Inbound-email addresses per environment, keyed by an address a
    /// `from email` service names (`from email("support@shop.example")` is
    /// `support@shop.example`). A named environment claims no address unless
    /// it is mapped here.
    email: Option<std::collections::BTreeMap<String, DeployEmailEntry>>,
    /// Tail Workers that receive every Worker's trace events (Workers Logs
    /// events, exceptions and `console` output), by context name
    /// (`ops.logs`, a context with a `from tail` service) or
    /// `foreign("<worker>")` for a Worker outside the build. A Worker the
    /// list names is an observer and gets none itself; a worker group's own
    /// `tail_consumers` replaces the list for that Worker. Tail Workers need
    /// the Workers Paid plan.
    #[schemars(extend("items" = {"type": "string"}))]
    tail_consumers: Option<Vec<String>>,
    /// Container settings, keyed by the `Container` capability's name
    /// (`capability Renderer = Container …` is `Renderer`).
    containers: Option<std::collections::BTreeMap<String, DeployContainerEntry>>,
    /// Worker groups, keyed by the group's identity: which contexts share one
    /// Worker. A context in no group stays its own Worker, named by its
    /// dashed name.
    workers: Option<std::collections::BTreeMap<String, DeployWorkerEntry>>,
    /// Per-environment deploy settings, keyed by the `--env` name (`default`
    /// when none is given).
    environments: Option<std::collections::BTreeMap<String, DeployEnvironmentEntry>>,
}

/// One deployment environment's settings.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DeployEnvironmentEntry {
    /// The fraction of this environment's requests whose deployed Worker
    /// records a request trace, from `0` to `1`: `0.01` traces one request in a
    /// hundred. Each sampled request prints one `__bynk_trace:` line that
    /// `bynk tail --format json` reports as a `request` event. Off by default:
    /// without it (or at `0`) the Worker is built exactly as before.
    #[schemars(extend("minimum" = 0, "maximum" = 1, "default" = 0))]
    trace_sample: Option<f64>,
}

/// One group: the contexts that are deployed as one Worker.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DeployWorkerEntry {
    /// The members, as qualified context names (`shop.orders`). Each context
    /// is in one group only; there are no globs, so adding a context to a
    /// group is a visible change here.
    contexts: Vec<String>,
    /// The Worker's script name on Cloudflare: 1 to 63 lowercase letters,
    /// digits or `-`. Default: the group's key. The key stays the group's
    /// identity (its ledger entry, `--worker` selector and `workers/<key>/`
    /// directory); changing the key or the name makes a different Worker.
    name: Option<String>,
    /// Route patterns the Worker is attached to, like `pay.example.com/*`, in
    /// the default environment only: a named one (`--env staging`) claims none.
    routes: Option<Vec<String>>,
    /// Custom domains the Worker is attached to, like `pay.example.com`, in the
    /// default environment only: a named one (`--env staging`) claims none.
    custom_domains: Option<Vec<String>>,
    /// This Worker's Workers Logs settings, laid over `[workers.observability]`
    /// key by key: `head_sampling_rate = 0.01` for a noisy Worker.
    observability: Option<ObservabilityTable>,
    /// This Worker's CPU limit, in milliseconds, over `[workers] cpu_ms`.
    #[schemars(extend("minimum" = 1, "maximum" = 300000))]
    cpu_ms: Option<u32>,
    /// This Worker's Tail Worker consumers, replacing `[deploy] tail_consumers`
    /// for it; `[]` turns them off for this Worker.
    #[schemars(extend("items" = {"type": "string"}))]
    tail_consumers: Option<Vec<String>>,
    /// This Worker's placement, `"smart"` or `"off"`, over `[workers] placement`.
    #[schemars(extend("enum" = ["smart", "off"]))]
    placement: Option<String>,
}

/// One `Container` capability's image at deploy.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DeployContainerEntry {
    /// Prebuilt images by deployment environment (`default`, or an `--env`
    /// name), each `registry.cloudflare.com/<ACCOUNT_ID>/<REPOSITORY>@sha256:<DIGEST>`:
    /// in Cloudflare's own registry and named by digest. An environment listed
    /// here runs that image and is never built, so the deploy needs no Docker;
    /// without an entry the image is built from `@build`'s Dockerfile.
    image: std::collections::BTreeMap<String, String>,
}

/// One `from email` address, as a named environment claims it.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DeployEmailEntry {
    /// The address each deployment environment claims in place of this one,
    /// by `--env` name (`default` is never mapped: it claims the address as
    /// the source writes it). Wrangler applies `addresses` to a Worker at its
    /// top level only, so an environment with no entry here claims nothing
    /// and leaves production's routing rules alone. The Worker for a mapped
    /// environment accepts mail to the mapped address, and the domain needs
    /// Email Routing enabled.
    address: std::collections::BTreeMap<String, String>,
}

/// One `Vectorize` capability's index at deploy.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DeployVectorizeEntry {
    /// Names of Vectorize indexes that already exist, by deployment
    /// environment (`default`, or an `--env` name). An environment listed here
    /// is adopted: `bynk deploy` checks its dimensions and metric against the
    /// declaration and never creates, changes or deletes it. Without an entry
    /// the deploy creates the index.
    index: std::collections::BTreeMap<String, String>,
}

/// One `Postgres` capability's Hyperdrive config at deploy.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DeployHyperdriveEntry {
    /// The name of the environment variable `bynk deploy` reads the
    /// connection string from (`postgres://user:password@host:5432/db`). The
    /// deploy creates the Hyperdrive config from it, or updates the config
    /// when the string changes. The string is never written to the ledger,
    /// the plan or a generated file. A missing variable fails the deploy.
    connection_env: Option<String>,
    /// Hyperdrive config ids that already exist, by deployment environment
    /// (`default`, or an `--env` name). An environment listed here is adopted
    /// as it is and needs no connection string.
    config_id: Option<std::collections::BTreeMap<String, String>>,
}

/// Settings `bynk dev` reads.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DevTable {
    /// Local Hyperdrive connection strings, keyed by the `Postgres`
    /// capability's name.
    hyperdrive: Option<std::collections::BTreeMap<String, DevHyperdriveEntry>>,
    /// Acknowledges that Workers AI has no local simulation: under `bynk dev`
    /// a call runs on your Cloudflare account and may incur charges. `bynk dev`
    /// warns once, on the first call, unless this is `"allow"`. See Cloudflare's
    /// Workers AI pricing page.
    ai: Option<DevAck>,
    /// Acknowledges that Vectorize has no local simulation: under `bynk dev` a
    /// call runs against your own index on your Cloudflare account and may
    /// incur charges. `bynk dev` warns once, on the first call, unless this is
    /// `"allow"`. See Cloudflare's Vectorize pricing page.
    vectorize: Option<DevAck>,
    /// The Vectorize index of your own that `bynk dev` binds, keyed by the
    /// `Vectorize` capability's name (`Docs = "docs-dev"`). It must already
    /// exist with the declaration's dimensions and metric: `bynk dev` never
    /// creates one, and never uses the deploy's derived name. A capability
    /// with no entry is unbound under `bynk dev`.
    #[serde(rename = "vectorize-index")]
    vectorize_index: Option<std::collections::BTreeMap<String, String>>,
    /// Acknowledges that AI Search has no local simulation: under `bynk dev`
    /// a call goes to your deployed instance on your Cloudflare account and may
    /// incur charges. `bynk dev` warns once, on the first call, unless this is
    /// `"allow"`. See Cloudflare's AI Search pricing page.
    #[serde(rename = "ai-search")]
    ai_search: Option<DevAck>,
    /// Acknowledges that an mTLS certificate binding has no local simulation: under `bynk dev` a
    /// call runs on Cloudflare, presenting your account's certificate to the origin the URL
    /// names, so it needs a certificate `bynk deploy` has linked. `bynk dev` warns once, on the
    /// first call, unless this is `"allow"`. See Cloudflare's mTLS bindings page.
    mtls: Option<DevAck>,
    /// Acknowledges that Analytics SQL has no local implementation: under `bynk dev` a query
    /// runs on your Cloudflare account and reads your deployed datasets. `bynk dev` warns once,
    /// on the first query, unless this is `"allow"`. See Cloudflare's Analytics Engine SQL API
    /// page.
    #[serde(rename = "analytics-sql")]
    analytics_sql: Option<DevAck>,
}

/// The one value a `[dev]` acknowledgement takes.
#[derive(JsonSchema)]
#[allow(dead_code)]
enum DevAck {
    /// Silence the warning.
    #[serde(rename = "allow")]
    Allow,
}

/// One `Postgres` capability's connection string under `bynk dev`.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DevHyperdriveEntry {
    /// The name of the environment variable `bynk dev` reads the local
    /// connection string from, and hands to `wrangler dev` as
    /// `CLOUDFLARE_HYPERDRIVE_LOCAL_CONNECTION_STRING_<BINDING>`.
    connection_env: String,
}

/// Defaults for `bynk build`, which takes no flags. A flag overrides its key.
/// `bynk compile` and `bynk dev`/`deploy`/`test` do not read this table.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct BuildTable {
    /// The output directory, relative to the project root. Must stay inside
    /// the project. Default: `"out"`.
    #[schemars(extend("default" = "out"))]
    out: Option<String>,
    /// The build topology: `"bundle"` is one deployment unit, `"workers"` one
    /// Cloudflare Worker per context. Default: `"bundle"`.
    #[schemars(extend("enum" = ["bundle", "workers"], "default" = "bundle"))]
    target: Option<String>,
    /// The surface binding: `"cloudflare"`, `"node"` or `"browser"` (`bundle`
    /// only). Default: `"cloudflare"`.
    #[schemars(extend("enum" = ["cloudflare", "node", "browser"], "default" = "cloudflare"))]
    platform: Option<String>,
    /// The artefact language: `"ts"` (typed TypeScript) or `"js"` (types
    /// stripped). Default: `"ts"`.
    #[schemars(extend("enum" = ["ts", "js"], "default" = "ts"))]
    emit: Option<String>,
    /// The package manager that installs the npm packages of the build
    /// directory `bynk test`, `bynk dev` and `bynk deploy` generate:
    /// `"npm"`, `"pnpm"`, `"bun"` or `"yarn"` (Yarn classic). Unset, bynk
    /// detects the one you use, from the `packageManager` field of the project
    /// root's `package.json`, then a lockfile there, then how bynk was
    /// started, then the first of npm, pnpm and bun on PATH. The environment
    /// variable `BYNK_PACKAGE_MANAGER` overrides this.
    #[schemars(extend("enum" = ["npm", "pnpm", "bun", "yarn"]))]
    package_manager: Option<String>,
    /// Where `bynk build` writes the typed TypeScript client for the project's
    /// `from http` services (#3508). Absent, `bynk build` writes none.
    client: Option<ClientTable>,
}

/// `[build.client]`: the typed TypeScript client `bynk build` writes beside its
/// other outputs. `bynk client` reads it for the flags it is not given.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct ClientTable {
    /// Where to write the client, relative to the project root: a `.ts` file with
    /// `layout = "file"`, a directory with `layout = "dir"`. It may leave the
    /// project, since a front end often lives beside the Bynk project.
    out: String,
    /// `"file"` writes one module; `"dir"` writes `index.ts`, `types.ts`,
    /// `codecs.ts` and `runtime.ts`. Default: `"file"`.
    #[schemars(extend("enum" = ["file", "dir"], "default" = "file"))]
    layout: Option<String>,
    /// The `from http` services to include, as `Name` or `unit.Name`. Default:
    /// every one.
    service: Option<Vec<String>>,
}

/// Switches for checks that read more than the source.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct CheckTable {
    /// Whether each literal `D1` statement is prepared against the schema the
    /// binding's migrations build, so a syntax error, an unknown table or
    /// column, or a wrong parameter count is reported by `bynk check`. Turn it
    /// off for a project whose SQL depends on tables created some other way,
    /// such as DDL run at request time. Default: `true`.
    #[schemars(extend("default" = true))]
    d1_sql: Option<bool>,
}

/// Named build profiles, read by `bynk build --profile <name>` (default
/// `release`). Only `dev` and `release` exist. A value here overrides the
/// profile's built-in default, and a command-line flag overrides both.
/// `bynk test`, `dev`, `deploy` and `compile` do not read this table.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct ProfileTable {
    /// The `dev` profile.
    dev: Option<ProfileSettings>,
    /// The `release` profile.
    release: Option<ProfileSettings>,
}

/// One profile's settings.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct ProfileSettings {
    /// Whether the build carries the function-contract call-site guard.
    /// Default: `true` in `dev`, `false` in `release`.
    contracts: Option<bool>,
}

/// Opts in to experimental standard-library items, which carry no
/// compatibility promise and can't be used until they are listed here.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct UnstableTable {
    /// Item paths to allow: a unit (`bynk.cloudflare`), an item it exports
    /// (`bynk.cloudflare.Kv`), or a capability operation
    /// (`bynk.cloudflare.Kv.list`). An entry covers its path and everything
    /// under it. Default: `[]`.
    #[schemars(extend("default" = []))]
    allow: Option<Vec<String>>,
}

/// The deployments `bynk test --against <name>` may run the `system` suites
/// against (end-to-end testing). A bare URL is never accepted on the command
/// line: a target has to be named here.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct TestTable {
    /// Named targets, as `[test.targets.<name>]`. `dev` is reserved for the
    /// local `bynk dev` the runner starts itself.
    targets: Option<std::collections::BTreeMap<String, TestTargetTable>>,
    /// What `bynk test --mutate` leaves unmutated.
    mutate: Option<TestMutateTable>,
    /// What a test's `Postgres` instance is: `"stub"` (a test never reaches a
    /// database; each operation faults until it is stubbed) or `"pglite"`
    /// (PGlite, Postgres compiled to WASM, runs the statements on a fresh
    /// in-memory database per case, with `schema.sql` applied). Default:
    /// `"stub"`.
    #[schemars(extend("default" = "stub"))]
    postgres: Option<TestPostgresKind>,
}

/// The values of `[test] postgres`.
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
#[allow(dead_code)]
enum TestPostgresKind {
    Stub,
    Pglite,
}

/// `bynk test --mutate`'s configuration.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct TestMutateTable {
    /// Path globs (`src/generated/**`), `unit.decl` names (`orders.legacy_refund`) and rule
    /// clauses (`orders.Order.line_is_fixed_once_opened`, or `payments.fakeCharge.ensures` for every
    /// clause of a kind) whose operators are never mutated. Default: `[]`.
    #[schemars(extend("default" = []))]
    exclude: Option<Vec<String>>,
}

/// One deployment `bynk test --against <name>` runs against.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct TestTargetTable {
    /// Each Worker's base URL, keyed by its worker-directory name
    /// (`url.shop-orders = "https://shop-orders-preview.example.workers.dev"`).
    url: std::collections::BTreeMap<String, String>,
    /// The names of the secrets the deployed Workers verify with. Their values
    /// are read from the environment when the suites run, never from this
    /// file. Default: `[]`.
    #[schemars(extend("default" = []))]
    secrets: Option<Vec<String>>,
    /// The non-secret values the target was deployed with. A case runs
    /// against the target only if its `env` agrees with them. Default: `{}`.
    vars: Option<std::collections::BTreeMap<String, String>>,
    /// Marks a production deployment, which `--against` refuses. Default:
    /// `false`.
    #[schemars(extend("default" = false))]
    production: Option<bool>,
}

/// A shareable project's identity. A project has `[package]` or `[project]`,
/// never both.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct PackageTable {
    /// The package's name, `organisation/package` (`acme/money`). The
    /// organisation matches `[a-z][a-z0-9-]*`; the package matches
    /// `[a-z][a-z0-9_]*` and isn't a Bynk keyword, since a dependency's
    /// alias defaults to it. The organisation `bynk` is reserved.
    #[schemars(extend("pattern" = "^[a-z][a-z0-9-]*/[a-z][a-z0-9_]*$"))]
    name: String,
    /// The package's version, in strict semver (`1.4.0`). Publishing will
    /// require it.
    version: Option<String>,
    /// A one-line description of the package.
    description: Option<String>,
    /// The package's licence, as an SPDX expression (`MIT`).
    license: Option<String>,
    /// The URL of the package's source repository.
    repository: Option<String>,
    /// The oldest `bynk` the package compiles with: a bare semver version
    /// (`0.925.0`), not a range. A toolchain older than this refuses the
    /// package with `bynk.package.toolchain_too_old`, and a registry skips the
    /// version for it. Name a released version you have tested against.
    toolchain: Option<String>,
    /// The language edition the package is written for, whatever edition the
    /// project that depends on it uses. `"2027"` is the only one, so the key
    /// changes nothing yet. Default: `"2027"`.
    #[schemars(extend("enum" = EDITIONS, "default" = "2027"))]
    edition: Option<String>,
    /// The units the package shares: commons and adapters it declares, never
    /// a context. Default: every commons and adapter.
    exports: Option<Vec<String>>,
}

/// One dependency: `package`, and exactly one of `version`, `git` (with
/// `rev`) or `path`. `path` and `git` dependencies resolve (`git` through
/// `bynk.lock`); `version` is refused until packaging slice 4.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct DependencyEntry {
    /// The package, as `organisation/package`.
    package: String,
    /// A pinned version range from the registry (`^1.4`). Refused until
    /// packaging slice 4.
    version: Option<String>,
    /// A git repository URL (`https://`, `ssh://` or `user@host:path`). Needs
    /// `rev`; locked to a commit in `bynk.lock`.
    git: Option<String>,
    /// The tag, branch or commit of `git` to use.
    rev: Option<String>,
    /// A directory holding the package's `bynk.toml`, relative to this
    /// project.
    path: Option<String>,
}

/// The packages this project depends on, keyed by alias: the name source
/// reaches each one's units by (`<alias>.<unit>`). An alias matches
/// `[a-z][a-z0-9_]*`, isn't a Bynk keyword, and isn't `bynk`. Only a
/// dependency's exported commons and adapters are reachable.
#[derive(JsonSchema)]
#[schemars(extend("propertyNames" = { "pattern": "^[a-z][a-z0-9_]*$" }))]
#[allow(dead_code)]
struct DependenciesTable(std::collections::BTreeMap<String, DependencyEntry>);

/// The packages only this project's tests depend on, keyed by alias, as in
/// `[dependencies]`. Only a suite may reach them, and a deployable build
/// never includes them.
#[derive(JsonSchema)]
#[schemars(extend("propertyNames" = { "pattern": "^[a-z][a-z0-9_]*$" }))]
#[allow(dead_code)]
struct DevDependenciesTable(std::collections::BTreeMap<String, DependencyEntry>);

/// One package registry. Credentials never go here: a token is read from
/// `BYNK_REGISTRY_<NAME>_TOKEN` or the user credentials file.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct RegistryEntry {
    /// The registry's index URL: `https://`, or `http://` to `localhost` only.
    index: String,
    /// The organisations whose packages resolve on this registry. An
    /// organisation is listed under one registry at most, and never `bynk`.
    organisations: Option<Vec<String>>,
    /// The registry this one mirrors: `bynk` (the first-party registry) or
    /// another registry here that isn't itself a mirror. Not with
    /// `organisations`.
    #[serde(rename = "mirror-of")]
    mirror_of: Option<String>,
    /// The registry's pinned signing key, `ed25519:<base64>`.
    key: Option<String>,
}

/// Package registries, keyed by name (`[a-z][a-z0-9-]*`, not `bynk`). Checked
/// now, used once packages are fetched. In a workspace, only the root declares
/// them.
#[derive(JsonSchema)]
#[schemars(extend("propertyNames" = { "pattern": "^[a-z][a-z0-9-]*$" }))]
#[allow(dead_code)]
struct RegistriesTable(std::collections::BTreeMap<String, RegistryEntry>);

/// A build-time variable's value: what an `env(NAME)` constant is declared as.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
enum VarValueSchema {
    Text(String),
    Number(i64),
    Flag(bool),
    List(Vec<String>),
}

/// Build-time variables, by name (`[A-Z][A-Z0-9_]*`): the values the project's
/// `const X: T = env(NAME[, default])` constants take, in every environment
/// (`default` included). They are resolved when the project is built, from this
/// committed file only, and are not Wrangler's run-time `[vars]`. A name no
/// `env(…)` constant reads is an error, so a typo cannot leave a default in
/// force.
#[derive(JsonSchema)]
#[schemars(extend("propertyNames" = { "pattern": "^[A-Z][A-Z0-9_]*$" }))]
#[allow(dead_code)]
struct VarsTable(std::collections::BTreeMap<String, VarValueSchema>);

/// One environment's settings.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct EnvEntry {
    /// This environment's build-time variables, over `[vars]`.
    vars: Option<VarsTable>,
}

/// Per-environment settings, keyed by the environment's name (the `--env`
/// value).
#[derive(JsonSchema)]
#[allow(dead_code)]
struct EnvTable(std::collections::BTreeMap<String, EnvEntry>);

/// The project's copy of Bynk Faults, which `bynk faults` reads. Experimental.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct FaultsTable {
    /// Where the copy is served: `https://` and a host, with no path. The key
    /// that reads it is never written here: it comes from the
    /// `BYNK_FAULTS_KEY` environment variable.
    url: Option<String>,
}

/// Makes this directory a workspace root: a group of projects that `bynk
/// check`, `fmt` and `test` run across. A workspace root isn't a project:
/// its `bynk.toml` holds only `[workspace]` and `[registries]`.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct WorkspaceTable {
    /// The member directories, relative to the root. A component may use `*`
    /// and `?`, each `*` within one directory level (`packages/*`). Each
    /// member holds its own `bynk.toml`.
    members: Vec<String>,
    /// Directories `members` matches that aren't members, as patterns.
    /// Default: `[]`.
    #[schemars(extend("default" = []))]
    exclude: Option<Vec<String>>,
}

/// The schema of the `bynk.toml` table `name`, or `None` for a table this
/// crate doesn't describe (`fmt`, which is `bynk-fmt`'s, or an unknown name).
pub fn table_schema(name: &str, generator: &mut SchemaGenerator) -> Option<Schema> {
    Some(match name {
        "project" => generator.subschema_for::<ProjectTable>(),
        "paths" => generator.subschema_for::<PathsTable>(),
        "lsp" => generator.subschema_for::<LspTable>(),
        "workers" => generator.subschema_for::<WorkersTable>(),
        "deploy" => generator.subschema_for::<DeployTable>(),
        "dev" => generator.subschema_for::<DevTable>(),
        "build" => generator.subschema_for::<BuildTable>(),
        "check" => generator.subschema_for::<CheckTable>(),
        "profile" => generator.subschema_for::<ProfileTable>(),
        "unstable" => generator.subschema_for::<UnstableTable>(),
        "test" => generator.subschema_for::<TestTable>(),
        "faults" => generator.subschema_for::<FaultsTable>(),
        "package" => generator.subschema_for::<PackageTable>(),
        "workspace" => generator.subschema_for::<WorkspaceTable>(),
        "dependencies" => generator.subschema_for::<DependenciesTable>(),
        "dev-dependencies" => generator.subschema_for::<DevDependenciesTable>(),
        "registries" => generator.subschema_for::<RegistriesTable>(),
        "vars" => generator.subschema_for::<VarsTable>(),
        "env" => generator.subschema_for::<EnvTable>(),
        _ => return None,
    })
}
