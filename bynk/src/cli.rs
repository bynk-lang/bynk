//! The `bynk` driver command-line interface.
//!
//! The developer front-end: `doctor` / `new` / `dev`, plus the everyday
//! `check` / `fmt` / `test` (v0.138, #487). `check`, `compile`, `fmt` and `test` run the
//! linked pipeline in-process.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::doctor::{Capability, DoctorOptions};
use crate::report::Format;

#[derive(Parser, Debug)]
#[command(name = "bynk", version, about = "The Bynk driver", long_about = None)]
pub struct Cli {
    /// Don't print per-context progress from `build`, `dev` and `deploy`.
    #[arg(short, long, global = true)]
    pub quiet: bool,
    /// When to colour output: `auto` colours a terminal unless `NO_COLOR` is
    /// set, `always` colours a pipe or file too, and `never` doesn't colour.
    /// Machine-readable formats are never coloured.
    #[arg(
        long = "color",
        visible_alias = "colour",
        value_name = "WHEN",
        value_enum,
        default_value_t,
        global = true
    )]
    pub color: bynk_driver::colour::ColourChoice,
    #[command(subcommand)]
    pub command: Command,
}

/// `bynk eval --tier` (#3798).
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalTierArg {
    Unit,
    System,
}

/// The flags of `bynk eval` (#3585).
#[derive(clap::Args, Debug, Clone)]
pub struct EvalCommand {
    /// Project directory. Defaults to the current directory.
    #[arg(default_value = ".")]
    pub input: PathBuf,
    /// The unit (a `commons` or `context`, by dotted name) whose scope the
    /// snippet is evaluated in.
    #[arg(long)]
    pub unit: String,
    /// The snippet. When absent it is read from stdin.
    #[arg(long)]
    pub expr: Option<String>,
    /// Evaluate against the unsaved buffers given as JSON on stdin, as
    /// `bynk compile --sources-stdin` does: `{ "<absolute path>": "<text>" }`.
    /// Stdin then holds the buffers, so the snippet must be `--expr`.
    #[arg(long)]
    pub sources_stdin: bool,
    /// Build `--unit`'s own suite in, and evaluate the snippet inside it, so the
    /// suite's `stub`s, `fn`s and fixtures apply. The value must be the unit
    /// named by `--unit`. By default the project's own suites are left out.
    #[arg(long, value_name = "UNIT")]
    pub suite: Option<String>,
    /// The test tier the snippet runs at: `unit` (the default), or `system`, where `Wire(…)` and
    /// the HTTP boundary a route's own refusals come from are available (a slower evaluation).
    #[arg(long, value_enum, default_value_t = EvalTierArg::Unit)]
    pub tier: EvalTierArg,
    /// Kill the evaluation after this many seconds and report it timed out.
    #[arg(long, value_name = "SECONDS", default_value_t = crate::eval::default_timeout_secs(), value_parser = clap::value_parser!(u64).range(1..))]
    pub timeout: u64,
}

/// The headings `bynk --help` sorts its subcommands under, in order. clap has
/// no subcommand headings of its own, so [`command`] renders this listing into
/// the help template; every visible subcommand must appear exactly once.
pub const COMMAND_GROUPS: &[(&str, &[&str])] = &[
    (
        "Project",
        &[
            "new", "check", "fmt", "test", "eval", "build", "compile", "openapi", "client", "token",
        ],
    ),
    (
        "Run and deploy",
        &[
            "dev", "deploy", "revert", "tail", "faults", "forecast", "migrate", "lock",
        ],
    ),
    (
        "Dependencies",
        &["add", "deps", "fetch", "update", "search", "approve"],
    ),
    (
        "Publishing",
        &["publish", "yank", "login", "logout", "org", "registry"],
    ),
    (
        "Help and tooling",
        &["doctor", "explain", "book", "upgrade-notes", "mcp", "help"],
    ),
];

/// The driver's clap command: [`Cli`]'s, with the top-level subcommands listed
/// under [`COMMAND_GROUPS`] instead of in one flat block.
pub fn command() -> clap::Command {
    use clap::CommandFactory;

    // Build first, so clap's implicit `help` subcommand is there to list.
    let mut cmd = Cli::command();
    cmd.build();
    let styles = cmd.get_styles();
    let (header, literal) = (*styles.get_header(), *styles.get_literal());
    let width = COMMAND_GROUPS
        .iter()
        .flat_map(|(_, names)| names.iter())
        .map(|name| name.len())
        .max()
        .unwrap_or(0);

    let mut listing = String::new();
    for (heading, names) in COMMAND_GROUPS {
        listing.push_str(&format!("{header}{heading}:{header:#}\n"));
        for name in *names {
            let about = cmd
                .find_subcommand(name)
                .and_then(clap::Command::get_about)
                .map(ToString::to_string)
                .unwrap_or_default();
            let pad = " ".repeat(width - name.len());
            listing.push_str(&format!("  {literal}{name}{literal:#}{pad}  {about}\n"));
        }
        listing.push('\n');
    }

    cmd.help_template(format!(
        "{{about-with-newline}}\n{{usage-heading}} {{usage}}\n\n{listing}\
         {header}Options:{header:#}\n{{options}}{{after-help}}"
    ))
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Check this machine has the tools Bynk needs.
    ///
    /// Surveys what compiling, testing, and deploying need, and prints the
    /// exact remedy for anything missing.
    ///
    /// Bare `bynk doctor` is informational: it surveys every capability and
    /// exits 0 unless the compiler itself is unusable. `--only <capability>` gates on
    /// one capability (exits non-zero if its tools are missing); `--strict`
    /// turns every warning into a failure, for CI.
    Doctor {
        /// Project directory to inspect (for project-local `node_modules/.bin`
        /// resolution). Defaults to the current directory.
        #[arg(default_value = ".")]
        input: PathBuf,
        /// Scope the check — and the exit code — to one capability.
        #[arg(long, value_enum)]
        only: Option<CapabilityArg>,
        /// Treat every warning (optional gaps, npx provisionability, minor
        /// version skew) as a failure. For an all-green CI gate.
        #[arg(long)]
        strict: bool,
        /// Output format. `human` (default) is a grouped table; `short` and
        /// `json` are the stable scriptable surface.
        #[arg(long, value_enum, default_value = "human")]
        format: FormatArg,
    },
    /// Build and serve the project locally, rebuilding on save.
    ///
    /// One step in place of the manual compile + `cd` + `wrangler dev` recipe.
    ///
    /// Compiles into a managed `.bynk/dev/` build dir and runs one `wrangler
    /// dev` per context from inside its worker dir, in local mode (Miniflare) —
    /// no namespace provisioning needed. Every context is served by default and
    /// the service bindings between them are wired (#552), so a cross-context
    /// call resolves locally; `--context` narrows to a subset. While serving,
    /// `.bynk` sources are watched (#524): saving a file rebuilds in place and
    /// the running workers hot-reload; a failing rebuild reports errors and
    /// keeps serving the last good build. Everything after `--` is forwarded to
    /// `wrangler dev` verbatim.
    ///
    /// `bynk dev inspect` reads a running session (#3581): see its help.
    #[command(args_conflicts_with_subcommands = true)]
    Dev {
        #[command(subcommand)]
        sub: Option<DevSub>,
        /// Project directory to serve from (anywhere inside the project; the
        /// root is found by walking up for `bynk.toml`). Defaults to `.`.
        #[arg(default_value = ".")]
        path: PathBuf,
        #[command(flatten)]
        lock: LockArgs,
        /// Which context to serve, repeatable. Omit to serve every context in
        /// the project with the service bindings between them wired (#552);
        /// pass one or more to narrow to a subset. Accepts the dotted name or
        /// its dasherised worker-dir form.
        #[arg(long = "context", value_name = "NAME")]
        contexts: Vec<String>,
        /// First port of the per-context allocation (context *i* gets
        /// `--base-port` + *i*, in sorted order). Defaults to wrangler's 8787.
        /// A single context left on the default keeps `-- --port N` working.
        #[arg(long, value_name = "PORT")]
        base_port: Option<u16>,
        /// Serve with the V8 inspector enabled (slice 3, ADR 0104): `wrangler dev`
        /// starts with `--inspector-port` so a JavaScript debugger can attach.
        /// Breakpoints set in `.bynk` sources resolve through the emitted source
        /// maps, composed into the worker bundle. Prints the inspector URL on start.
        #[arg(long)]
        inspect: bool,
        /// First inspector port, allocated per context exactly as `--base-port`
        /// is. Always honoured, even for one context. Without it the base is
        /// 9229 under `--inspect` or with several contexts, and a single
        /// context without `--inspect` gets a free port of its own, so
        /// sessions started together do not collide on 9229.
        #[arg(long, value_name = "PORT")]
        inspect_port: Option<u16>,
        /// Do not install the generated project's npm packages: stop, naming
        /// the install command, when one is missing. For people who provision
        /// `node_modules` themselves, and CI. Also set by `BYNK_NO_INSTALL=1`.
        #[arg(long)]
        no_install: bool,
        /// Which `bynk.deploy.lock` environment `-- --remote` reads the KV id
        /// from. `dev` never provisions, so this only selects among what
        /// `bynk deploy --env NAME` already recorded — irrelevant without
        /// `--remote`. Omit for today's single, unqualified default.
        #[arg(long, default_value = "default", value_name = "NAME")]
        env: String,
        /// A Worker outside the project, named by a `Service` instance
        /// (`@worker("NAME")`), to reach in your own locally running
        /// `wrangler dev` of it rather than in the stand-in `dev` binds by
        /// default. Repeatable.
        #[arg(long = "local-worker", value_name = "NAME")]
        local_workers: Vec<String>,
        /// Output format. `human` (default) is the readable stream on stderr.
        /// `json` adds one JSON event per line on stdout (`serving` with each
        /// context's ports, `rebuilding`, `rebuild_ok`, `rebuild_failed`,
        /// `stopped`), the stable scriptable surface for editors and CI.
        #[arg(long, value_enum, default_value = "human")]
        format: DevFormatArg,
        /// Once every served context answers an HTTP probe, write
        /// `{ "<worker>": "<url>" }` to FILE: the readiness signal for a test
        /// runner or CI script. A stale FILE is removed at start, and FILE is
        /// removed when the session stops.
        #[arg(long, value_name = "FILE")]
        ready_json: Option<PathBuf>,
        #[command(flatten)]
        stream: DevStreamArgs,
        /// Arguments after `--`, forwarded to `wrangler dev` (e.g. `-- --remote`).
        /// Ports are the driver's to allocate: use `--base-port` / `--inspect-port`.
        #[arg(last = true)]
        wrangler_args: Vec<String>,
    },
    /// Stream a deployed Worker's logs, mapped to `.bynk` sources.
    ///
    /// Runs `wrangler tail` with stack frames rewritten to `.bynk` locations,
    /// as `bynk dev` does for the local server (#2546). The project is
    /// compiled so the frames can be mapped through the emitter's source maps,
    /// but nothing is deployed or provisioned. `--format json` emits structured
    /// log and exception events. Everything after `--` is forwarded to `wrangler tail`.
    Tail {
        /// Project directory (anywhere inside the project). Defaults to `.`.
        #[arg(default_value = ".")]
        path: PathBuf,
        #[command(flatten)]
        lock: LockArgs,
        /// Human-readable text or one structured JSON event per line.
        #[arg(long, value_enum, default_value_t = TailFormatArg::Human)]
        format: TailFormatArg,
        /// Which context's Worker to tail; a comma-separated list tails several in one
        /// run (`--format json` only). Optional when the project has one context.
        /// Accepts the dotted name or its dasherised worker-dir form.
        #[arg(long = "context", value_name = "NAME", value_delimiter = ',')]
        context: Vec<String>,
        /// Tail every context's Worker in one run (`--format json` only).
        #[arg(long, conflicts_with = "context")]
        all: bool,
        /// Which `bynk deploy --env` environment's Worker to tail.
        #[arg(long, default_value = "default", value_name = "NAME")]
        env: String,
        /// Which kinds of JSON event to write (default: all). `tail_started` is always
        /// written. `--format json` only.
        #[arg(long, value_enum, value_delimiter = ',', value_name = "KINDS")]
        events: Vec<TailEventArg>,
        /// Write no free text: `log` without `text`, `exception` and a `request`'s fault
        /// without `message`. Limits what `bynk tail` writes, not what Wrangler receives.
        /// `--format json` only.
        #[arg(long)]
        omit_text: bool,
        /// Arguments after `--`, forwarded to `wrangler tail` (e.g.
        /// `-- --status error`).
        #[arg(last = true)]
        wrangler_args: Vec<String>,
    },
    /// Provision Cloudflare resources and deploy every Worker.
    ///
    /// Each context's resources are provisioned and its Worker deployed; the
    /// whole project ships in one command, in Service-Binding dependency
    /// order — Cloudflare rejects a Worker uploaded before a Worker it binds
    /// to. The generated configuration remains disposable: Cloudflare ids live
    /// in the committed `bynk.deploy.lock`.
    Deploy {
        /// Project directory to deploy from. Defaults to the current directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        #[command(flatten)]
        lock: LockArgs,
        /// Deploy this context alone, assuming the contexts it consumes are
        /// already live; a dependency that has never been deployed is reported
        /// rather than pushed into. Accepts the dotted name or its dasherised
        /// worker-dir form. Omit to deploy the whole project in order.
        #[arg(long, value_name = "NAME", conflicts_with = "worker")]
        context: Option<String>,
        /// Deploy this Worker alone, by its directory name under `workers/`: a
        /// `[deploy.workers.<key>]` group's key (the group is one Worker, so it
        /// deploys, and rolls back, as a unit), or a context's dasherised name.
        /// Like `--context`, it assumes the Workers it binds to are already live.
        #[arg(long, value_name = "NAME")]
        worker: Option<String>,
        /// Target environment. Selects the `bynk.deploy.lock` section and,
        /// for any value other than `default`, synthesises an environment-
        /// scoped Wrangler config section (KV, queues, Service Bindings all
        /// qualified) since Cloudflare does not inherit bindings into a named
        /// environment. Omit to deploy today's single, unqualified default.
        #[arg(long, default_value = "default", value_name = "NAME")]
        env: String,
        /// Print the provisioning and deploy plan without changing Cloudflare
        /// or writing `bynk.deploy.lock`.
        #[arg(long, visible_alias = "plan")]
        dry_run: bool,
        /// Do not install the generated project's npm packages: stop, naming
        /// the install command, when one is missing. For people who provision
        /// `node_modules` themselves, and CI. Also set by `BYNK_NO_INSTALL=1`.
        #[arg(long)]
        no_install: bool,
        /// Refuse a deploy to a named environment whose `env(…)` constants take
        /// a `[vars]` or default value instead of the environment's own: the
        /// staging Worker would use production's value (#3941).
        #[arg(long)]
        strict_environments: bool,
        /// Plan output format. `short` is line-oriented; `json` is for CI.
        #[arg(long, value_enum, default_value = "short")]
        format: DeployFormatArg,
        /// Skip the confirmation required before creating a namespace or
        /// publishing a Worker. Required for non-interactive automation.
        #[arg(long)]
        yes: bool,
        /// Read secret values from a dotenv-style `NAME=value` file. Supplies
        /// both names and values; never committed, never persisted. Values move
        /// to `wrangler secret put` and are dropped.
        #[arg(long, value_name = "PATH")]
        secrets_file: Option<PathBuf>,
        /// Set this named secret, taking its value from the environment (or a
        /// prompt). Repeatable. Use for a `bynk.Secrets` name, whose spelling
        /// the compiler cannot know — an actor's declared `auth` secret needs no
        /// flag. The environment is never scanned for names.
        #[arg(long = "secret", value_name = "NAME")]
        secrets: Vec<String>,
        /// Overwrite a secret that is already set. The default sets only the
        /// missing ones, so a re-deploy does not cut a fresh Cloudflare secret
        /// version for every secret every time.
        #[arg(long)]
        force: bool,
        /// Re-key every edge key on this context at once, with no grace window.
        /// A rotation (`--force`, or a Worker redeployed after it was deleted)
        /// keeps the key it replaces verifying on the consumer for 15 days, so
        /// messages already in a queue are not lost; use this instead when the
        /// old key leaked, so it stops verifying immediately. Repeatable. Needs
        /// both Workers of each edge in the run.
        #[arg(long = "revoke-previous-edge-key", value_name = "CONTEXT")]
        revoke_previous_edge_key: Vec<String>,
        /// Delete every reported orphan — a KV namespace or queue the ledger
        /// remembers that the current build no longer declares. Never
        /// deletes a Worker. Prompts separately from the creation
        /// confirmation unless --yes is also given; omit to report only.
        #[arg(long)]
        prune: bool,
        /// With `--prune`, delete an orphaned queue (with `--force`, an event
        /// queue) even when it may hold messages (#4680). Cloudflare deletes a
        /// queue's messages without warning, so a queue with a backlog in the
        /// last 30 minutes, or one whose backlog cannot be read, is otherwise
        /// kept and the run fails.
        #[arg(long, requires = "prune")]
        prune_backlog: bool,
        /// Confirm deleting this agent class's stored data, named as the plan
        /// prints it (`<context>.<Class>`). Repeatable. A `removed agent`
        /// declaration deletes data irreversibly, so `--yes` never stands in
        /// for this.
        #[arg(long = "confirm-delete", value_name = "CONTEXT.CLASS")]
        confirm_delete: Vec<String>,
        /// Confirm changing this agent class's `@jurisdiction`, named as the plan
        /// prints it (`<context>.<Class>`). Repeatable. A Durable Object id minted
        /// under another jurisdiction is a different id for the same name, so a
        /// change orphans every existing instance irreversibly, and `--yes` never
        /// stands in for this.
        #[arg(long = "confirm-jurisdiction", value_name = "CONTEXT.CLASS")]
        confirm_jurisdiction: Vec<String>,
        /// Let this context start with fresh agent state on another Worker script
        /// than the one it was last deployed to (into or out of a
        /// `[deploy.workers.<key>]` group, or after a group is renamed or re-keyed).
        /// An agent's state belongs to its script, so without this such a move is
        /// refused (`bynk.deploy.agent_move_refused`); with it the old state stays
        /// in the old script, which the plan then reports as holding data.
        /// Repeatable; each context is named, never a blanket.
        #[arg(long = "accept-fresh-agent", value_name = "CONTEXT")]
        accept_fresh_agent: Vec<String>,
        /// Move this context's agent state to the Worker script it is now planned
        /// onto, with its data (#3565): the deploy pushes the receiving Worker, the
        /// callers and the source in phases, so the agents keep their state, with a
        /// window of roughly 2–8 seconds, including the time the new version takes to reach every location, in which calls to the context fail. Repeatable;
        /// each context is named, never a blanket. A move stopped part-way resumes on
        /// the next `bynk deploy`, without the flag.
        #[arg(long = "move-agent", value_name = "CONTEXT")]
        move_agent: Vec<String>,
        /// Cancel the agent move under way that moves this context, with every other
        /// context of its set (#3565): each receiving Worker is pushed without its
        /// pending transfers, still forwarding to the old script, and the move's record
        /// is closed. Refused once a commit may have landed: from then on the only way is
        /// forward, with a plain `bynk deploy`.
        #[arg(
            long = "cancel-move",
            value_name = "CONTEXT",
            conflicts_with = "move_agent"
        )]
        cancel_move: Option<String>,
        /// Start a gradual deployment (#3789): upload the new build as a candidate version and
        /// route this share of traffic to it, the rest staying on the version now live. A whole
        /// number from 1 to 99 (`--promote` is 100, `bynk revert` is 0). The same build with
        /// another number adjusts the split. Refuses, before anything is uploaded, what is not
        /// known to be safe under two concurrent versions (`bynk.split.*`).
        #[arg(
            long,
            value_name = "N",
            value_parser = percentage_of_a_split,
            conflicts_with_all = SPLIT_CANNOT_CARRY,
            conflicts_with = "promote"
        )]
        percentage: Option<u8>,
        /// Make the open candidate the Worker's only version at 100%, with no build, provisioning
        /// or migration, after the checks run again with the stable leaving.
        #[arg(long, conflicts_with_all = SPLIT_CANNOT_CARRY)]
        promote: bool,
        /// With `--percentage`: assert that this D1 binding's pending migrations are additive for
        /// the version now live, so the candidate may apply them. Repeatable; each binding is
        /// named, never a blanket (as `bynk revert --accept-schema-ahead`).
        #[arg(
            long = "accept-schema-ahead",
            value_name = "BINDING",
            requires = "percentage",
            // clap ignores a requirement that conflicts with another flag, so say it.
            conflicts_with = "promote"
        )]
        accept_schema_ahead: Vec<String>,
        /// With `--context`: deploy a callee ahead of live callers still on an
        /// older contract, when every such change is compatible for them. The
        /// older contracts are recorded in `bynk.contracts.lock` (commit it),
        /// and the callee answers them until the callers are redeployed. A
        /// breaking change, and a caller ahead of its live callee, are
        /// refused as before.
        #[arg(long, requires = "context")]
        accept_compatible_skew: bool,
        /// Arguments after `--`, forwarded to `wrangler deploy` verbatim.
        #[arg(last = true)]
        wrangler_args: Vec<String>,
    },
    /// Scaffold a new project.
    ///
    /// The project is a complete, runnable single-context HTTP service you can
    /// serve immediately with `bynk dev`.
    ///
    /// Writes a `bynk.toml`, a `.gitignore`, and `src/<name>.bynk` into a new
    /// directory. Pure offline file-writing — it shells nothing and needs no
    /// toolchain, so you can run it before Node or `wrangler` are
    /// installed. The project name defaults to the target directory's final
    /// component; `--name` overrides it and must be a legal Bynk identifier.
    New {
        /// Directory to create for the new project (e.g. `hello` or `./hello`).
        path: PathBuf,
        /// Project name / context identifier. Defaults to PATH's final
        /// component; must be a legal Bynk identifier (a letter followed by
        /// letters, digits, or underscores).
        #[arg(long)]
        name: Option<String>,
    },
    /// Type-check a file or project.
    ///
    /// Writes no compiled output.
    ///
    /// Runs the compiler pipeline in-process. A project with dependencies is
    /// resolved first, so the first check creates `bynk.lock` (and says so on
    /// stderr) and a later one writes it again only when the dependency
    /// graph changed, and a git dependency missing from the store is fetched
    /// into it; pass `--locked` to fail instead of writing the lock, or
    /// `--offline` to fail instead of fetching.
    Check {
        /// Input `.bynk` file or project root. Defaults to the current directory.
        #[arg(default_value = ".")]
        input: PathBuf,
        /// Diagnostic output format. `rich` (default) is the ariadne
        /// source-context rendering; `short` emits one terse
        /// `path:line:col: severity[category]: message` line per diagnostic,
        /// for tooling (the VS Code problem-matcher, CI, scripts).
        /// In both, `path` is the file as you'd type it from the working
        /// directory (the input you passed, joined with the file's place in
        /// it), the same path `fmt` reports. `json` writes one versioned JSON
        /// document to stdout, and `ndjson` one diagnostic per line plus a
        /// summary line; both carry each diagnostic's code, severity, range
        /// (UTF-16 columns and a byte offset), labels, notes and fixes, hints
        /// included. The exit status is the same in every format.
        #[arg(long, value_enum, default_value = "rich")]
        format: CheckFormatArg,
        /// Apply the machine-applicable fix suggestions to the sources, in
        /// place, before checking (#2642): the same fixes the editor's
        /// "fix all" applies, repeated until none remain. Writes only files
        /// that change, does not format, and writes nothing if applying the
        /// fixes would introduce an error that needs a human; a warning a fix
        /// reveals never stops it. What remains is reported as usual. `--fix=<code>[,<code>…]` takes only the fixes of
        /// the named diagnostic codes (a hint's too, when named): for a single
        /// migration, such as an upgrade note's one change. An unknown code is
        /// an error that names the nearest real one (#3537).
        #[arg(
            long,
            value_name = "CODE",
            num_args = 0..,
            require_equals = true,
            value_delimiter = ','
        )]
        fix: Option<Vec<String>>,
        /// After a passing check, generate the Workers TypeScript into a
        /// temporary directory and type-check it with `tsc` (#3068). A failure
        /// is reported as `bynk.codegen.tsc_failed` at the Bynk source the
        /// failing line came from: it is a compiler bug. Needs `tsc` (with
        /// Node.js); slower than a plain check, so off by default. Project
        /// directories only.
        #[arg(long)]
        emit: bool,
        /// Run over each project directly inside a directory that has no
        /// `bynk.toml` of its own (#3274): as at a `[workspace]` root, one
        /// report per project under a `── path ──` header, every project run,
        /// and a non-zero exit if any fails. A subdirectory without a
        /// `bynk.toml` is not a project and is skipped. At a workspace root
        /// it changes nothing; at a project, or inside one, it is an error.
        #[arg(long)]
        each: bool,
        /// The environment whose `[env.<name>.vars]` values `env(…)` constants
        /// take (#3941): its own table, then `[vars]`, then each constant's
        /// default. Omit it for `default`.
        #[arg(long, default_value = "default", value_name = "NAME")]
        env: String,
        #[command(flatten)]
        listing: ListingArgs,
        #[command(flatten)]
        lock: LockArgs,
    },
    /// Build a project from its `[build]` settings.
    ///
    /// Needs no flags: `out`, `target`, `platform` and `emit` come from the
    /// `[build]` table, else the defaults (`out`, `bundle`, `cloudflare`,
    /// `ts`), and a flag overrides its key. `build` infers from the project;
    /// `bynk compile` is told, and never reads `[build]`.
    Build {
        /// Project directory. Defaults to the current directory.
        #[arg(default_value = ".")]
        input: PathBuf,
        /// Output directory. Overrides `[build] out`.
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Build target. Overrides `[build] target`.
        #[arg(long, value_enum)]
        target: Option<bynk_driver::CliTarget>,
        /// Deploy platform. Overrides `[build] platform`.
        #[arg(long, value_enum)]
        platform: Option<bynk_driver::CliPlatform>,
        /// Artefact language. Overrides `[build] emit`.
        #[arg(long, value_enum)]
        emit: Option<bynk_driver::EmitFormat>,
        /// Build profile: `release` (the default, no contract checks) or `dev`
        /// (contract checks on). `[profile.<name>]` overrides its defaults.
        #[arg(long, value_enum)]
        profile: Option<bynk_driver::CliProfile>,
        /// Print a JSON document containing each Worker bundle's size.
        #[arg(long, value_enum)]
        format: Option<DeployFormatArg>,
        /// The environment whose `[env.<name>.vars]` values `env(…)` constants
        /// take (#3941): its own table, then `[vars]`, then each constant's
        /// default. Omit it for `default`.
        #[arg(long, default_value = "default", value_name = "NAME")]
        env: String,
        #[command(flatten)]
        lock: LockArgs,
    },
    /// Compile a project to TypeScript, settings as flags.
    ///
    /// Use `bynk build` for a project that takes its settings from `bynk.toml`.
    /// Runs in-process (#2471, #2998).
    ///
    /// The compiler is linked in. With `--sources-stdin` it compiles unsaved editor buffers:
    /// a JSON object `{ "<absolute path>": "<text>" }`
    /// on stdin wins over the files on disk, and `bynk.schema.lock` is neither
    /// read nor written. What "Bynk: Show Compiled Output" runs.
    Compile {
        /// Project directory, or one `.bynk` file. Defaults to the current
        /// directory.
        #[arg(default_value = ".")]
        input: PathBuf,
        /// Output root directory (the output file, for a single-file input).
        #[arg(short, long)]
        output: PathBuf,
        /// Build target. `bundle` (default) produces a single deployment
        /// unit; `workers` produces one Cloudflare Worker per context with
        /// Service Binding plumbing.
        #[arg(long, value_enum, default_value = "bundle")]
        target: bynk_driver::CliTarget,
        /// Deploy platform selecting the `bynk` surface binding: `cloudflare`
        /// (default), `node`, or `browser` (`bundle` topology only).
        #[arg(long, value_enum, default_value = "cloudflare")]
        platform: bynk_driver::CliPlatform,
        /// Artefact language. `ts` (default) writes typed TypeScript; `js`
        /// writes the same modules with types stripped, runnable with no `tsc`
        /// in the loop.
        #[arg(long, value_enum, default_value = "ts")]
        emit: bynk_driver::EmitFormat,
        /// Compile the unsaved buffers given as JSON on stdin (see above).
        #[arg(long)]
        sources_stdin: bool,
        /// The environment whose `[env.<name>.vars]` values `env(…)` constants
        /// take (#3941): its own table, then `[vars]`, then each constant's
        /// default. Omit it for `default`.
        #[arg(long, default_value = "default", value_name = "NAME")]
        env: String,
        #[command(flatten)]
        lock: LockArgs,
    },
    /// Write a typed TypeScript client for the HTTP services.
    ///
    /// One module a front end (SvelteKit, Next.js, anything that can `fetch`)
    /// imports (#3508): one function per `from http` route, the boundary types as
    /// TypeScript types, and the same refinement checks the server runs, on the
    /// way out and on the way in. Each call returns a union of the route's own
    /// responses keyed by `status`, or a `CallFailure`; nothing is thrown for an
    /// HTTP status. An optional value is `T | null`.
    ///
    /// The module carries a small browser-safe runtime, so it needs nothing
    /// installed. Pass it your own `fetch`, a `baseUrl` and `headers`:
    /// `createClient({ baseUrl, fetch, headers })`. Writes to stdout unless
    /// `--out` is given. The project must check clean. Experimental: member names
    /// may change in a minor version until it is stabilised.
    ///
    /// Routes the client cannot represent yet (raw bodies, raw and streamed
    /// responses) are named on stderr and left out. `bynk openapi` is the language-neutral contract and stays.
    Client {
        /// Project directory (or any path inside it). Defaults to the current
        /// directory.
        #[arg(default_value = ".")]
        input: PathBuf,
        /// Write the client to PATH instead of stdout: a `.ts` file, or with
        /// `--layout dir` a directory. Defaults to `[build.client]` `out` in
        /// bynk.toml.
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Generate only this `from http` service (`Name` or `unit.Name`); may be
        /// given more than once. Defaults to `[build.client]` `service`, else every
        /// one.
        #[arg(long)]
        service: Vec<String>,
        /// `file` (default) writes one module; `dir` writes `index.ts`,
        /// `types.ts`, `codecs.ts` and `runtime.ts` into `--out`. Defaults to
        /// `[build.client]` `layout`.
        #[arg(long, value_enum)]
        layout: Option<ClientLayoutArg>,
        /// Write nothing: compare the client at `--out` with the one the project
        /// generates, and exit non-zero, naming where they differ, when it is
        /// stale or missing. The CI drift gate.
        #[arg(long)]
        check: bool,
        #[command(flatten)]
        lock: LockArgs,
    },
    /// Write an OpenAPI document for the project's HTTP services.
    ///
    /// An OpenAPI 3.1 document for every `from http` service (#856): paths
    /// and methods from the routes, parameters and request bodies from the
    /// handler params, and responses keyed by the exact status codes
    /// the handlers can return — the 2xx body and each error variant a handler
    /// constructs, plus the `400` the boundary itself answers.
    ///
    /// Schemas come from the same boundary-shape derivation the emitted codecs
    /// use, so a refinement (`String where NonEmpty`) becomes the JSON Schema
    /// constraint it re-validates (`minLength: 1`) and the spec cannot drift
    /// from the handlers. Writes to stdout unless `--out` is given, so it
    /// composes in CI. The project must check clean.
    Openapi {
        /// Project directory (or any path inside it). Defaults to the current
        /// directory.
        #[arg(default_value = ".")]
        input: PathBuf,
        /// Document only this `from http` service (`Name` or `unit.Name`).
        /// Defaults to every one.
        #[arg(long)]
        service: Option<String>,
        /// Write the document to FILE instead of stdout.
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Output format. Defaults to `yaml` when `--out` ends in `.yaml` or
        /// `.yml`, otherwise `json`.
        #[arg(long, value_enum)]
        format: Option<OpenapiFormatArg>,
        #[command(flatten)]
        lock: LockArgs,
    },
    Faults(crate::faults::FaultsArgs),
    Forecast(crate::forecast::ForecastArgs),
    /// Mint a credential for the project's own Bearer actor.
    ///
    /// For calling a `Bearer`-guarded route by hand — `curl` under `bynk dev`,
    /// or a smoke test against a deployment. Prints the token alone on stdout,
    /// so `$(bynk token Reader --sub me)` works.
    ///
    /// This is not `bynk org token mint`, which mints a registry **publish**
    /// token for `bynk publish`. `bynk token` signs an HS256 JWT for an `actor`
    /// *this project* declares, exactly as that actor's emitted seam verifies it.
    ///
    /// The secret is read from the environment under the name the actor declares
    /// (`auth = Bearer(secret = "API_TOKEN_SECRET")` → `$API_TOKEN_SECRET`),
    /// never from an argument, and is never printed. `--sub` is checked against
    /// the actor's identity type, refinements included, before signing. Only
    /// `Bearer` actors are supported: a `Signature` actor signs a request body,
    /// and an `Oidc` actor's tokens come from the identity provider. With no
    /// actor, lists the project's Bearer actors and the secret each reads.
    ///
    /// A refinement actor (`actor Moderator = Reader where claims.getBool("mod") == Some(true)`)
    /// signs with its base's secret and carries the claims its predicate needs,
    /// as the `system` test harness does for `by Moderator("x")`. A predicate
    /// that no claims satisfy is refused. `--claim name[=value]` (repeatable)
    /// adds claims to any actor's token, and replaces a claim the predicate
    /// would have set, so the seam's `403` can be tested.
    ///
    /// The default lifetime is 1 hour; `--lifetime` (up to 365d) sets another.
    /// `--expired` and `--not-before` mint tokens the seam must refuse, for
    /// testing the refusals.
    Token {
        /// The actor to mint for (`Name` or `unit.Name`). Omit to list the
        /// project's Bearer actors.
        actor: Option<String>,
        /// The identity the token names — its `sub` claim.
        #[arg(long)]
        sub: Option<String>,
        /// How long the token is valid, like `15m`, `1h` or `30d` (default
        /// `1h`, at most `365d`). Counted from `--not-before` when that is set.
        #[arg(long, conflicts_with = "expired")]
        lifetime: Option<String>,
        /// Mint a token that expired an hour ago, to test that the seam
        /// refuses it.
        #[arg(long)]
        expired: bool,
        /// Start the token's validity this long from now, like `10m`, to test
        /// that the seam refuses a token not yet valid.
        #[arg(long, conflicts_with = "expired")]
        not_before: Option<String>,
        /// Add a claim to the token: `name` signs `true`, `name=value` signs
        /// the string. Repeatable. Not `sub`, `iat`, `exp`, `nbf`, `iss` or
        /// `aud`, which `bynk token` signs itself.
        #[arg(long = "claim", value_name = "NAME[=VALUE]")]
        claims: Vec<String>,
        /// Project directory (or any path inside it). Defaults to the current
        /// directory.
        #[arg(long, default_value = ".")]
        input: PathBuf,
        #[command(flatten)]
        lock: LockArgs,
    },
    /// Format `.bynk` source files.
    ///
    /// Formats in place. Passing `-` reads from stdin and writes to stdout.
    ///
    /// Runs the formatter in-process.
    ///
    /// `--indent`, `--indent-width`, `--max-line-width` and
    /// `--no-trailing-comma` override the canonical style for this run; with
    /// none of them the output is the canonical formatting.
    Fmt {
        #[command(flatten)]
        args: bynk_driver::FmtArgs,
    },
    /// Run the project's tests.
    ///
    /// Discovers and runs test declarations.
    ///
    /// Runs in-process. Requires `tsc` (with Node.js) or `tsx` on PATH.
    Test {
        #[command(flatten)]
        args: Box<bynk_driver::test_runner::TestArgs>,
        #[command(flatten)]
        lock: LockArgs,
    },
    /// Evaluate a snippet in a unit's scope; print its value.
    ///
    /// Compiles and runs the snippet as a synthetic test case in a suite for
    /// `--unit`, under the test runtime, and prints
    /// `{"value": <wire shape>, "type": "…", "diagnostics": […]}` (#3585). The
    /// snippet is `--expr`, or stdin; its last expression is the value. Leading
    /// `consumes` and `stub` lines belong to the suite, so a snippet that uses
    /// another unit `consumes` it, as a suite does. A capability the snippet
    /// calls needs a `stub`; nothing reaches the network. Each evaluation is
    /// independent: send earlier cells' `let`s again ahead of the snippet.
    ///
    /// The project's own suites are left out of the build, so a suite that does
    /// not compile cannot block an evaluation. `--suite <UNIT>` builds `--unit`'s
    /// own suite in and puts the snippet inside it, so the suite's `stub`s
    /// and `fn`s apply; its errors are then reported.
    ///
    /// Runs in-process, with the build and runner of `bynk test`; requires
    /// `tsc` (with Node.js) or `tsx` on PATH. The exit status is zero only when
    /// there is a value.
    Eval {
        #[command(flatten)]
        args: EvalCommand,
        #[command(flatten)]
        lock: LockArgs,
    },
    /// Fetch dependencies and write `bynk.lock`.
    ///
    /// Resolves the project's dependencies, fetches the git ones missing from
    /// the store, and writes `bynk.lock` (#2240). `check`, `test`, `dev` and
    /// `deploy` do this first anyway; `fetch` does only this — warm the store
    /// before an `--offline` CI step, or after editing `[dependencies]`.
    Fetch {
        /// Project (or workspace) directory. Defaults to `.`.
        #[arg(default_value = ".")]
        path: PathBuf,
        #[command(flatten)]
        lock: LockArgs,
        /// Output format. `json` prints one document on stdout (#2472).
        #[arg(long, value_enum, default_value_t)]
        format: DeployFormatArg,
    },
    /// Move git dependencies to their latest revisions.
    ///
    /// Re-resolves git dependencies' revisions — a branch that moved upstream
    /// — and rewrites `bynk.lock` (#2240). Name aliases or packages to update only
    /// those; with none, every git dependency is re-resolved.
    Update {
        /// The aliases or `org/package` names to update. All when omitted.
        #[arg(value_name = "DEPENDENCY")]
        names: Vec<String>,
        /// Project (or workspace) directory.
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Make a Worker's previous deployment live again.
    ///
    /// Needs no rebuild. Drives Cloudflare's version rollback after checking what makes it
    /// unsafe: D1 migrations the live version applied, agent state stamped
    /// with a newer schema version, contract skew against the other live
    /// Workers, a replaced resource id, a secret change. Every unknown is a
    /// refusal, and a refusal changes nothing. Reads Cloudflare even with
    /// `--dry-run`, so it needs `CLOUDFLARE_API_TOKEN` (with D1 read access)
    /// and `CLOUDFLARE_ACCOUNT_ID`. Only versions deployed by a `bynk` that
    /// records deploy facts can be reverted; for any other, redeploy the tag.
    Revert {
        /// Project directory. Defaults to the current directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Revert this context alone (dotted name or Worker directory).
        /// Default: every Worker the ledger records for the environment, or,
        /// when a gradual deployment is open, only the Workers that have one
        /// (`--all` reverts the rest too).
        #[arg(long, value_name = "NAME", conflicts_with = "worker")]
        context: Option<String>,
        /// Revert this Worker alone, by its directory name: a
        /// `[deploy.workers.<key>]` group's key, or a context's dashed name. A
        /// group is one script, so every member goes back together.
        #[arg(long, value_name = "NAME")]
        worker: Option<String>,
        /// Revert every Worker the ledger records for the environment, even
        /// when a gradual deployment is open: a split one goes back to its
        /// stable, the others to their previous deployment.
        #[arg(long, conflicts_with_all = ["context", "worker", "to"])]
        all: bool,
        /// The environment to revert.
        #[arg(long, default_value = "default", value_name = "NAME")]
        env: String,
        /// Go back to this Cloudflare Worker version id instead of the
        /// deployment before the live release. Needs `--context`, since
        /// a version id belongs to one Worker. The same checks apply.
        #[arg(long, value_name = "VERSION")]
        to: Option<String>,
        /// Print each check's verdict and stop. Still reads Cloudflare.
        #[arg(long, visible_alias = "plan")]
        dry_run: bool,
        /// Plan output format. `short` is line-oriented; `json` is for CI.
        #[arg(long, value_enum, default_value = "short")]
        format: DeployFormatArg,
        /// Skip the confirmation. Required for non-interactive runs. Never
        /// overrides a refusal.
        #[arg(long)]
        yes: bool,
        /// Assert that the D1 migrations applied after the target was built
        /// are additive, for this binding (`D1_ORDERS`). Repeatable.
        #[arg(long = "accept-schema-ahead", value_name = "BINDING")]
        accept_schema_ahead: Vec<String>,
        /// Accept secret changes between the target and now (a `bynk migrate
        /// sweep` makes two).
        #[arg(long)]
        accept_secret_changes: bool,
    },
    /// Inspect and migrate agents' stored state.
    ///
    /// `status` reports where each agent class's stored state stands; `sweep`
    /// migrates every stored instance so old `migrate` steps can retire.
    Migrate {
        #[command(subcommand)]
        command: MigrateCommand,
    },
    /// Maintain the lock files by hand.
    ///
    /// `bynk.schema.lock` and `bynk.deploy.lock` are both kept by bynk; these commands are the
    /// deliberate edits a person makes to them. `accept-order` records a `derives Ord` type's new field or variant order
    /// after a reorder that `bynk.types.ord_order_changed` refused; `accept-analytics`
    /// records an `Analytics` instance's new column mapping after a change that
    /// `bynk.analytics.mapping_changed` refused; `forget-split` removes a Worker's
    /// recorded gradual deployment from `bynk.deploy.lock` where `bynk revert`
    /// found it disagreeing with the account.
    Lock {
        #[command(subcommand)]
        command: LockCommand,
    },
    /// Add a registry dependency to `bynk.toml`.
    ///
    /// Adds (#2274) the highest release its registry offers (or a version
    /// matching `@<range>`), written as `<alias> = { package = "…", version = "^…" }`,
    /// then resolved and locked.
    Add {
        /// `org/package`, optionally `@<range>` (`acme/money@^1.4`).
        #[arg(value_name = "PACKAGE")]
        package: String,
        /// The alias to reach it by; defaults to the package segment.
        #[arg(long = "as", value_name = "ALIAS")]
        alias: Option<String>,
        /// Project directory.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Output format. `json` prints the entry written on stdout (#2472).
        #[arg(long, value_enum, default_value_t)]
        format: DeployFormatArg,
    },
    /// Look up a package's versions on its registry.
    ///
    /// Asks the registry its organisation routes to (#2472) for every version
    /// its index lists, with the newest usable one. An exact `org/package`
    /// lookup — a registry's index has no free-text search.
    Search {
        /// `org/package`.
        #[arg(value_name = "PACKAGE")]
        package: String,
        /// The project whose `[registries]` route the organisation.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Output format. `json` is for scripts and editors.
        #[arg(long, value_enum, default_value_t)]
        format: DeployFormatArg,
    },
    /// List dependencies and their locked versions.
    ///
    /// What `bynk.lock` resolved each of the project's dependencies to (#2472).
    /// Offline.
    Deps {
        /// Project directory.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Output format. `json` is for scripts and editors.
        #[arg(long, value_enum, default_value_t)]
        format: DeployFormatArg,
    },
    /// Publish this package to its registry.
    ///
    /// Publishes to the registry its organisation routes to (#2287): check it,
    /// pack it, upload it through the registry's publish API, and verify the
    /// signed line the registry returns.
    Publish {
        /// The package directory.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Check and pack, and report what would be published, without
        /// uploading.
        #[arg(long)]
        dry_run: bool,
        /// Refuse, before uploading anything, unless the package packs to
        /// exactly this checksum (the one a `--dry-run` reported).
        #[arg(long, value_name = "CHECKSUM")]
        expect_checksum: Option<String>,
        /// Output format. `json` prints the package, version, registry and
        /// file list on stdout (#2472).
        #[arg(long, value_enum, default_value_t)]
        format: DeployFormatArg,
    },
    /// Yank a published version.
    ///
    /// Yanks through the registry's publish API (#2287): the version is kept
    /// for locked builds, but never newly chosen.
    Yank {
        /// `org/package`.
        package: String,
        /// The version.
        version: String,
        /// Clear the yank instead.
        #[arg(long)]
        undo: bool,
        /// The project whose `[registries]` route the organisation.
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Sign in to a registry.
    ///
    /// Signs in to a registry's accounts (#2378) through GitHub's device flow,
    /// and keeps the account token in the credentials file.
    Login {
        #[command(flatten)]
        target: AccountTarget,
    },
    /// Sign out of a registry.
    ///
    /// Signs out of a registry's accounts (#2378), here and on the server.
    Logout {
        #[command(flatten)]
        target: AccountTarget,
    },
    /// Manage a registry organisation, its members and tokens.
    ///
    /// For a registry with accounts (#2378): claim and block an organisation,
    /// add and remove members, mint and revoke publish tokens.
    Org {
        #[command(subcommand)]
        command: OrgCommand,
    },
    /// Approve the npm packages that dependencies bring in.
    ///
    /// Reviews and approves the npm packages that git and registry
    /// dependencies' adapters bring into the build (#2296), recording each
    /// approval in `bynk.lock`. With no package, asks about each pending one.
    Approve {
        /// Approve this npm package's pending requirements.
        #[arg(conflicts_with_all = ["all", "list"])]
        package: Option<String>,
        /// Approve every pending requirement without asking.
        #[arg(long, conflicts_with = "list")]
        all: bool,
        /// List pending and approved requirements; change nothing.
        #[arg(long)]
        list: bool,
        /// With `--list`: `short` (default) is one line per requirement;
        /// `json` is one document for tooling (the editor's review).
        #[arg(long, value_enum, default_value = "short", requires = "list")]
        format: DeployFormatArg,
        /// Project (or workspace) directory.
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Build and maintain a static package registry.
    ///
    /// The registry lives in a directory (#2274), served by any static host
    /// or read as a `file://` index.
    Registry {
        #[command(subcommand)]
        command: RegistryCommand,
    },
    /// Explain a diagnostic code.
    ///
    /// Prints the longer-form "what the rule is, why it exists, and how to fix
    /// it" behind a `bynk.*` error code (#853).
    ///
    /// Prints a curated blurb, a minimal before/after example, and a link to
    /// the relevant Book concept page. The blurb is offline-complete, so the
    /// substance is available without network. Codes without a curated
    /// explanation report that gracefully; an unrecognised code exits non-zero.
    /// The same explanations back the editor's clickable diagnostic-code links.
    Explain {
        /// The diagnostic code to explain, e.g. `bynk.resolve.unknown_type`.
        #[arg(value_name = "CODE")]
        code: String,
    },
    /// Serve toolchain answers to an AI agent over MCP.
    ///
    /// Read-only answers over the Model Context Protocol (#2466), on
    /// stdin/stdout.
    ///
    /// Eight tools: diagnostics, a symbol's type and definition, a unit's
    /// documentation, the project's architecture, a handler's wire contract,
    /// a diagnostic explanation, a project check, and a search of the Book. Each answers in compact
    /// Markdown with `path:line:column` locations relative to PATH. Nothing is
    /// written, and `file` arguments cannot leave PATH. Point an MCP client at
    /// `bynk mcp` (see the tooling docs for per-client set-up).
    Mcp {
        /// The workspace the tools may read. Defaults to the current directory.
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Print the Upgrading entries since a version.
    ///
    /// The breaking-change entries of the Upgrading page that fall after `--from` and up to
    /// the `bynk` you run, oldest first (the order to apply them), taken from the copy
    /// embedded in this build (#5367). Versions are ordered by semver, so pre-releases such as
    /// `1.0.0-rc.1` sort before `1.0.0`. A version that is malformed, newer than this
    /// toolchain, or not a release is an error.
    UpgradeNotes {
        /// The version you are upgrading from, with or without the leading `v`.
        #[arg(long, value_name = "VERSION")]
        from: String,
    },
    /// Print or search the Bynk Book.
    ///
    /// The whole Book, every page in reading order (the guides, the Reference
    /// and Bynk by Example), is embedded in this build (#2463), so it matches the
    /// `bynk` you run and works offline. With no arguments it prints the Book,
    /// its first line naming the toolchain version. With `--search <QUERY>` it
    /// prints the best-matching sections instead, each with its page link.
    /// Recipes rank a little higher and the specification and diagnostic index a
    /// little lower; release notes are left out unless you pass `--releases`.
    ///
    /// `--detail titles` prints one line per match (up to ten): the heading, its
    /// section id and its first sentence. `--section <ID>` prints that section and
    /// the headings under it, by an id such as `reference/agents#erase`
    /// (the page path, then the heading's anchor); an unknown id is an error.
    /// Used by the editor's `bynk_search_book` language-model tool; a build made
    /// without the bundle says so and exits non-zero.
    ///
    /// Bare words are a search: `bynk book Clock` is `bynk book --search Clock`, and
    /// `bynk book Log since` searches `Log since`. They cannot be combined with
    /// `--search` or `--section`.
    #[command(group(clap::ArgGroup::new("lookup").args(["topic", "search", "section"])))]
    #[command(group(clap::ArgGroup::new("searching").args(["topic", "search"])))]
    Book {
        /// Search the Book for these words, as `--search` does (`bynk book Clock`).
        #[arg(value_name = "WORDS")]
        topic: Vec<String>,
        /// Print the sections of the Book that best match these words.
        #[arg(long, value_name = "QUERY")]
        search: Option<String>,
        /// Print one section, with the headings under it, by the id a titles
        /// search prints (for example `reference/agents#erase`).
        #[arg(long, value_name = "ID")]
        section: Option<String>,
        /// With a search: `full` (an excerpt per section, the default) or
        /// `titles` (one line each: heading, section id in backticks, first sentence).
        #[arg(
            long,
            value_name = "DETAIL",
            default_value = "full",
            requires = "searching",
            conflicts_with = "section"
        )]
        detail: BookDetail,
        /// With a search: also search release notes, which are left out by default.
        #[arg(long, requires = "searching", conflicts_with = "section")]
        releases: bool,
        /// With a search or `--section`: `text` (Markdown, the default) or `json`.
        #[arg(
            long,
            value_name = "FORMAT",
            default_value = "text",
            requires = "lookup"
        )]
        format: BookFormat,
    },
}

/// `bynk lock`'s subcommands (#3956).
#[derive(Subcommand, Debug)]
pub enum LockCommand {
    /// Accept the new order of a `derives Ord` type: rewrite its entry under
    /// `[orders]` in `bynk.schema.lock` to the order now declared.
    ///
    /// A reorder changes how every value of the type sorts, so a build refuses
    /// it (`bynk.types.ord_order_changed`) until it is accepted. This is the
    /// deliberate step, and the rewritten lock belongs in the same commit as the
    /// reorder. Name the type, qualified (`shop.tasks.Priority`) or not when it
    /// is the only one so called, or pass `--all` to accept every changed type
    /// (it lists what it accepts).
    AcceptOrder {
        /// The type to accept. Omit with `--all`.
        #[arg(
            value_name = "TYPE",
            required_unless_present = "all",
            conflicts_with = "all"
        )]
        type_name: Option<String>,
        /// Accept every `derives Ord` type whose order differs from the lock.
        #[arg(long)]
        all: bool,
        /// Project directory. Defaults to the current directory.
        #[arg(long, value_name = "PATH", default_value = ".")]
        path: PathBuf,
    },
    /// Accept the new column mapping of an `Analytics` instance: rewrite its entry under
    /// `[analytics]` in `bynk.schema.lock` to the mapping its `writeValue` now writes (#4105).
    ///
    /// Points already written keep their old column positions, so a build refuses a reorder,
    /// a retyped field or a removed field of the written record
    /// (`bynk.analytics.mapping_changed`) until it is accepted. This is the deliberate step, and the
    /// rewritten lock belongs in the same commit as the change. Name the instance, qualified
    /// (`shop.cart.Signups`) or not when it is the only one so called, or pass `--all` to accept
    /// every changed instance (it lists what it accepts).
    AcceptAnalytics {
        /// The instance to accept. Omit with `--all`.
        #[arg(
            value_name = "INSTANCE",
            required_unless_present = "all",
            conflicts_with = "all"
        )]
        instance: Option<String>,
        /// Accept every instance whose mapping differs from the lock.
        #[arg(long)]
        all: bool,
        /// Project directory. Defaults to the current directory.
        #[arg(long, value_name = "PATH", default_value = ".")]
        path: PathBuf,
    },
    /// Forget a Worker's recorded gradual deployment.
    ///
    /// Removes its `splits` entry from `bynk.deploy.lock` (#5210).
    ///
    /// `bynk revert` on a split Worker refuses when the ledger and the account disagree
    /// about the split: the account is split between other versions than the ledger
    /// records, or the history shows another stable than the ledger names. This is the
    /// remedy for those two: it removes the Worker's record, so that the next
    /// `bynk revert` reads the split from the account's history. It reads the Worker's
    /// deployments from Cloudflare and shows what the ledger says, what the account
    /// shows, the stable the history gives and what a revert would then do; it never
    /// writes to Cloudflare. It also clears a record the account has moved past (a split
    /// promoted or put back outside bynk), which an ordinary `bynk revert` would clear
    /// only by rolling the code back. It refuses when the ledger agrees with the account
    /// (a revert or `bynk deploy --promote` handles that), when a move is under way, and
    /// when the history cannot place the stable (put the stable back with
    /// `wrangler versions deploy`).
    ForgetSplit {
        /// Forget this context's Worker (dotted name). A Worker that holds several
        /// contexts is named with `--worker`.
        #[arg(long, value_name = "NAME", conflicts_with = "worker")]
        context: Option<String>,
        /// Forget this Worker's split, by its directory name: a `[deploy.workers.<key>]`
        /// group's key, or a context's dashed name.
        #[arg(long, value_name = "NAME", required_unless_present = "context")]
        worker: Option<String>,
        /// The environment whose record to forget.
        #[arg(long, default_value = "default", value_name = "NAME")]
        env: String,
        /// Project directory. Defaults to the current directory.
        #[arg(long, value_name = "PATH", default_value = ".")]
        path: PathBuf,
        /// Print the plan and stop. Still reads Cloudflare.
        #[arg(long, visible_alias = "plan")]
        dry_run: bool,
        /// Plan output format. `short` is line-oriented; `json` is for CI.
        #[arg(long, value_enum, default_value = "short")]
        format: DeployFormatArg,
        /// Skip the confirmation. Required for non-interactive runs. Never
        /// overrides a refusal.
        #[arg(long)]
        yes: bool,
    },
}

/// `bynk migrate`'s subcommands (state-migrations S4, #2259).
#[derive(Subcommand, Debug)]
pub enum MigrateCommand {
    /// Each agent class's recorded version and floor, its `migrate` steps and
    /// the versions they cover, any version with no path forward, and the
    /// environments a floor-raising sweep must cover. A class whose stored
    /// state changed in a way no step carries is listed as pending, and the
    /// source's other errors are listed after the classes. Offline: reads
    /// `bynk.schema.lock`, the source, and `bynk.deploy.lock`. Exits 1 when the
    /// source has any error (a pending change included) or the project cannot
    /// be read, and 0 otherwise; the report always prints.
    Status {
        /// Project directory. Defaults to the current directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        #[command(flatten)]
        lock: LockArgs,
        /// Output format. `json` is for scripts.
        #[arg(long, value_enum, default_value = "short")]
        format: DeployFormatArg,
    },
    /// Wake every stored instance of the project's agent classes in the
    /// deployed Workers, so each migrates to its class's current version, and
    /// raise each class's floor when the run covered every environment
    /// `bynk.deploy.lock` records.
    ///
    /// Lists the instances through Cloudflare's API, so it needs
    /// `CLOUDFLARE_API_TOKEN` (with "Workers Scripts: Edit") and
    /// `CLOUDFLARE_ACCOUNT_ID`. An environment on another account is swept
    /// there, when the ledger or `--account` says so and the token reaches it.
    /// Each Worker gets a temporary secret,
    /// `BYNK_MIGRATE_KEY`, for the run; setting and deleting it each create a
    /// Worker version.
    Sweep {
        /// Project directory. Defaults to the current directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Sweep this context's classes alone (dotted name or Worker
        /// directory). A floor rises only for the classes swept.
        #[arg(long, value_name = "NAME")]
        context: Option<String>,
        /// Sweep this environment. Repeatable. Omit to sweep every environment
        /// the ledger records; a narrower run migrates but raises no floor.
        #[arg(long = "env", value_name = "NAME")]
        environments: Vec<String>,
        /// Instances woken per request to a Worker. The default keeps within
        /// the Free plan's 50 subrequests per invocation.
        #[arg(long, default_value_t = 40, value_parser = clap::value_parser!(u16).range(1..=1000))]
        batch: u16,
        /// Where a Worker that does not serve on `workers.dev` is reached, as
        /// `<deployed Worker name>=https://<host>`. Repeatable.
        #[arg(long = "url", value_name = "WORKER=URL")]
        urls: Vec<String>,
        /// The Cloudflare account an environment is on, as
        /// `<environment>=<account id>`, when `bynk.deploy.lock` does not
        /// record it. Repeatable. No floor rises over an environment whose
        /// account is not known.
        #[arg(long = "account", value_name = "ENV=ID")]
        accounts: Vec<String>,
        /// Skip the confirmation. Required for non-interactive runs.
        #[arg(long)]
        yes: bool,
    },
}

/// `bynk check --format` selector (rich/short/json/ndjson).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, ValueEnum)]
pub enum CheckFormatArg {
    /// Ariadne rendering with full source context (the default).
    #[default]
    Rich,
    /// One terse `path:line:col: severity[category]: message` line per
    /// diagnostic — for the VS Code problem-matcher, CI, and scripts.
    Short,
    /// One JSON document on stdout: every diagnostic with its code, severity,
    /// file, range, labels, notes and fixes, and a summary (#4123).
    Json,
    /// The same diagnostics as JSON, one per line, then a summary line (#4123).
    Ndjson,
}

/// `--only` selector. Mirrors [`Capability`] minus the internal distinctions.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum CapabilityArg {
    /// Compile / check / fmt.
    Compile,
    /// `bynk test` — Node + tsc|tsx.
    Test,
    /// dev / deploy to Cloudflare — Node + wrangler.
    Deploy,
    /// Editor support — bynk-lsp.
    Editor,
    /// Build Bynk from source — a Rust toolchain.
    Build,
}

impl From<CapabilityArg> for Capability {
    fn from(a: CapabilityArg) -> Self {
        match a {
            CapabilityArg::Compile => Capability::Compile,
            CapabilityArg::Test => Capability::Test,
            CapabilityArg::Deploy => Capability::Deploy,
            CapabilityArg::Editor => Capability::Editor,
            CapabilityArg::Build => Capability::BuildFromSource,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, ValueEnum)]
pub enum FormatArg {
    #[default]
    Human,
    Short,
    Json,
}

/// Output choices for `bynk dev` (#2094).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, ValueEnum)]
pub enum DevFormatArg {
    /// The readable stream on stderr.
    #[default]
    Human,
    /// Also one JSON lifecycle event per line on stdout.
    Json,
}

/// The event kinds `bynk tail --events` chooses between.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum TailEventArg {
    Log,
    Exception,
    Request,
    #[value(name = "tail_info")]
    TailInfo,
    Invocation,
}

/// Output choices for `bynk tail`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, ValueEnum)]
pub enum TailFormatArg {
    /// Wrangler's readable tail output.
    #[default]
    Human,
    /// One structured JSON event per line.
    Json,
}

impl From<DevFormatArg> for crate::dev::DevFormat {
    fn from(f: DevFormatArg) -> Self {
        match f {
            DevFormatArg::Human => crate::dev::DevFormat::Human,
            DevFormatArg::Json => crate::dev::DevFormat::Json,
        }
    }
}

/// Scriptable output choices for `bynk deploy`'s plan.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, ValueEnum)]
pub enum DeployFormatArg {
    #[default]
    Short,
    Json,
}

impl From<DeployFormatArg> for crate::migrate::StatusFormat {
    fn from(arg: DeployFormatArg) -> Self {
        match arg {
            DeployFormatArg::Short => Self::Short,
            DeployFormatArg::Json => Self::Json,
        }
    }
}

impl From<DeployFormatArg> for crate::deploy::DeployFormat {
    fn from(arg: DeployFormatArg) -> Self {
        match arg {
            DeployFormatArg::Short => Self::Short,
            DeployFormatArg::Json => Self::Json,
        }
    }
}

impl From<FormatArg> for Format {
    fn from(f: FormatArg) -> Self {
        match f {
            FormatArg::Human => Format::Human,
            FormatArg::Short => Format::Short,
            FormatArg::Json => Format::Json,
        }
    }
}

/// Build the [`DoctorOptions`] from the parsed flags.
pub fn doctor_options(only: Option<CapabilityArg>, strict: bool) -> DoctorOptions {
    DoctorOptions {
        only: only.map(Into::into),
        strict,
    }
}

/// What `bynk dev` can do besides serve (#3581).
#[derive(Subcommand, Debug)]
pub enum DevSub {
    /// Read what a running `bynk dev` session holds. Prints JSON on stdout.
    ///
    /// A session built by `bynk dev` answers a signed, read-only route in each
    /// Worker; a deploy build has none. Needs a running session for the project.
    Inspect {
        #[command(subcommand)]
        what: InspectSub,
    },
}

/// `bynk dev inspect`'s subjects.
#[derive(Subcommand, Debug)]
pub enum InspectSub {
    /// List the agent instances the session has seen, by class and key.
    ///
    /// An instance is listed once a handler has addressed it in this session.
    Agents {
        /// Project directory (anywhere inside the project). Defaults to `.`.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Only this context (dotted name or its worker-dir form).
        #[arg(long, value_name = "NAME")]
        context: Option<String>,
        /// Only this agent class.
        #[arg(long, value_name = "AGENT")]
        class: Option<String>,
    },
    /// Read one agent instance's stored state, its schema version and layout.
    ///
    /// The state is read as stored (the wire shape) and nothing is written: a
    /// record older than the build is reported, not migrated. Collections are
    /// paged: `--field` pages one, from the cursor `--after`.
    Agent {
        /// The agent class.
        class: String,
        /// The instance's key: a string as it is, any other key as JSON.
        key: String,
        /// Project directory (anywhere inside the project). Defaults to `.`.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Only this context (dotted name or its worker-dir form).
        #[arg(long, value_name = "NAME")]
        context: Option<String>,
        /// Page this collection field alone.
        #[arg(long, value_name = "FIELD")]
        field: Option<String>,
        /// The cursor a previous page returned as `next`.
        #[arg(long, value_name = "CURSOR", requires = "field")]
        after: Option<String>,
        /// Entries per page (at most 500).
        #[arg(long, value_name = "N")]
        limit: Option<u32>,
    },
}

/// What `bynk dev` reads from the workers' output and writes as events: the
/// `--log-events`, `--trace-events` and `--rewrite-frames` flags, together so
/// `bynk dev`'s many flags stay manageable.
#[derive(Args, Debug, Clone, Copy, Default)]
pub struct DevStreamArgs {
    /// With `--format json`, also write each line a worker prints as a
    /// `log` event (`context`, `level`, `text`), so an editor can show the
    /// workers' logs per context and level. Implies `--rewrite-frames`.
    #[arg(long)]
    pub log_events: bool,
    /// Write one `request` event per request a worker serves (its route,
    /// status, duration and the steps it took: capability ops, cross-context
    /// calls and agent calls, each with its `.bynk` span), so an editor can show
    /// what a request did. Implies `--format json` and `--rewrite-frames`. Builds the workers with the
    /// recording on, and adds the `nodejs_als` compatibility flag unless the
    /// project already lists `nodejs_compat` or `nodejs_als`. Steps carry no
    /// argument values. Dev builds only: a deploy build never records.
    #[arg(long)]
    pub trace_events: bool,
    /// Rewrite stack frames in the workers' output to `.bynk` locations
    /// even on a terminal. Off a terminal (an editor task, CI) it is
    /// always done; on one, wrangler's output is left attached so its
    /// colour and hotkeys keep working.
    #[arg(long)]
    pub rewrite_frames: bool,
}

/// The listings `bynk check` can print in place of only checking: at most one.
#[derive(Args, Debug, Clone, Copy, Default)]
pub struct ListingArgs {
    /// List every `Html.unsafe` call the build compiles (#3927), grouped by
    /// package with the project's own first, each with its file, line and
    /// reason: the one place typed HTML's escaping stops, in the project
    /// and in its dependencies. A second section lists, for each service
    /// with `security { csp: computed }`, what its pages hold that the
    /// computed policy blocks (a `style` attribute, an event handler, a
    /// `<base href>`, a plugin element, inline speculation rules, and
    /// `Html.unsafe` markup). `--format short` prints one line per site and
    /// `--format json` one document. The check's diagnostics are reported
    /// as usual and fail the run. A project directory only.
    #[arg(long, conflicts_with_all = ["fix", "emit", "each"])]
    pub unsafe_html: bool,
    /// List every `Int` or `Duration` multiplication whose operands' types
    /// allow a result past ±(2^53 − 1), where it faults (#5572): grouped by
    /// package with the project's own first, each with its file, line and
    /// source. A product that literals, constants and refinements keep in
    /// range is left out, and so are sums and differences, which get there
    /// only from an operand that is nearly there already. Being listed is
    /// not an error. `--format short` prints one line per site and
    /// `--format json` one document. The check's diagnostics are reported
    /// as usual and fail the run. A project directory only.
    #[arg(long, conflicts_with_all = ["fix", "emit", "each", "unsafe_html"])]
    pub int_overflow: bool,
}

impl ListingArgs {
    /// The flag of the listing asked for, or `None` for an ordinary check.
    pub fn flag(self) -> Option<&'static str> {
        match (self.unsafe_html, self.int_overflow) {
            (true, _) => Some("--unsafe-html"),
            (_, true) => Some("--int-overflow"),
            _ => None,
        }
    }
}

/// #2240: how a command may change `bynk.lock` and the store.
#[derive(Args, Debug, Clone, Copy, Default)]
pub struct LockArgs {
    /// Fail instead of changing `bynk.lock` — for CI, which should build
    /// exactly what was committed.
    #[arg(long)]
    pub locked: bool,
    /// Fail instead of fetching: every git dependency must already be in the
    /// store.
    #[arg(long)]
    pub offline: bool,
}

impl LockArgs {
    /// The fetch options these flags ask for.
    pub fn options(self) -> crate::fetch::FetchOptions {
        crate::fetch::FetchOptions {
            locked: self.locked,
            offline: self.offline,
            update: None,
        }
    }
}

/// #2378: which registry an account command talks to.
#[derive(Args, Debug, Clone)]
pub struct AccountTarget {
    /// The registry, by its `[registries]` name: by default, the one the
    /// organisation routes to (the first-party registry for `login` and
    /// `logout`).
    #[arg(long)]
    pub registry: Option<String>,
    /// The project whose `[registries]` name and route the registry.
    #[arg(long, default_value = ".")]
    pub path: PathBuf,
}

/// `bynk client --layout` (#3508).
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum ClientLayoutArg {
    /// One module.
    File,
    /// `index.ts`, `types.ts`, `codecs.ts` and `runtime.ts`.
    Dir,
}

/// #2378: `bynk org` subcommands.
/// `bynk openapi --format`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum OpenapiFormatArg {
    Json,
    Yaml,
}

#[derive(Subcommand, Debug)]
pub enum OrgCommand {
    /// Claim an organisation: you become its owner.
    Claim {
        org: String,
        /// Hold the name without publishing: every publish is refused.
        #[arg(long)]
        block: bool,
        /// Claim it for this GitHub user (an operator token only).
        #[arg(long)]
        owner: Option<String>,
        #[command(flatten)]
        target: AccountTarget,
    },
    /// Show an organisation's owner, members, whether it is blocked, and its
    /// publish tokens (never the tokens themselves).
    Show {
        org: String,
        /// Output format.
        #[arg(long, value_enum, default_value_t)]
        format: DeployFormatArg,
        #[command(flatten)]
        target: AccountTarget,
    },
    /// Block an organisation: every publish to it is refused.
    Block {
        org: String,
        #[command(flatten)]
        target: AccountTarget,
    },
    /// Unblock an organisation.
    Unblock {
        org: String,
        #[command(flatten)]
        target: AccountTarget,
    },
    /// Add or remove members.
    Member {
        #[command(subcommand)]
        command: MemberCommand,
    },
    /// Mint or revoke publish tokens.
    Token {
        #[command(subcommand)]
        command: OrgTokenCommand,
    },
}

/// #2378: `bynk org member` subcommands.
#[derive(Subcommand, Debug)]
pub enum MemberCommand {
    /// Add a GitHub user as a member: they may mint publish tokens.
    Add {
        org: String,
        /// Their GitHub login.
        login: String,
        #[command(flatten)]
        target: AccountTarget,
    },
    /// Remove a member, and every token they minted.
    Remove {
        org: String,
        /// Their GitHub login, or numeric id.
        member: String,
        #[command(flatten)]
        target: AccountTarget,
    },
}

/// #2378: `bynk org token` subcommands.
#[derive(Subcommand, Debug)]
pub enum OrgTokenCommand {
    /// Mint a publish token, shown once on stdout (or saved with `--save`).
    Mint {
        org: String,
        /// What it may do: `publish`, `yank` (repeatable or comma-separated;
        /// both by default).
        #[arg(long = "can", value_delimiter = ',', default_values = ["publish", "yank"])]
        can: Vec<String>,
        /// How many days it lasts (1 to 365).
        #[arg(long, default_value_t = 90)]
        days: u32,
        /// A note to recognise it by in `bynk org show`.
        #[arg(long, default_value = "")]
        note: String,
        /// Save it as `[registries.<name>] token` in the credentials file,
        /// where `bynk publish` reads it, instead of printing it.
        #[arg(long)]
        save: bool,
        /// Let `--save` replace a different token.
        #[arg(long, requires = "save")]
        force: bool,
        #[command(flatten)]
        target: AccountTarget,
    },
    /// Revoke a publish token, by the id `bynk org show` prints.
    Revoke {
        org: String,
        /// The token's id, or a unique prefix of it.
        id: String,
        #[command(flatten)]
        target: AccountTarget,
    },
}

/// #2274: `bynk registry` subcommands.
#[derive(Subcommand, Debug)]
pub enum RegistryCommand {
    /// Create a registry: its `config.json`, and a signing key written outside
    /// the directory. Prints the `key = "…"` line consumers pin.
    Init {
        /// The registry directory to create.
        dir: PathBuf,
        /// The registry's id, which every signed line binds.
        #[arg(long)]
        id: String,
        /// Where to write the signing key (default `./<id>.key`).
        #[arg(long = "key-out")]
        key_out: Option<PathBuf>,
    },
    /// Pack a package, sign its index line, and add it to the registry.
    Add {
        /// The registry directory.
        dir: PathBuf,
        /// The package's directory (holding its `bynk.toml`).
        package: PathBuf,
        /// The registry's signing key.
        #[arg(long)]
        key: PathBuf,
    },
    /// Serve a registry directory with the publish API (#2287): plain HTTP,
    /// loopback by default — put a TLS-terminating proxy in front to serve
    /// beyond this machine.
    Serve {
        /// The registry directory.
        dir: PathBuf,
        /// The registry's signing key (never inside the directory).
        #[arg(long)]
        key: PathBuf,
        /// The tokens file `bynk registry token` writes (never inside the
        /// directory).
        #[arg(long)]
        tokens: PathBuf,
        /// The address to listen on.
        #[arg(long, default_value = crate::registry::serve::DEFAULT_LISTEN)]
        listen: String,
    },
    /// Append a link to the registry's key chain (#2316): a new key, signed
    /// by the current chain key. Clients that trust an older key follow it.
    Rotate {
        /// The registry directory (or a copy holding its `config.json`).
        dir: PathBuf,
        /// The current (newest) chain key.
        #[arg(long)]
        key: PathBuf,
        /// Where to write the new key (never inside the directory).
        #[arg(long)]
        key_out: PathBuf,
    },
    /// Delegate signing to a new key (#2316): it may sign index lines, and
    /// nothing else. Use it as `serve`'s or `add`'s `--key`, keeping the chain
    /// key offline.
    Delegate {
        /// The registry directory (or a copy holding its `config.json`).
        dir: PathBuf,
        /// A chain key, which signs the delegation.
        #[arg(long)]
        key: PathBuf,
        /// Where to write the delegated key (never inside the directory).
        #[arg(long)]
        delegate_out: PathBuf,
    },
    /// Revoke a delegated key (#2316): lines it signed are refused from then
    /// on, so re-sign them with another key first (`resign`).
    Revoke {
        /// The registry directory (or a copy holding its `config.json`).
        dir: PathBuf,
        /// The delegate to revoke, `ed25519:…`.
        target: String,
        /// A chain key, which signs the revocation.
        #[arg(long)]
        key: PathBuf,
        /// Revoke even if some lines would be left with no valid signer.
        #[arg(long)]
        force: bool,
    },
    /// Re-sign every index line with a key (#2316): the newest chain key or a
    /// valid delegate. Only each line's `sig` changes.
    Resign {
        /// The registry directory.
        dir: PathBuf,
        /// The signing key.
        #[arg(long)]
        key: PathBuf,
    },
    /// Check a registry against the protocol (#2311): every observable rule a
    /// server must keep, run against its URL. A full run publishes one
    /// throwaway package under `--org` and leaves it yanked; `--read-only`
    /// publishes nothing.
    Conformance {
        /// The registry's index URL.
        index: String,
        /// The organisation the token may publish and yank under.
        #[arg(long, required_unless_present = "read_only")]
        org: Option<String>,
        /// The registry name the token is found under
        /// (`BYNK_REGISTRY_<NAME>_TOKEN`, or the credentials file).
        #[arg(long, default_value = "conformance")]
        name: String,
        /// The registry's key to pin (`ed25519:…`); trusted on first use for
        /// the run otherwise.
        #[arg(long)]
        key: Option<String>,
        /// Publish nothing: check `config.json`, and `--package` if given.
        #[arg(long)]
        read_only: bool,
        /// The existing `org/package` a `--read-only` run reads back.
        #[arg(long, requires = "read_only")]
        package: Option<String>,
        /// An environment variable holding a token that can't act for
        /// `--org`, for the `auth.scope` check (skipped without one).
        #[arg(long)]
        narrow_token_env: Option<String>,
        /// The upload cap, in bytes, to test `413` against.
        #[arg(long, default_value_t = 64 * 1024 * 1024)]
        max_upload: u64,
        /// Output format.
        #[arg(long, value_enum, default_value_t)]
        format: DeployFormatArg,
    },
    /// Mint a publish token for `bynk registry serve` (#2287): printed once;
    /// only its hash is stored in the tokens file.
    Token {
        /// The tokens file to add it to.
        tokens: PathBuf,
        /// An organisation it may act for (repeatable).
        #[arg(long = "org", required = true)]
        organisations: Vec<String>,
        /// What it may do: `publish`, `yank` (repeatable or comma-separated; both by default).
        #[arg(long = "can", value_delimiter = ',', default_values = ["publish", "yank"])]
        can: Vec<String>,
    },
    /// Mark a version yanked — kept for locked builds, never newly chosen.
    Yank {
        /// The registry directory.
        dir: PathBuf,
        /// `org/package`.
        package: String,
        /// The version to yank.
        version: String,
        /// Clear the yank instead.
        #[arg(long)]
        undo: bool,
    },
    /// Withdraw a version (#2330): a takedown. Yanks its line, records the
    /// reason clients print, and deletes its archive. Final — there is no undo.
    Withdraw {
        /// The registry directory.
        dir: PathBuf,
        /// `org/package`.
        package: String,
        /// The version to withdraw.
        version: String,
        /// Why, as clients will print it (one line, at most 500 characters).
        #[arg(long)]
        reason: String,
    },
}

/// `bynk book --search`'s output formats.
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum BookFormat {
    /// Markdown, for a person or a language model.
    Text,
    /// A JSON document: `version`, `query` and `results`.
    Json,
}

/// `bynk book --detail`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum BookDetail {
    /// An excerpt of each of the best sections.
    Full,
    /// One line for each of the best ten.
    Titles,
}

impl From<ClientLayoutArg> for bynk_emit::emitter::http_client::Layout {
    fn from(l: ClientLayoutArg) -> Self {
        match l {
            ClientLayoutArg::File => Self::File,
            ClientLayoutArg::Dir => Self::Dir,
        }
    }
}

/// The flags `--percentage` and `--promote` cannot go with: each changes something a split
/// cannot carry (a lifecycle change, a secret, a deletion).
const SPLIT_CANNOT_CARRY: [&str; 9] = [
    "move_agent",
    "accept_fresh_agent",
    "cancel_move",
    "prune",
    "secrets_file",
    "secrets",
    "force",
    "confirm_delete",
    "confirm_jurisdiction",
];

/// `--percentage`'s value: a whole number from 1 to 99. 0 and 100 are not offered, so the verbs
/// stay unambiguous.
fn percentage_of_a_split(text: &str) -> Result<u8, String> {
    text.parse::<u8>()
        .ok()
        .filter(|n| (1..=99).contains(n))
        .ok_or_else(|| {
            format!(
                "`{text}` is not a whole number from 1 to 99 (`--promote` is 100, `bynk revert` is 0)"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    /// #3580: `--trace-events` implies `--format json`, so it needs no `--format`
    /// and goes with `--log-events` (which writes events too).
    #[test]
    fn trace_events_needs_no_format_and_goes_with_log_events() {
        let parse = |args: &[&str]| Cli::try_parse_from(["bynk", "dev"].iter().chain(args));
        assert!(parse(&["--trace-events"]).is_ok());
        assert!(parse(&["--trace-events", "--log-events"]).is_ok());
        assert!(parse(&["--trace-events", "--format", "json"]).is_ok());
    }

    fn deploy(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(["bynk", "deploy"].iter().chain(args))
    }

    /// #5130 (gradual deployments, `design/tracks/gradual-deployments.md` §5.1, D4): a percentage
    /// is one whole number from 1 to 99, and the error says why 0 and 100 are not offered.
    #[test]
    fn a_percentage_is_a_whole_number_from_1_to_99() {
        for ok in ["1", "10", "99"] {
            assert!(deploy(&["--percentage", ok]).is_ok(), "{ok}");
        }
        for bad in ["0", "100", "150", "10.5", "ten", ""] {
            let err = deploy(&["--percentage", bad]).unwrap_err().to_string();
            assert!(err.contains("--percentage"), "{bad}: {err}");
        }
        let err = deploy(&["--percentage", "100"]).unwrap_err().to_string();
        assert!(
            err.contains("--promote") && err.contains("bynk revert"),
            "{err}"
        );
    }

    /// `--percentage` and `--promote` change something a split cannot carry (lifecycle, secrets,
    /// deletion): each conflict is a usage error, never silently ignored.
    #[test]
    fn percentage_and_promote_conflict_with_what_a_split_cannot_carry() {
        let carried: &[&[&str]] = &[
            &["--move-agent", "shop.orders"],
            &["--accept-fresh-agent", "shop.orders"],
            &["--cancel-move", "shop.orders"],
            &["--prune"],
            &["--secrets-file", "s.env"],
            &["--secret", "K"],
            &["--force"],
            &["--confirm-delete", "shop.Cart"],
            &["--confirm-jurisdiction", "shop.Cart"],
        ];
        for lead in [&["--percentage", "10"][..], &["--promote"][..]] {
            for other in carried {
                let args: Vec<&str> = lead.iter().chain(other.iter()).copied().collect();
                let err = deploy(&args).expect_err(&format!("{args:?}"));
                assert_eq!(
                    err.kind(),
                    clap::error::ErrorKind::ArgumentConflict,
                    "{args:?}"
                );
            }
        }
        assert_eq!(
            deploy(&["--percentage", "10", "--promote"])
                .unwrap_err()
                .kind(),
            clap::error::ErrorKind::ArgumentConflict
        );
        // What a split does take.
        assert!(
            deploy(&[
                "--percentage",
                "10",
                "--context",
                "shop.orders",
                "--dry-run",
                "--yes"
            ])
            .is_ok()
        );
        assert!(deploy(&["--promote", "--worker", "shop", "--format", "json"]).is_ok());
    }

    /// `--accept-schema-ahead` on `deploy` asserts a binding's migrations are additive for the
    /// stable (§6.4); it means nothing without a split to start.
    #[test]
    fn accept_schema_ahead_needs_a_percentage() {
        assert!(deploy(&["--percentage", "10", "--accept-schema-ahead", "DB"]).is_ok());
        assert!(deploy(&["--accept-schema-ahead", "DB"]).is_err());
        assert!(deploy(&["--promote", "--accept-schema-ahead", "DB"]).is_err());
    }

    /// A subcommand left out of `COMMAND_GROUPS` would vanish from
    /// `bynk --help`; one listed twice, or not at all, is a typo.
    #[test]
    fn every_subcommand_is_grouped_once() {
        let mut cmd = command();
        cmd.build();
        let mut grouped: Vec<&str> = COMMAND_GROUPS
            .iter()
            .flat_map(|(_, names)| names.iter().copied())
            .collect();
        grouped.sort_unstable();
        let mut visible: Vec<&str> = cmd
            .get_subcommands()
            .filter(|sub| !sub.is_hide_set())
            .map(clap::Command::get_name)
            .collect();
        visible.sort_unstable();
        assert_eq!(grouped, visible);
    }

    /// The rendered help keeps clap's own parts around the groups, so a typo in
    /// a template tag (`{usage-heading}` and the like) shows up here.
    #[test]
    fn help_renders_groups_between_usage_and_options() {
        let help = command().render_help().to_string();
        let usage = help
            .find("Usage: bynk [OPTIONS] <COMMAND>")
            .expect("usage line");
        let options = help.find("Options:\n  -q, --quiet").expect("options");
        let mut at = usage;
        for (heading, names) in COMMAND_GROUPS {
            let found = help[at..].find(&format!("\n{heading}:\n"));
            at += found.unwrap_or_else(|| panic!("heading {heading:?} out of order"));
            for name in *names {
                assert!(help.contains(&format!("\n  {name} ")), "{name} listed");
            }
        }
        assert!(at < options, "groups precede Options:");
        assert!(help.starts_with("The Bynk driver\n"));
        assert!(!help.contains('{'), "an unexpanded template tag:\n{help}");
    }

    /// The top-level listing stays scannable: each summary fits on one line,
    /// with the detail left to `bynk <command> --help`.
    #[test]
    fn subcommand_summaries_are_short() {
        for sub in command().get_subcommands() {
            let about = sub.get_about().map(ToString::to_string).unwrap_or_default();
            assert!(
                !about.is_empty() && about.len() <= 60 && !about.contains('\n'),
                "`bynk {}` summary should be one line of at most 60 chars: {about:?}",
                sub.get_name()
            );
        }
    }
}
