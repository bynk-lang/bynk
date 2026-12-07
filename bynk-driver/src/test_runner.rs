//! `bynk test`'s shared command body (Wave 5 §5.4, findings
//! #40/#72/#20/#21 remainder): compile the project's test declarations, write
//! them, and run them via `tsc → node` (falling back to `tsx`), folding the
//! result into the pinned [`crate::test_json::TestRun`] document in
//! `--format json` mode. Moved down from the old `bynkc` crate.
//!
//! Runners are found with [`crate::probe::detect`] and
//! [`crate::probe::DetectOpts::default()`] (no project-local search, no `npx`
//! fallback), the one detection implementation both CLIs share for
//! `doctor`/`dev`. #1758: each is spawned by the path detection resolved, not by
//! its bare name, so a Windows npm shim (`tsc.cmd`) runs, and a runner that is
//! found but won't start is reported as such rather than as missing.

use crate::emsg;
use bynk_project::env_protocol;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcCommand, ExitCode, Stdio};

use crate::project::{BuildTarget, ImportExt, ProjectOutput};
use clap::ValueEnum;

use crate::npm_install::PackageManager;
use crate::test_json::{Case, Location, Suite, TestRun};

/// `test --format` selector, used by `bynk test` (review
/// findings #40/#72): one enum both CLIs' `Test` subcommand uses, instead of
/// two structurally-identical copies that must be hand-kept in sync.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, ValueEnum)]
pub enum TestFormat {
    /// The grouped `✓ / ✗` human output (the default; unchanged behaviour).
    #[default]
    Rich,
    /// A single pinned JSON document of results, for tooling and CI.
    Json,
    /// One JSON event per line as each is produced, for a consumer that wants
    /// results while the run is going (see [`crate::test_stream`]).
    Ndjson,
}

/// The `test` subcommand's flags — the one contract `bynk test`
/// `#[command(flatten)]`s (review findings #40/#72/#20/#21
/// remainder), replacing independent hand-spellings in each CLI.
/// Field docs here are the CLI help text for both commands' flags.
#[derive(clap::Args, Debug, Clone)]
pub struct TestArgs {
    /// Input project root directory. Defaults to the current directory.
    #[arg(default_value = ".")]
    pub input: PathBuf,
    /// Run over each project directly inside a directory that has no
    /// `bynk.toml` of its own (#3274): as at a `[workspace]` root, one report
    /// per project under a `── path ──` header, every project run, and a
    /// non-zero exit if any fails. A subdirectory without a `bynk.toml` is not
    /// a project and is skipped. At a workspace root it changes nothing; at a
    /// project, or inside one, it is an error. The flags that name one
    /// project's output (`--format json`, `--output`, `--mutate`, `--against`)
    /// are refused, as at a workspace root.
    #[arg(long)]
    pub each: bool,
    /// Where to write compiled TypeScript test runner modules.
    /// Defaults to `<input>/out`.
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// Skip the runner invocation. With `--format rich` this emits the
    /// generated test files (for CI flows that drive the runner separately);
    /// with `--format json` it emits a discovery document listing every
    /// suite and case (each `outcome: "discovered"`) without running them —
    /// a pure compile, no `tsc`/Node.
    #[arg(long)]
    pub no_run: bool,
    /// Fail (exit non-zero) when the project declares no tests, instead of the
    /// default warning with exit 0. Applies with `--no-run` too, so a
    /// discovery-only CI step can enforce it.
    #[arg(long)]
    pub require_tests: bool,
    /// Output format. `rich` (default) is the grouped ✓ / ✗ human output;
    /// `json` is a single pinned JSON document of results, for tooling;
    /// `ndjson` is the same results as one JSON event per line, written as
    /// each suite finishes. `ndjson` cannot be combined with `--coverage` or
    /// `--no-run`.
    #[arg(long, value_enum, default_value_t = TestFormat::Rich)]
    pub format: TestFormat,
    /// Compile a debug build and launch the test runner under Node's
    /// inspector (`node --inspect-brk`), printing the inspector URL for a
    /// JavaScript debugger to attach. The emitted `.ts` runs directly under
    /// Node's line-preserving type-stripping, so source maps resolve
    /// breakpoints back to `.bynk`. Requires Node ≥ 22.18 (or ≥ 23.6
    /// unflagged). Does not run `tsc`.
    #[arg(long)]
    pub inspect: bool,
    /// The root seed for generative `property` tests, as hex (e.g. `0x5f3a`).
    /// A failing property prints the seed it used; re-running with `--seed
    /// <hex>` reproduces that run byte-for-byte. Omitted, each run draws a
    /// fresh random seed.
    #[arg(long)]
    pub seed: Option<String>,
    /// Run only the test cases named `<name>`, skipping the rest — the filter
    /// behind the editor's per-case `▷ Run Test` lens. Matches by exact case
    /// name across suites. Repeat the flag to run several cases in one
    /// process; values of the same flag combine as "or", and with `--suite`
    /// as "and". A name that selects no case fails the run. Omitted, every
    /// case runs. No effect with `--no-run` (discovery lists all cases
    /// regardless).
    #[arg(long, value_name = "NAME")]
    pub case: Vec<String>,
    /// Run only the cases of the suite named `<name>`, as the JSON document
    /// reports it (`suites[].name`, without an integration suite's prefix);
    /// any suite kind matches. Repeat the flag to select several suites. A
    /// suite that is not selected is left out of the output entirely. A name
    /// that selects no suite fails the run. No effect with `--no-run`.
    #[arg(long, value_name = "NAME")]
    pub suite: Vec<String>,
    /// For a caller that runs one selection as several processes (`bynk test`
    /// across a workspace's members, `--against dev` across `env` groups): this
    /// run sees only part of the `--case`/`--suite` selection, so a value it
    /// selects nothing for is not an error here. The caller judges the values.
    #[arg(long, hide = true)]
    pub partial_selection: bool,
    /// After the suite runs, report statement/line coverage attributed to
    /// `.bynk` source (a rich summary table, or a `coverage` block in
    /// `--format json`). Requires the `tsc → node` path: incompatible with
    /// `--inspect` and `--no-run`, and errors if only `tsx` is available.
    #[arg(long)]
    pub coverage: bool,
    /// Run the `system` suites against a real runtime instead of in process:
    /// `dev`, a local `bynk dev` the runner starts itself (through `bynk
    /// test` only), or a target named under `[test.targets]` in `bynk.toml`.
    /// A bare URL is refused, and so is a target marked `production = true`.
    /// A named target's secrets are read from the environment. Only the
    /// `system` suites run, and a case that uses what a real runtime can't
    /// honour (an `on call` address, `advance Clock`, a cron or queue address,
    /// an asset fetch) is refused unless `--skip-unsupported` is passed.
    #[arg(long, value_name = "TARGET")]
    pub against: Option<String>,
    /// With `--against`, skip each `system` case a real runtime can't
    /// honour, naming it and why, instead of refusing the run.
    #[arg(long, requires = "against")]
    pub skip_unsupported: bool,
    /// With `--against`, how long a failing `expect` is retried before it
    /// fails, for each retried stretch: the addresses since the last unsafe one (anything but `GET`,
    /// `HEAD` or `OPTIONS`) are re-run before each retry, so a real system's
    /// latency doesn't fail a case. A duration such as `5s`, `500ms` or `0`
    /// (no retry).
    #[arg(
        long,
        value_name = "DURATION",
        requires = "against",
        default_value = "5s"
    )]
    pub settle: Option<String>,
    /// Run a smoke test of every `from http` route instead of the project's
    /// own suites (#2658): each route is called with arguments `Val`
    /// fabricates and must not answer a 5xx or a body that does not decode; a
    /// route with a JSON body must reject a malformed one, and a route behind
    /// an actor must refuse a call with no credential. A route whose arguments
    /// or principal can't be fabricated is skipped and named. Combine with
    /// `--against` to smoke a running system.
    #[arg(long)]
    pub smoke: bool,
    /// With `--smoke`, print the synthesised suites as `.bynk` source and run
    /// nothing: a starting point to copy into `tests/` and extend.
    #[arg(long, requires = "smoke")]
    pub print: bool,
    /// With `--smoke --against <target>`, also call the routes that write
    /// (`POST`, `PUT`, `PATCH`, `DELETE`). Without it a named target sees only
    /// `GET` requests, since fabricated writes would land on a shared
    /// deployment. In process and against `dev` every route is called.
    #[arg(long, requires = "smoke")]
    pub smoke_unsafe: bool,
    /// Do not install the generated project's npm packages: stop, naming the
    /// install command and its directory, when one is missing. For projects that
    /// provision `node_modules` themselves, and CI. Also set by
    /// `BYNK_NO_INSTALL=1`.
    #[arg(long)]
    pub no_install: bool,
    /// The environment whose `[env.<name>.vars]` values `env(…)` constants take
    /// (#3941): its own table, then `[vars]`, then each constant's default.
    /// Omit it for `default`. A suite's `env { … }` is run-time and unaffected.
    #[arg(long, default_value = "default", value_name = "NAME")]
    pub env: String,
    /// Record snapshots instead of comparing against them: write a snapshot that
    /// is not stored yet, refresh one whose value changed, and delete the
    /// obsolete ones (those no `expect … matches snapshot` names any more).
    /// Without it a missing snapshot fails the case, a changed one fails with a
    /// diff, and an obsolete one is only reported. The files are
    /// `snapshots/<suite file>.snap.json`, for review like code. Cannot be
    /// combined with `--against`, `--smoke`, `--coverage`, `--inspect` or `--no-run`.
    #[arg(long)]
    pub update_snapshots: bool,
    /// Not a flag. The file holding a smoke run's declared response statuses
    /// (`smoke::DECLARED_ENV`), set by `bynk`, which computes the table with
    /// `bynk-ide`. Left `None` (as library callers and tests do), the runner
    /// reads the variable from the environment (#2998, E1).
    #[arg(skip)]
    pub declared_statuses: Option<PathBuf>,
    /// Not a flag. The `bynk` binary that starts `bynk dev` for
    /// `--against dev`, set by `bynk` itself (it is that binary). Left `None`
    /// (as library callers and tests do), it is read from
    /// [`crate::remote::DEV_COMMAND_ENV`].
    #[arg(skip)]
    pub dev_command: Option<PathBuf>,
    /// Check that the suites would notice a small change to the code (#3069):
    /// apply typed mutations to `src/` one at a time (a comparison operator
    /// swapped, `&&` and `||` exchanged), run the suites that exercise the
    /// changed unit against each, and report the mutants that survive with
    /// their source spans. Nothing in the working tree is written. The
    /// unmutated project must pass first. Cannot be combined with `--inspect`,
    /// `--no-run`, `--coverage`, `--against`, `--smoke`, `--update-snapshots`,
    /// `--case` or `--format ndjson`.
    #[arg(long)]
    pub mutate: bool,
    /// With `--mutate`, mutate only the declaration `<unit.decl>` (for example
    /// `orders.refund`), or every declaration of the unit `<unit>`.
    #[arg(long, value_name = "DECL", requires = "mutate")]
    pub only: Option<String>,
    /// With `--mutate`, stop after this many mutants (in source order).
    #[arg(long, value_name = "N", requires = "mutate")]
    pub max_mutants: Option<usize>,
    /// With `--mutate`, kill a mutant's run after this many seconds and count
    /// it killed by timeout. Default: three times the unmutated run, at least
    /// ten seconds.
    #[arg(long, value_name = "SECONDS", requires = "mutate")]
    pub mutate_timeout: Option<u64>,
    /// With `--mutate`, run every suite against every mutant, not only the
    /// suites that target the mutated unit or a unit that uses it.
    #[arg(long, requires = "mutate")]
    pub mutate_all_suites: bool,
    /// With `--mutate`, exit non-zero when fewer than this percentage of the
    /// mutants that ran were killed, or when no mutant reached a suite at all.
    /// Without it surviving mutants are reported but do not fail the run.
    #[arg(long, value_name = "PERCENT", requires = "mutate")]
    pub mutate_fail_under: Option<u32>,
    /// With `--mutate`, mutate only the declarations in files that differ from
    /// `<GIT_REF>` (#3134): the files `git diff <GIT_REF>` names, plus files git
    /// does not track yet. The same mutants are reported as without the flag,
    /// minus those in unchanged files.
    #[arg(long, value_name = "GIT_REF", requires = "mutate")]
    pub changed: Option<String>,
    /// With `--mutate`, run this many mutants at once, each in its own scratch
    /// output directory (#3134). The report does not depend on it: the same
    /// mutants, in the same order, with the same ids. Default 1.
    #[arg(
        long,
        value_name = "N",
        requires = "mutate",
        value_parser = clap::value_parser!(u64).range(1..=256)
    )]
    pub mutate_jobs: Option<u64>,
    /// Not a flag. One source file's text, replacing what is on disk for this
    /// build: the mutant `--mutate` is running. The path is the key the
    /// project's source map holds the file under.
    #[arg(skip)]
    pub mutant_overlay: Option<(PathBuf, String)>,
    /// Not a flag. Kill the test process, and fail the run, after this long.
    #[arg(skip)]
    pub run_timeout: Option<std::time::Duration>,
    /// Not a flag. Source files layered over the project's for this build, as
    /// `--sources-stdin` does for `compile`, with the new ones it adds: the
    /// synthetic suite of a `bynk eval` snippet (#3585) and the caller's unsaved
    /// buffers.
    #[arg(skip)]
    pub overlay: Option<std::collections::HashMap<PathBuf, String>>,
}

impl TestArgs {
    /// The arguments of `test <input> --no-run --format json`: discovery only.
    pub(crate) fn discovery(input: PathBuf) -> Self {
        TestArgs {
            input,
            each: false,
            output: None,
            no_run: true,
            require_tests: false,
            format: TestFormat::Json,
            inspect: false,
            seed: None,
            case: Vec::new(),
            suite: Vec::new(),
            partial_selection: false,
            coverage: false,
            against: None,
            skip_unsupported: false,
            settle: None,
            smoke: false,
            print: false,
            smoke_unsafe: false,
            no_install: false,
            env: bynk_project::vars::DEFAULT_ENVIRONMENT.to_string(),
            update_snapshots: false,
            declared_statuses: None,
            dev_command: None,
            mutate: false,
            only: None,
            max_mutants: None,
            mutate_timeout: None,
            mutate_all_suites: false,
            mutate_fail_under: None,
            changed: None,
            mutate_jobs: None,
            mutant_overlay: None,
            run_timeout: None,
            overlay: None,
        }
    }
}

/// Every (suite, case) the projects at `members` declare, by discovery, to judge
/// a `--suite`/`--case` value against. `None` when any member does not compile
/// or answers something else: the runs report that, and a value is not judged
/// against a partial picture.
pub fn discover_cases(program: &str, members: &[PathBuf]) -> Option<Vec<(String, String)>> {
    let mut available = Vec::new();
    for member in members {
        let (_, text) =
            crate::test_stream::capture(|| run_test(program, TestArgs::discovery(member.clone())));
        let doc: serde_json::Value = serde_json::from_str(&text).ok()?;
        if doc.get("error").is_some() {
            return None;
        }
        for suite in doc.get("suites")?.as_array()? {
            let name = suite.get("name")?.as_str()?;
            for case in suite.get("cases")?.as_array()? {
                available.push((name.to_string(), case.get("name")?.as_str()?.to_string()));
            }
        }
    }
    Some(available)
}

/// Where `test` writes its output: `-o`, or `<input>/out`.
fn output_root_for(input: &Path, output: Option<&Path>) -> PathBuf {
    output.map_or_else(|| input.join("out"), Path::to_path_buf)
}

/// Normalise a `--seed` value (`0x5f3a` or `5f3a`) to the bare-hex form the
/// runner reads from `BYNK_TEST_SEED` (JS `parseInt(_, 16)` does not accept a
/// `0x` prefix). Returns `None` for a non-hex value, so a typo is ignored rather
/// than silently seeding to zero.
fn normalise_seed(raw: &str) -> Option<String> {
    let hex = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(hex.to_string())
}

/// #4190: does the test module at `path` import a consumed context's wire codecs, which live in
/// the `workers` output (a case's stubbed cross-context call crosses them at `integration`)?
fn imports_wire_codecs(rel: &str, path: &Path) -> bool {
    rel.starts_with("tests/")
        && std::fs::read_to_string(path)
            .is_ok_and(|t| t.contains(bynk_emit::testgen::WIRE_IMPORT_MARK))
}

/// In `--format json` mode the deterministic surface is the document on stdout,
/// so a `<program> test:` line on stderr is fine but must never reach stdout.
/// `program` prefixes stderr messages (`"bynk"`) so they read the
/// same as before the move.
pub fn run_test(program: &str, args: TestArgs) -> ExitCode {
    let TestArgs {
        input,
        output,
        no_run,
        require_tests,
        format,
        inspect,
        seed,
        case,
        suite,
        partial_selection,
        coverage,
        against,
        skip_unsupported,
        settle,
        smoke,
        print,
        smoke_unsafe,
        no_install,
        env,
        update_snapshots,
        declared_statuses,
        dev_command,
        mutate,
        only,
        max_mutants,
        mutate_timeout,
        mutate_all_suites,
        mutate_fail_under,
        changed,
        mutate_jobs,
        mutant_overlay,
        run_timeout,
        overlay,
        // #3274: resolved by the caller, which runs each project on its own.
        each: _,
    } = args;
    // `json` is "machine-readable": the document or the stream. `stream` says
    // which; everything that prints a document goes through `print_run`.
    let stream = format == TestFormat::Ndjson;
    let json = format == TestFormat::Json || stream;
    // #2267 (decision D): coverage is a whole-run aggregate and discovery is a
    // document, so neither is a stream; `--format json` serves both.
    if stream && (coverage || no_run) {
        let message = if coverage {
            "`--format ndjson` cannot be combined with `--coverage`: coverage is a whole-run report, so use `--format json`."
        } else {
            "`--format ndjson` cannot be combined with `--no-run`: discovery is a document, so use `--format json`."
        };
        crate::test_stream::print_run(true, &TestRun::runtime_error(message, None));
        return ExitCode::FAILURE;
    }
    // #3069: `--mutate` re-runs the suites against mutants of `src/`; the runs
    // it needs are each a plain in-process run, made below by this function.
    // #3941: `--mutate` and `--against dev` build for `default` only, so a
    // named environment is refused rather than silently ignored.
    let non_default_env = env != bynk_project::vars::DEFAULT_ENVIRONMENT;
    if mutate {
        let with = [
            (inspect, "--inspect"),
            (no_run, "--no-run"),
            (coverage, "--coverage"),
            (against.is_some(), "--against"),
            (smoke, "--smoke"),
            (update_snapshots, "--update-snapshots"),
            (!case.is_empty(), "--case"),
            (stream, "--format ndjson"),
            (non_default_env, "--env"),
        ]
        .into_iter()
        .find_map(|(set, flag)| set.then_some(flag));
        if let Some(flag) = with {
            let message = format!(
                "`--mutate` cannot be combined with `{flag}`: it re-runs the project's own suites in process, against mutants."
            );
            if json {
                crate::test_stream::print_run(stream, &TestRun::runtime_error(message, None));
            } else {
                emsg!("{program} test: error: {message}");
            }
            return ExitCode::FAILURE;
        }
        return crate::mutate::run(
            program,
            crate::mutate::MutateArgs {
                input,
                json,
                seed,
                suite,
                only,
                max_mutants,
                timeout: mutate_timeout.map(std::time::Duration::from_secs),
                all_suites: mutate_all_suites,
                fail_under: mutate_fail_under,
                changed,
                jobs: mutate_jobs.map_or(1, |n| n as usize),
            },
        );
    }
    // #2842: `--update-snapshots` records what an in-process run computed, so it
    // is refused where the run is not that, or is not a full run of the suites.
    if update_snapshots {
        let with = [
            (against.is_some(), "--against"),
            (smoke, "--smoke"),
            (coverage, "--coverage"),
            (inspect, "--inspect"),
            (no_run, "--no-run"),
        ]
        .into_iter()
        .find_map(|(set, flag)| set.then_some(flag));
        if let Some(flag) = with {
            let message = format!(
                "`--update-snapshots` cannot be combined with `{flag}`: snapshots are recorded from an in-process run of the project's own suites."
            );
            if json {
                crate::test_stream::print_run(stream, &TestRun::runtime_error(message, None));
            } else {
                emsg!("{program} test: error: {message}");
            }
            return ExitCode::FAILURE;
        }
    }
    // #2138: `--against` — resolve and check the target before anything is
    // built, so a refused run makes no request. `dev` starts a local `bynk dev`
    // through the `bynk` binary named by `dev_command` / `BYNK_DEV_COMMAND`
    // (the `bynk` CLI sets it); without one it is refused.
    let mut remote = match against.as_deref() {
        None => None,
        Some(value) => {
            let refused = |message: String| {
                if json {
                    crate::test_stream::print_run(stream, &TestRun::runtime_error(message, None));
                } else {
                    emsg!("{program} test: error: {message}");
                }
                ExitCode::FAILURE
            };
            let settle_ms = match settle.as_deref().map(crate::remote::parse_settle) {
                None => crate::remote::DEFAULT_SETTLE_MS,
                Some(Ok(ms)) => ms,
                Some(Err(e)) => return refused(e),
            };
            if inspect || coverage {
                return refused(
                    "`--against` cannot be combined with `--inspect` or `--coverage`, which observe the in-process run".to_string(),
                );
            }
            if non_default_env {
                return refused(
                    "`--against` cannot be combined with `--env`: the target runs its own build, so `--env` would be ignored".to_string(),
                );
            }
            match crate::remote::resolve(
                value,
                &input,
                |name| match &dev_command {
                    Some(bynk) if name == crate::remote::DEV_COMMAND_ENV => {
                        Some(bynk.to_string_lossy().into_owned())
                    }
                    _ => std::env::var(name).ok(),
                },
                "starts a local `bynk dev`, and no `bynk` binary was given to start it with (set `BYNK_DEV_COMMAND`, or run `bynk test --against dev`, which supplies one)",
            ) {
                Ok(crate::remote::Against::Run(run)) => {
                    Some(crate::remote::RemoteRun { settle_ms, ..run })
                }
                Ok(crate::remote::Against::StartDev(bynk)) => {
                    return crate::dev_run::run(
                        program,
                        &crate::dev_run::DevRunArgs {
                            input: input.clone(),
                            output: output_root_for(&input, output.as_deref()),
                            json,
                            stream,
                            seed: seed.clone(),
                            filter: crate::test_filter::TestFilter::new(&suite, &case),
                            skip_unsupported,
                            settle: settle.clone(),
                            run_id: crate::remote::fresh_run_id(),
                            bynk,
                            smoke,
                        },
                    );
                }
                Err(refusal) => return refused(refusal.to_string()),
            }
        }
    };
    // #854 DECISION C: `--coverage` requires the `tsc → node` path — the CI-shaped
    // path with real `.js.map`s. `--inspect` is a debug path with no `tsc` (and a
    // different map role), and `--no-run` never launches a process to observe.
    // Reject both up front with an actionable message rather than producing
    // silently-wrong or empty numbers.
    if coverage && inspect {
        return coverage_unsupported(
            program,
            json,
            "`--coverage` cannot be combined with `--inspect` — coverage needs the `tsc → node` run, not the inspector.",
        );
    }
    if coverage && no_run {
        return coverage_unsupported(
            program,
            json,
            "`--coverage` cannot be combined with `--no-run` — there is no run to measure.",
        );
    }
    // v0.127 (editor-currency slice 6): the per-case run filter, #2273: now a set
    // of cases and suites. An empty value is dropped, so an empty `--case` is
    // still unset (run all) rather than "match the empty name".
    let filter = crate::test_filter::TestFilter::new(&suite, &case).partial(partial_selection);
    // v0.114: the root seed for generative `property` tests, threaded to the
    // runner via `BYNK_TEST_SEED` (bare hex). An unparseable value is dropped
    // with a warning so a run still proceeds with a fresh seed.
    let seed_hex = match seed.as_deref() {
        Some(raw) => match normalise_seed(raw) {
            Some(hex) => Some(hex),
            None => {
                if !json {
                    emsg!(
                        "{program} test: warning: ignoring --seed `{raw}` (not a hex value like 0x5f3a)"
                    );
                }
                None
            }
        },
        None => None,
    };
    let output_root = output_root_for(&input, output.as_deref());
    if !input.is_dir() {
        emsg!(
            "{program} test: error: input `{}` must be a project directory containing `.bynk` files",
            input.display()
        );
        return ExitCode::FAILURE;
    }
    // v0.9.1: rooting strategy (#46: shared with check/compile via
    // `project_options`) — a `bynk.toml` or `src/` subdir selects split-paths
    // mode (sources under `[paths] src`, tests under `[paths] tests`); else the
    // legacy single-tree where `<input>` is both the source and tests root.
    // `--inspect` compiles a debug build: `.ts` import specifiers so the emitted
    // entry runs directly under Node's strip-only type-stripping (slice 2), where
    // slice 1's source maps apply unchanged. A normal run keeps `.js` specifiers
    // for the `tsc → node` path.
    let options = {
        // v0.115: `test` compiles the dev/test profile — the function
        // contract call-site guard is emitted (DECISION J). `compile`
        // leaves it off, so contract checks never reach production.
        // #2078: reconcile events against the committed `bynk.schema.lock`,
        // read-only — a non-additive change fails `test` as it fails a
        // build, and `out.schema_lock` is never written back.
        let o = match test_build_options(&input, &env) {
            Ok(o) => match with_overlays(o, &input, mutant_overlay, overlay) {
                Ok(o) => o,
                Err(e) => return fail_run(program, json, stream, e),
            },
            Err(e) => return fail_run(program, json, stream, e),
        };
        // #2138: a remote run emits only the `system` suites, driven at
        // the target's URLs.
        let o = o.remote_tests(remote.as_ref().map(|run| crate::project::RemoteTests {
            skip_unsupported,
            vars: run.vars.clone(),
            secrets: run.secrets.clone(),
            dev: run.dev_env.is_some(),
            only_env: run.dev_env.clone(),
        }));
        if inspect {
            o.import_ext(ImportExt::Ts)
        } else {
            o
        }
    };
    // #2658: a smoke run builds the synthesised suites in place of the
    // project's own. Against a named target only `GET` routes are called
    // unless `--smoke-unsafe`; in process and against `dev` every route is.
    let mut smoke_skips: Vec<(String, crate::project::RemoteSkip)> = Vec::new();
    let options = if smoke {
        let methods = match remote.as_ref() {
            Some(run) if run.dev_env.is_none() && !smoke_unsafe => crate::smoke::Methods::SafeOnly,
            _ => crate::smoke::Methods::All,
        };
        // One `--against dev` group's run: the run that started it reported.
        let report = std::env::var_os(crate::remote::DEV_URLS_ENV).is_none();
        match crate::smoke::prepare(program, options, methods, json, stream, report && !print) {
            Ok(mut prepared) => {
                if print {
                    print!("{}", prepared.smoke.print(&input));
                    return ExitCode::SUCCESS;
                }
                smoke_skips = prepared.smoke.remote_skips();
                prepared.options
            }
            Err(code) => return code,
        }
    } else {
        options
    };
    let out = match crate::project::compile_project(&options) {
        Ok(out) => out,
        Err(failure) => {
            if json {
                crate::test_stream::print_run(
                    stream,
                    &TestRun::compile_error(crate::project_failure_short_lines(&failure)),
                );
            } else {
                crate::print_project_failure(&failure);
            }
            return ExitCode::FAILURE;
        }
    };
    // #2461: a fenced `bynk` example in a doc comment is checked as a `case` in
    // a synthetic suite on its unit. Only once the project itself compiles, so
    // an example is never blamed for an error elsewhere; a failing example
    // fails the run before anything is emitted or run. An example marked
    // `bynk test` is then compiled in and run like any other case.
    let mut out = out;
    let mut doc_aliases: Vec<(String, String)> = Vec::new();
    // A remote run builds only the `system` suites, and a smoke run only the
    // smoke, so neither has doc examples.
    if remote.is_none()
        && !smoke
        && let Some(sources) = &options.sources
    {
        let docs = crate::doc_examples::DocExamples::collect(sources);
        if !docs.is_empty() {
            let mut errors = Vec::new();
            let mut checked = None;
            if docs.has_base() {
                let check = crate::project::check_project(
                    &options.clone().sources(docs.check_overlay(sources)),
                );
                errors.extend(docs.remap(check.errors));
                checked = Some((check.snapshots, check.display_root));
            }
            // A declaration fence in a context is checked in a copy of it,
            // one project check per layer of copies.
            for layer in 0..docs.layer_count() {
                let check = crate::project::check_project(
                    &options.clone().sources(docs.layer_overlay(layer, sources)),
                );
                errors.extend(docs.remap_layer(layer, check.errors));
                checked = Some((check.snapshots, check.display_root));
            }
            let (snapshots, display_root) = checked.expect("a check ran");
            if !errors.is_empty() {
                let failure = crate::project::ProjectFailure {
                    errors,
                    snapshots,
                    display_root,
                };
                if json {
                    crate::test_stream::print_run(
                        stream,
                        &TestRun::compile_error(crate::project_failure_short_lines(&failure)),
                    );
                } else {
                    crate::print_project_failure(&failure);
                }
                return ExitCode::FAILURE;
            }
            if docs.has_runnable() {
                out = match crate::project::compile_project(
                    &options.clone().sources(docs.run_overlay(sources)),
                ) {
                    Ok(out) => out,
                    Err(failure) => {
                        if json {
                            crate::test_stream::print_run(
                                stream,
                                &TestRun::compile_error(crate::project_failure_short_lines(
                                    &failure,
                                )),
                            );
                        } else {
                            crate::print_project_failure(&failure);
                        }
                        return ExitCode::FAILURE;
                    }
                };
                doc_aliases = docs.run_aliases();
                // A doc test's location is the real file's, line and column.
                for case in out.discovered.iter_mut().flat_map(|s| s.cases.iter_mut()) {
                    if let Some(loc) = case.location.as_mut() {
                        // The synthetic file is where a doc example's case lives.
                        case.doc = crate::doc_examples::is_synthetic_path(&loc.path, &doc_aliases);
                        loc.path = crate::doc_examples::apply_aliases(&loc.path, &doc_aliases)
                            .into_owned();
                    }
                }
            }
        }
    }
    // v0.67: `--no-run --format json` is pure discovery — render the suite/case
    // manifest the compile retained and stop. No TS is written, no `tsc`/`node`
    // runs, and the integration workers re-compile below is skipped (the manifest
    // already carries integration suites from the compile above). A compile
    // failure took the `compile`-error path above, exactly as a run would.
    if no_run && json {
        let suites = discovery_suites(&out);
        if suites.is_empty() && require_tests {
            return report_no_tests(program, &input, true, stream, true);
        }
        crate::test_stream::print_run(stream, &TestRun::discovered(suites));
        return ExitCode::SUCCESS;
    }
    // #2842: the project's snapshots for this run. A remote or smoke run builds
    // only some of the suites, so it neither compares nor reports them.
    let snapshot_run = if smoke || remote.is_some() {
        None
    } else {
        let stored = bynk_project::snapshots::read_snapshot_files(&input).unwrap_or_default();
        crate::snapshots::SnapshotRun::new(
            update_snapshots,
            &input,
            out.snapshot_files.clone(),
            stored,
        )
    };
    // #2138: the cases the remote build skipped, and the target, named before
    // the first request.
    if let Some(run) = remote.as_mut() {
        run.skipped = out
            .discovered
            .iter()
            .flat_map(|s| s.skipped.iter().map(|k| (s.name.clone(), k.clone())))
            .collect();
        eprint!("{program} test: {}", run.banner());
        if !json {
            for (suite, skip) in run
                .skipped
                .iter()
                .filter(|(suite, skip)| filter.selects(suite, &skip.case))
            {
                eprintln!(
                    "{program} test: skipped `{suite}` case \"{}\" [{}]: {}",
                    skip.case, skip.code, skip.reason
                );
            }
        }
        // The smoke's skips were reported when they were decided.
        run.skipped.append(&mut smoke_skips);
    }

    // Write every artefact to disk under the output root.
    let mut wrote_any_test = false;
    let mut has_integration = false;
    for (path, doc) in &out.artefacts.docs {
        // Map-aware write (slice 2): carries the `.ts.map` siblings + trailers so
        // a debug run (`--inspect`) can resolve `.bynk` breakpoints. Harmless for a
        // normal run, which transpiles via `tsc` and ignores the trailer.
        if let Err(e) = crate::write_document(path, doc, &out.artefacts.docs, &output_root) {
            emsg!(
                "{program} test: error: could not write `{}`: {e}",
                output_root.join(path).display()
            );
            return ExitCode::FAILURE;
        }
        let rel = path.to_string_lossy();
        if rel.starts_with("tests/") {
            wrote_any_test = true;
        }
        if rel.starts_with("tests/integration_") {
            has_integration = true;
        }
        has_integration |= imports_wire_codecs(&rel, &output_root.join(path));
    }

    // v0.16: integration tests stand their participants up as real Workers, so
    // they import the workers-mode output (`workers/**`) and the serialise/
    // deserialise helpers the workers commons emit. The bundle compile above
    // does not produce those, so run a second compile in workers mode and
    // overlay everything except the `tests/` tree (whose unit modules import
    // the bundle output). The workers commons are a strict superset of the
    // bundle ones, so overwriting them is safe for the bundle code too.
    let mut workers_modules = None;
    if has_integration {
        // v0.115/slice 2: reuse `options` (not a fresh `project_options(&input)`)
        // so this second compile keeps `contracts(true)` and, under `--inspect`,
        // `import_ext(Ts)` — a from-scratch rebuild silently dropped both.
        let workers_out =
            crate::project::compile_project(&options.clone().target(BuildTarget::Workers));
        let workers_out = match workers_out {
            Ok(o) => o,
            Err(failure) => {
                if json {
                    crate::test_stream::print_run(
                        stream,
                        &TestRun::compile_error(crate::project_failure_short_lines(&failure)),
                    );
                } else {
                    crate::print_project_failure(&failure);
                }
                return ExitCode::FAILURE;
            }
        };
        for (path, doc) in &workers_out.artefacts.docs {
            if path.to_string_lossy().starts_with("tests/") {
                continue;
            }
            if let Err(e) =
                crate::write_document(path, doc, &workers_out.artefacts.docs, &output_root)
            {
                emsg!(
                    "{program} test: error: could not write `{}`: {e}",
                    output_root.join(path).display()
                );
                return ExitCode::FAILURE;
            }
        }
        workers_modules = Some(workers_out.artefacts);
    }

    if let Err(code) = finish_output(program, &output_root, &out, workers_modules.as_ref()) {
        return code;
    }

    if !wrote_any_test {
        return report_no_tests(program, &input, require_tests, stream, json);
    }

    let main_ts = output_root.join("tests").join("main.ts");
    if no_run {
        // Rich `--no-run` is the CI emit helper: write the runner modules and
        // report where they landed. (JSON `--no-run` already returned above with
        // the discovery document — it never reaches here.)
        emsg!("{program} test: tests emitted to {}", main_ts.display());
        return ExitCode::SUCCESS;
    }

    // Slice 2 (ADR 0104): launch the emitted `.ts` test entry directly under
    // Node's inspector. No `tsc` — the `.ts` runs under line-preserving
    // type-stripping, so the source maps written above resolve `.bynk`
    // breakpoints. Node prints its inspector URL; a debugger attaches there.
    if inspect {
        return run_inspect(program, &main_ts, seed_hex.as_deref(), &filter, smoke);
    }

    let tsconfig = output_root.join("tsconfig.json");
    // #854: coverage needs tsc's `.js.map`s (remap hop 1). Overwrite the default
    // tsconfig the compile wrote with the `sourceMap: true` variant, kept
    // coverage-only so a normal test run / deployment build ships no maps.
    if coverage
        && let Err(e) = std::fs::write(
            &tsconfig,
            bynk_emit::emitter::emit_tsconfig_with_source_maps(),
        )
    {
        return coverage_unsupported(
            program,
            json,
            format!("could not enable source maps for coverage: {e}"),
        );
    }
    // Preferred: `tsc -p out/tsconfig.json` → `node out/out-js/tests/main.js`.
    // tsc gives us full type-checking before execution and matches what a
    // production deployment build would do. If tsc is missing, fall back to
    // tsx, which compiles-and-runs in one step. We also try npx-mediated
    // variants so a developer with `npm` available doesn't need a global
    // install. If nothing works, emit an actionable error message.
    // #4159: inside the output root, so a run's JavaScript is private to it and two
    // runs whose `--output`s share a parent cannot clobber each other.
    let out_js_root = output_root.join("out-js");
    let main_js = out_js_root.join("tests").join("main.js");

    // #2146: tsc emits ES modules (the compile writes `out/package.json`
    // declaring `"type": "module"`, which the emitted tsconfig's `module:
    // NodeNext` follows, #2148). Since #4159 `out-js` is under `out/`, so that
    // scope already covers it; the marker is kept so the tree still runs as ES
    // modules if it is moved. The `out/` tree is left as the compiler wrote it.
    let prepared = write_esm_marker(&out_js_root).map_err(|e| {
        let marker = out_js_root.join("package.json");
        format!("could not write {}: {e}", marker.display())
    });
    if let Err(msg) =
        prepared.and_then(|()| provision_npm(&input, &output_root, &out_js_root, no_install))
    {
        return fail_run(program, json, stream, msg);
    }

    // Try a sequence of (program, prefix args) tsc invocations. In JSON mode the
    // tsc step is captured so its output never reaches stdout (the document is
    // the only thing on stdout); a tsc failure on the emitted TS is a
    // toolchain/internal problem, surfaced as a `runtime` error.
    // #1672: the `npx` fallback provisions the TypeScript major the output is
    // verified against and users get, not an older pin.
    let manager = crate::npm_install::system_tool_manager(&input);
    let mut start_failures: Vec<String> = Vec::new();
    let tsc_runners = crate::tools::Ladder::tsc(manager);
    for rung in tsc_runners.rungs() {
        let mut cmd = rung.command();
        // `--pretty false`: the plain `file(line,col): error TSn:` records
        // `tsc_report` parses, whatever the terminal.
        cmd.arg("-p").arg(&tsconfig).args(["--pretty", "false"]);
        // Captured in both modes (#3068): a failure is reported as a Bynk
        // diagnostic where the output parses, else as the raw text, as before.
        let tsc_ok = match cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).output() {
            Ok(o) if o.status.success() => true,
            Ok(o) => {
                // tsc writes its diagnostics to *stdout*.
                let mut detail = String::from_utf8_lossy(&o.stdout).into_owned();
                let err_text = String::from_utf8_lossy(&o.stderr);
                if !err_text.trim().is_empty() {
                    if !detail.is_empty() {
                        detail.push('\n');
                    }
                    detail.push_str(&err_text);
                }
                let failure = crate::tsc_report::diagnose(
                    &detail,
                    &output_root,
                    &out.snapshots,
                    &out.display_root,
                );
                if json {
                    let run = match &failure {
                        Some(f) => {
                            TestRun::codegen_error(crate::project_failure_short_lines(f), detail)
                        }
                        None => TestRun::runtime_error(
                            "tsc rejected the generated TypeScript",
                            Some(detail),
                        ),
                    };
                    crate::test_stream::print_run(stream, &run);
                } else {
                    match &failure {
                        Some(f) => crate::print_project_failure(f),
                        None => eprint!("{detail}"),
                    }
                    emsg!(
                        "{program} test: error: tsc reported errors against {}",
                        tsconfig.display()
                    );
                }
                return ExitCode::FAILURE;
            }
            Err(e) => {
                start_failures.push(rung.start_failure(&e));
                continue;
            }
        };
        if tsc_ok {
            let mut node_cmd = crate::tools::node_command();
            node_cmd.arg(&main_js);
            if smoke {
                node_cmd.env(crate::smoke::STRICT_WIRE_ENV, "1");
            }
            if let Some(file) = &declared_statuses {
                node_cmd.env(crate::smoke::DECLARED_ENV, file);
            }
            // #854: the coverage path owns the node launch (it sets
            // `NODE_V8_COVERAGE` and reads the result back), so it does not go
            // through `finish_runner`.
            if coverage {
                return run_with_coverage(
                    program,
                    node_cmd,
                    json,
                    seed_hex.as_deref(),
                    &filter,
                    &out_js_root,
                    &output_root,
                    &input,
                    &out.discovered,
                );
            }
            return match finish_runner(
                program,
                node_cmd,
                format,
                seed_hex.as_deref(),
                &filter,
                remote.as_ref(),
                &smoke_skips,
                &out.discovered,
                &doc_aliases,
                snapshot_run.as_ref(),
                run_timeout,
            ) {
                Ok(code) => code,
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                    return report_timeout(program, json, stream, &e);
                }
                Err(e) => {
                    if json {
                        crate::test_stream::print_run(
                            stream,
                            &TestRun::runtime_error(format!("could not run node: {e}"), None),
                        );
                    } else {
                        emsg!(
                            "{program} test: error: tsc succeeded but `node {}` failed: {e}",
                            main_js.display()
                        );
                    }
                    ExitCode::FAILURE
                }
            };
        }
    }

    // #854 DECISION C: with `--coverage`, the `tsc → node` path is required — do
    // not silently fall through to `tsx`, whose on-the-fly transform muddies
    // which map applies. Fail clearly instead.
    if coverage {
        // #1761 review: a `tsc` that is installed but won't start is reported as
        // such here too, not as missing.
        if !start_failures.is_empty() {
            return report_start_failures(program, json, stream, &start_failures, true, manager);
        }
        return coverage_unsupported(
            program,
            json,
            "`--coverage` requires `tsc` and `node` on PATH (the CI-shaped path with `.js.map`s); the `tsx` fallback is not supported for coverage.",
        );
    }

    // tsx fallback chain.
    let tsx_runners = crate::tools::Ladder::tsx(manager);
    for rung in tsx_runners.rungs() {
        let mut cmd = rung.command();
        cmd.arg(&main_ts);
        if smoke {
            cmd.env(crate::smoke::STRICT_WIRE_ENV, "1");
        }
        if let Some(file) = &declared_statuses {
            cmd.env(crate::smoke::DECLARED_ENV, file);
        }
        match finish_runner(
            program,
            cmd,
            format,
            seed_hex.as_deref(),
            &filter,
            remote.as_ref(),
            &smoke_skips,
            &out.discovered,
            &doc_aliases,
            snapshot_run.as_ref(),
            run_timeout,
        ) {
            Ok(code) => return code,
            // A run that outlived its timeout is not a runner that failed to
            // start: it must not be tried again with the next runner.
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                return report_timeout(program, json, stream, &e);
            }
            Err(e) => start_failures.push(rung.start_failure(&e)),
        }
    }

    if !start_failures.is_empty() {
        return report_start_failures(program, json, stream, &start_failures, false, manager);
    }

    if json {
        crate::test_stream::print_run(
            stream,
            &TestRun::runtime_error(
                "no test runner found: requires `tsc` (with Node.js) or `tsx` on PATH",
                None,
            ),
        );
    } else {
        emsg!(
            "{program} test: error: requires either `tsc` (with Node.js) or `tsx` on PATH. \
             Install one of:\n{}",
            install_advice(manager, false)
        );
    }
    ExitCode::FAILURE
}

/// The last writes of a test run's output, once its documents are on disk:
/// the WebAssembly modules, then the pruning of what this run did not write.
///
/// #2321: the WebAssembly modules adapter bindings include, with the Node form
/// of each loader (after every document write, which restores the Workers
/// form). `workers` is the integration run's Workers compile, whose `tests/`
/// tree was not written.
///
/// #3748: what an earlier build left in the output root (a Workers build's
/// `workers/` tree, say) is pruned, as `bynk build` prunes, before `tsc`
/// checks every `.ts` under it against this run's modules.
fn finish_output(
    program: &str,
    output_root: &Path,
    out: &ProjectOutput,
    workers: Option<&bynk_emit::emit_model::Artefacts>,
) -> Result<(), ExitCode> {
    let mut written: std::collections::HashSet<PathBuf> = out
        .artefacts
        .docs
        .keys()
        .chain(out.artefacts.modules.keys())
        .cloned()
        .collect();
    for modules in [Some(&out.artefacts.modules), workers.map(|w| &w.modules)]
        .into_iter()
        .flatten()
    {
        if let Err(e) = crate::write_modules_for_node(modules, output_root) {
            emsg!("{program} test: error: could not write a WebAssembly module: {e}");
            return Err(ExitCode::FAILURE);
        }
    }
    if let Some(workers) = workers {
        written.extend(
            workers
                .docs
                .keys()
                .filter(|path| !path.to_string_lossy().starts_with("tests/"))
                .chain(workers.modules.keys())
                .cloned(),
        );
    }
    crate::output::prune_output_except(output_root, &written).map_err(|e| {
        emsg!(
            "{program} test: error: could not remove stale output from `{}`: {e}",
            output_root.display()
        );
        ExitCode::FAILURE
    })
}

/// #3087: the project declares no tests. By default a warning and exit 0 (a
/// library or a fresh project runs `bynk test` before it has tests); under
/// `--require-tests` an error, `error.kind == "no_tests"` in JSON, and exit 1.
fn report_no_tests(
    program: &str,
    input: &Path,
    require_tests: bool,
    stream: bool,
    json: bool,
) -> ExitCode {
    if json {
        let run = if require_tests {
            TestRun::no_tests_error(format!("no tests found in {}", input.display()))
        } else {
            empty_run()
        };
        crate::test_stream::print_run(stream, &run);
    } else if require_tests {
        emsg!(
            "{program} test: error: no tests found in {}",
            input.display()
        );
    } else {
        emsg!(
            "{program} test: warning: no tests found in {}",
            input.display()
        );
    }
    if require_tests {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// The options a `bynk test` build starts from, before overlays: the project's, the read-only
/// event-schema registry, the `dev` profile's contracts, the stored snapshots, and (#3945) the
/// type-argument marker on generic capability calls that tells a `stub Cap.op[T]` its calls.
fn test_build_options(
    input: &Path,
    environment: &str,
) -> Result<crate::project::CompileOptions, String> {
    // #2078: reconcile events against the committed `bynk.schema.lock`, read-only — a
    // non-additive change fails `test` as it fails a build, and it is never written back.
    let o = crate::try_project_options(input)
        .map_err(|e| e.to_string())?
        .schema_registry(crate::schema_lock::read_only(input)?)
        // #3107: the `dev` profile, so `[profile.dev] contracts = false` turns the guard off for
        // a test run; on by default.
        .contracts(crate::project_contracts(input, crate::CliProfile::Dev)?)
        .typed_capability_calls(true)
        // #3941: `--env` selects whose `env(…)` values the build resolves.
        .environment(environment);
    // #2842: the stored snapshots, inlined into the test modules.
    let files = bynk_project::snapshots::read_snapshot_files(input)
        .map_err(|e| format!("could not read `snapshots/`: {e}"))?;
    Ok(o.snapshot_files(files))
}

/// The build's options with the run's in-memory sources laid over the project's:
/// a mutant's one file (#3069), and a caller's buffers and synthetic files, as
/// `--sources-stdin` does for `compile` (#3585).
fn with_overlays(
    mut options: crate::project::CompileOptions,
    input: &Path,
    mutant: Option<(PathBuf, String)>,
    overlay: Option<std::collections::HashMap<PathBuf, String>>,
) -> Result<crate::project::CompileOptions, String> {
    if let Some((path, text)) = mutant {
        options
            .sources
            .get_or_insert_with(Default::default)
            .insert(path, text);
    }
    match overlay {
        Some(overlay) => {
            crate::source_overlay::apply_overlay(options, input, overlay).map_err(|e| e.to_string())
        }
        None => Ok(options),
    }
}

/// #3069: the test process outlived `run_timeout` and was killed. Reported as
/// its own error kind, `"timeout"`, so a caller never reads it from a message.
fn report_timeout(program: &str, json: bool, stream: bool, e: &std::io::Error) -> ExitCode {
    if json {
        crate::test_stream::print_run(stream, &TestRun::timeout_error(e.to_string()));
    } else {
        emsg!("{program} test: error: the run {e}");
    }
    ExitCode::FAILURE
}

/// #1758: the run found runners but none would start. Each failure names the
/// resolved path and the error. In rich mode the install advice follows, since
/// installing another runner is often the fix for a broken one. `coverage`
/// limits that advice to `tsc`, the only runner `--coverage` accepts.
fn report_start_failures(
    program: &str,
    json: bool,
    stream: bool,
    failures: &[String],
    coverage: bool,
    manager: PackageManager,
) -> ExitCode {
    if json {
        crate::test_stream::print_run(
            stream,
            &TestRun::runtime_error("no test runner could be started", Some(failures.join("\n"))),
        );
    } else {
        emsg!("{program} test: error: no test runner could be started:");
        for failure in failures {
            eprintln!("  - {failure}");
        }
        eprintln!("Or install another:\n{}", install_advice(manager, coverage));
    }
    ExitCode::FAILURE
}

/// The install advice for a missing or broken runner, one indented line each.
/// With `coverage`, only `tsc`, since `--coverage` doesn't accept `tsx`.
fn install_advice(manager: PackageManager, coverage: bool) -> String {
    let tsc = format!(
        "  - `{}` (provides tsc, which type-checks; requires Node.js to run output)",
        manager.global_install(&crate::tools::pins::typescript_spec())
    );
    if coverage {
        return tsc;
    }
    // A manager with no runner (Yarn classic) points at the `npx` it falls back to.
    let runner = manager.runner_label().unwrap_or("npx");
    format!(
        "{tsc}\n  - `{}` (runs TypeScript in one step, without type-checking)\n  Or run inside a project where `{runner} tsc` / `{runner} tsx` resolves.",
        manager.global_install(crate::tools::pins::TSX_SPEC)
    )
}

/// A normal run with no suites — the JSON-mode document for a project with no
/// tests, or `--no-run`.
fn empty_run() -> TestRun {
    TestRun::empty()
}

/// v0.67: map the compile's retained test manifest into discovery [`Suite`]s for
/// the `--no-run --format json` document. Each case is `outcome: "discovered"`,
/// carrying its declaration `location` (when known) for editor click-through.
fn discovery_suites(out: &ProjectOutput) -> Vec<Suite> {
    out.discovered
        .iter()
        .map(|s| Suite {
            name: s.name.clone(),
            kind: s.kind.to_string(),
            cases: s
                .cases
                .iter()
                .map(|c| Case {
                    name: c.name.clone(),
                    outcome: "discovered".to_string(),
                    message: None,
                    location: c.location.as_ref().map(|l| Location {
                        path: l.path.clone(),
                        line: l.line,
                        col: l.col,
                    }),
                    retries: None,
                    detached_failures: None,
                    tier: c.tier.map(str::to_string),
                    kind: c.generative.map(str::to_string),
                    seed: None,
                    counterexample: None,
                    violation: None,
                    refusals: None,
                    origin: c.doc.then(|| "doc".to_string()),
                    warnings: None,
                    actual: None,
                    duration_ms: None,
                })
                .collect(),
        })
        .collect()
}

/// Execute the built runner command and produce its exit code. In JSON mode the
/// runner's stdout (NDJSON) and stderr are captured, folded into the pinned
/// document, and printed; in NDJSON mode each event is forwarded as the runner
/// writes it ([`crate::test_stream`]); otherwise the human ✓ / ✗ output goes
/// to the terminal: inherited straight through when nothing needs changing,
/// and forwarded line by line ([`run_aliased`]) when a doc test's name needs
/// rewriting, a snapshot report needs taking out, or `--color` colours it.
/// Forwarded, the runner's stdout is a pipe, so it is given `FORCE_COLOR=1`
/// to keep Node's own colour, and its stdout and stderr are forwarded
/// separately, so a test's own `console.error` may land a line early or late
/// among the ✓ / ✗ lines. Either way the **exit code follows the runner's own
/// process status**, so a mid-run crash (a complete NDJSON prefix but no
/// `run-end`) is never reported as success.
#[allow(clippy::too_many_arguments)]
fn finish_runner(
    program: &str,
    mut cmd: ProcCommand,
    format: TestFormat,
    seed_hex: Option<&str>,
    filter: &crate::test_filter::TestFilter,
    remote: Option<&crate::remote::RemoteRun>,
    // #2658: an in-process smoke run's skips (a remote run's are on `remote`).
    local_skips: &[(String, crate::project::RemoteSkip)],
    discovered: &[crate::project::DiscoveredSuite],
    aliases: &[(String, String)],
    // #2842: the project's snapshots, when the run reports them.
    snapshots: Option<&crate::snapshots::SnapshotRun>,
    // #3069: kill the process after this long (a mutant that never ends).
    timeout: Option<std::time::Duration>,
) -> std::io::Result<ExitCode> {
    if let Some(hex) = seed_hex {
        cmd.env(env_protocol::TEST_SEED, hex);
    }
    // #2138: the remote harness reads each Worker's URL from here; the
    // target's secrets are already in the inherited environment.
    if let Some(run) = remote {
        cmd.env(env_protocol::TEST_TARGETS, run.targets_json());
        cmd.env(crate::remote::SECRETS_ENV, run.secrets_json());
        cmd.env(env_protocol::TEST_SETTLE_MS, run.settle_ms.to_string());
        // #2138: the run's own `run.id`, always set, so a value left in the
        // environment never makes two runs share one.
        cmd.env(crate::remote::RUN_ID_ENV, &run.run_id);
    }
    // The skipped cases the filter selects are not in the build, so the runner
    // is told they exist, and the document lists only those.
    let selected_skips: Vec<&(String, crate::project::RemoteSkip)> = remote
        .map_or(local_skips, |run| run.skipped.as_slice())
        .iter()
        .filter(|(suite, skip)| filter.selects(suite, &skip.case))
        .collect();
    filter
        .clone()
        .with_skipped(
            selected_skips
                .iter()
                .map(|(suite, skip)| (suite.as_str(), skip.case.as_str())),
        )
        .apply(program, &mut cmd);
    if let Some(run) = snapshots {
        if run.update {
            cmd.env(crate::snapshots::UPDATE_ENV, "1");
        }
        if format == TestFormat::Rich {
            cmd.env(crate::snapshots::REPORT_ENV, "1");
        }
    }
    if format == TestFormat::Ndjson {
        // #2267: forward each event as the runner writes it.
        cmd.env(env_protocol::TEST_FORMAT, "ndjson");
        let mut events = crate::test_stream::Stream::new(crate::test_stream::StreamContext {
            discovered,
            skipped: selected_skips
                .iter()
                .map(|(suite, k)| (suite.clone(), k.case.clone(), k.reason.clone()))
                .collect(),
            transport: remote.map(crate::remote::RemoteRun::transport),
            snapshots,
        });
        let status =
            crate::test_stream::forward(cmd, &mut events, &mut std::io::stdout().lock(), aliases)?;
        for warning in events.warnings() {
            crate::colour::eprintln(&warning.line(program));
        }
        // #2842: the files are written once the run is over, and only if the
        // runner got as far as its report.
        if let Some(run) = snapshots
            && let Some(report) = run.report_for(events.snapshot_report())
            && let Err(e) = run.settle(&report)
        {
            emsg!("{program} test: error: could not update snapshots: {e}");
            return Ok(ExitCode::FAILURE);
        }
        events.unmatched().report(program);
        return Ok(exit_from(status.success() && events.ended()));
    }
    if format == TestFormat::Json {
        cmd.env(env_protocol::TEST_FORMAT, "ndjson");
        let out = output_within(cmd.stdout(Stdio::piped()).stderr(Stdio::piped()), timeout)?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = crate::doc_examples::apply_aliases(&stdout, aliases);
        let stderr = crate::doc_examples::apply_aliases(&stderr, aliases);
        let parsed = crate::test_json::parse_ndjson(&stdout);
        let unmatched = parsed.unmatched.clone();
        let snapshot_report = parsed.snapshots.clone();
        let mut doc = parsed.into_document(&stderr).with_tiers(discovered);
        // #2842: counts in the document; the files are written as the report says.
        let mut settle_failed = None;
        if let Some(run) = snapshots {
            let counts = match run.report_for(snapshot_report.as_ref()) {
                Some(report) => match run.settle(&report) {
                    Ok(counts) => counts,
                    Err(e) => {
                        settle_failed = Some(e);
                        run.counts(Some(&report))
                    }
                },
                None => run.counts(None),
            };
            doc = doc.with_snapshots(Some(counts));
        }
        let skipped: Vec<(String, String, String)> = selected_skips
            .iter()
            .map(|(suite, k)| (suite.clone(), k.case.clone(), k.reason.clone()))
            .collect();
        doc = match remote {
            Some(run) => doc.with_remote(run.transport(), &skipped),
            None => doc.with_skips(&skipped),
        };
        crate::test_stream::print_text(&doc.render());
        for warning in doc.warnings() {
            crate::colour::eprintln(&warning.line(program));
        }
        unmatched.report(program);
        if let Some(e) = settle_failed {
            emsg!("{program} test: error: could not update snapshots: {e}");
            return Ok(ExitCode::FAILURE);
        }
        Ok(exit_from_document(out.status.success(), &doc))
    } else if aliases.is_empty() && snapshots.is_none() && !crate::colour::stdout() {
        let status = cmd
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()?;
        Ok(exit_from(status.success()))
    } else {
        // #2461: a doc test's output names the real file, not the synthetic
        // one it was compiled from, so the lines are rewritten on the way.
        // #2842: and the snapshot report line is taken out of the output.
        // And with colour on, the runner's plain lines are coloured.
        let (status, report) = run_aliased(cmd, aliases, crate::colour::stdout())?;
        if let Some(run) = snapshots {
            let counts = match run.report_for(report.as_ref()) {
                Some(report) => match run.settle(&report) {
                    Ok(counts) => counts,
                    Err(e) => {
                        emsg!("{program} test: error: could not update snapshots: {e}");
                        return Ok(ExitCode::FAILURE);
                    }
                },
                None => run.counts(None),
            };
            if let Some(line) = run.summary_line(counts) {
                println!("{line}");
            }
        }
        Ok(exit_from(status.success()))
    }
}

/// Kill `child` and everything it started: its process group on Unix, its
/// process tree through `taskkill /T` on Windows.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // SAFETY: `killpg` takes plain integers; the child leads its own group
        // (`process_group(0)` before spawn), so the group id is its pid.
        unsafe {
            libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        let _ = ProcCommand::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Wait for `child` to end, or until `deadline`, whichever the loop sees first, and kill it (and
/// reap it) at the deadline. `None` is a timeout.
///
/// #5164: the deadline is looked at before the child, so one that has passed is decisive: a child
/// that ended after it, but before the loop first looked, is still a timeout. Looking at the child
/// first made a zero timeout depend on how fast the child ended against how soon this ran.
fn wait_until(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
) -> std::io::Result<Option<std::process::ExitStatus>> {
    loop {
        if std::time::Instant::now() >= deadline {
            kill_tree(child);
            // Reaped here, so a child that had already ended is not left a zombie.
            let _ = child.wait();
            return Ok(None);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// `cmd.output()`, except that a process still running after `timeout` is
/// killed and the call fails with [`std::io::ErrorKind::TimedOut`] (#3069).
/// `cmd`'s stdout and stderr must be piped.
fn output_within(
    cmd: &mut ProcCommand,
    timeout: Option<std::time::Duration>,
) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    let Some(timeout) = timeout else {
        return cmd.output();
    };
    // The runner may start children of its own (`tsx` and `npx` start `node`;
    // `bynk dev` starts workers) that hold the output pipes open: put the run
    // in its own process group so the kill below reaches them all.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(cmd, 0);
    let mut child = cmd.spawn()?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out_reader = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err_reader = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let status = wait_until(&mut child, std::time::Instant::now() + timeout)?;
    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    match status {
        Some(status) => Ok(std::process::Output {
            status,
            stdout,
            stderr,
        }),
        None => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("timed out after {}s", timeout.as_secs()),
        )),
    }
}

/// Run `cmd`, forwarding its output line by line with the synthetic file names
/// in `aliases` replaced by the real ones.
fn run_aliased(
    mut cmd: ProcCommand,
    aliases: &[(String, String)],
    colour: bool,
) -> std::io::Result<(std::process::ExitStatus, Option<crate::snapshots::Report>)> {
    use std::io::{BufRead, BufReader, Write};
    // Reads raw bytes a line at a time (as `test_stream::forward` does), so a
    // line that is not UTF-8 is passed on lossily and never ends the reading: a
    // pipe nobody reads fills and stalls the child. A final line with no newline
    // keeps having none.
    fn forward(
        pipe: impl std::io::Read,
        aliases: &[(String, String)],
        mut out: impl Write,
        report: Option<&mut Option<crate::snapshots::Report>>,
        colour: bool,
        stderr: bool,
    ) {
        let mut report = report;
        let mut lines = crate::colour::TestLines::default();
        let mut reader = BufReader::new(pipe);
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            match reader.read_until(b'\n', &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let line = String::from_utf8_lossy(&buffer);
            if stderr && crate::colour::eprint_unmatched_filter(&line) {
                continue;
            }
            // #2842: the runner's snapshot report is for the driver, not the terminal.
            if let Some(found) = report.as_deref_mut()
                && let Some(parsed) = crate::snapshots::Report::from_marked_line(&line)
            {
                *found = Some(parsed);
                continue;
            }
            let line = crate::doc_examples::apply_aliases(&line, aliases);
            let line = if colour {
                lines.paint(&line)
            } else {
                line.into_owned()
            };
            let _ = out.write_all(line.as_bytes());
            let _ = out.flush();
        }
    }
    // Piped, Node can't see the terminal: when we colour, it may too (its
    // `console.log` of an object, say), as it would have, inherited.
    if colour {
        cmd.env_remove("NO_COLOR").env("FORCE_COLOR", "1");
    }
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let stderr_pipe = child.stderr.take();
    let err_aliases = aliases.to_vec();
    let errors = std::thread::spawn(move || {
        if let Some(pipe) = stderr_pipe {
            forward(
                pipe,
                &err_aliases,
                std::io::stderr().lock(),
                None,
                false,
                true,
            );
        }
    });
    let mut report = None;
    if let Some(pipe) = child.stdout.take() {
        forward(
            pipe,
            aliases,
            std::io::stdout().lock(),
            Some(&mut report),
            colour,
            false,
        );
    }
    let status = child.wait()?;
    let _ = errors.join();
    Ok((status, report))
}

fn exit_from(success: bool) -> ExitCode {
    if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// #4000: a JSON document that carries an `error` is an incomplete or failed run
/// (the runner's stream ended with no `run-end`, so a suite's `cases` may be
/// missing), and it must not exit 0 whatever the runner process's own status was.
fn exit_from_document(runner_ok: bool, doc: &TestRun) -> ExitCode {
    exit_from(runner_ok && doc.error.is_none())
}

/// #854: a `--coverage` request that cannot be honoured (unsupported flag combo,
/// no `tsc → node`, or a setup error). In JSON mode it is a `runtime` error so
/// the document stays the only thing on stdout; in rich mode a plain stderr line.
fn coverage_unsupported(program: &str, json: bool, message: impl Into<String>) -> ExitCode {
    let message = message.into();
    if json {
        // `--format ndjson` refuses `--coverage` before this is reachable.
        crate::test_stream::print_run(false, &TestRun::runtime_error(message, None));
    } else {
        emsg!("{program} test --coverage: error: {message}");
    }
    ExitCode::FAILURE
}

/// #854: run the emitted runner under V8 coverage and attribute the result to
/// `.bynk` source. Owns the `node` launch: it points `NODE_V8_COVERAGE` at a
/// scratch dir, runs the suite exactly as [`finish_runner`] would, then remaps
/// the V8 output through the emitted source maps ([`crate::coverage`]). In rich
/// mode the summary table is appended after the human ✓ / ✗ output; in JSON mode
/// the `coverage` block is folded into the pinned document. The **exit code
/// follows the run's own status** — coverage is a report about the run, never a
/// gate on it (a partial or unreadable map degrades the numbers, not the code).
#[allow(clippy::too_many_arguments)]
fn run_with_coverage(
    program: &str,
    mut cmd: ProcCommand,
    json: bool,
    seed_hex: Option<&str>,
    filter: &crate::test_filter::TestFilter,
    out_js_root: &Path,
    out_root: &Path,
    source_root: &Path,
    discovered: &[crate::project::DiscoveredSuite],
) -> ExitCode {
    // A scratch dir beside the build output; cleared first so a prior run's JSON
    // never leaks in. `NODE_V8_COVERAGE` writes one file per process on exit.
    let cov_dir = out_root.join(".v8-coverage");
    let _ = std::fs::remove_dir_all(&cov_dir);
    if let Err(e) = std::fs::create_dir_all(&cov_dir) {
        return coverage_unsupported(
            program,
            json,
            format!("could not create the coverage dir: {e}"),
        );
    }
    cmd.env("NODE_V8_COVERAGE", &cov_dir);
    if let Some(hex) = seed_hex {
        cmd.env(env_protocol::TEST_SEED, hex);
    }
    filter.apply(program, &mut cmd);

    let collect = || {
        crate::coverage::collect_coverage(&cov_dir, out_js_root, out_root, source_root)
            .unwrap_or_default()
    };

    let code = if json {
        cmd.env(env_protocol::TEST_FORMAT, "ndjson");
        let out = match cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).output() {
            Ok(o) => o,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&cov_dir);
                return coverage_unsupported(program, true, format!("could not run node: {e}"));
            }
        };
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let report = collect();
        let parsed = crate::test_json::parse_ndjson(&stdout);
        let unmatched = parsed.unmatched.clone();
        let doc = parsed
            .into_document(&stderr)
            .with_tiers(discovered)
            .with_coverage(&report);
        print!("{}", doc.render());
        for warning in doc.warnings() {
            crate::colour::eprintln(&warning.line(program));
        }
        unmatched.report(program);
        exit_from_document(out.status.success(), &doc)
    } else {
        let colour = crate::colour::stdout();
        let status = if colour {
            run_aliased(cmd, &[], true).map(|(status, _)| status)
        } else {
            cmd.stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
        };
        let status = match status {
            Ok(s) => s,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&cov_dir);
                emsg!("{program} test --coverage: error: could not run node: {e}");
                return ExitCode::FAILURE;
            }
        };
        let report = collect();
        print!("{}", crate::coverage::render_rich(&report, colour));
        exit_from(status.success())
    };
    let _ = std::fs::remove_dir_all(&cov_dir);
    code
}

/// #2146: mark the tsc output tree as ES modules, so Node runs the ESM that tsc
/// emits from the `"type": "module"` output tree (#2148).
fn write_esm_marker(out_js_root: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(out_js_root)?;
    std::fs::write(
        out_js_root.join("package.json"),
        "{\n  \"type\": \"module\"\n}\n",
    )
}

/// Node's default inspector port.
const NODE_INSPECT_PORT: u16 = 9229;

/// The `--inspect-brk` flag for `run_inspect` (#2115). Node's default port,
/// 9229, when it is free, so a debugger that looks there by default (Chrome's
/// `chrome://inspect`) still finds the runner. When something else holds it
/// (another inspected process, a stray `workerd`), plain `--inspect-brk` would
/// print `Starting inspector on 127.0.0.1:9229 failed: address already in use`
/// and run the tests *without* an inspector, so no debugger could attach. Then
/// ask for port 0: Node picks a free one and prints it in the `ws://` URL, which
/// is what attaching clients (the VS Code extension included) read.
fn inspect_brk_arg(default_port_free: bool) -> &'static str {
    if default_port_free {
        "--inspect-brk"
    } else {
        "--inspect-brk=127.0.0.1:0"
    }
}

/// Slice 2 (ADR 0104): launch the emitted `.ts` test entry under Node's inspector
/// and hand off. Node prints its inspector `ws://` URL to stderr and pauses at the
/// first line (`--inspect-brk`) until a JavaScript debugger attaches; breakpoints
/// set in `.bynk` resolve through the emitted source maps. `--experimental-strip-types`
/// runs the `.ts` directly under line-preserving type-stripping (Node ≥ 22.6;
/// unflagged ≥ 23.6) — no `tsc`, so slice 1's `.ts.map` applies to the running file.
fn run_inspect(
    program: &str,
    entry: &Path,
    seed_hex: Option<&str>,
    filter: &crate::test_filter::TestFilter,
    smoke: bool,
) -> ExitCode {
    let Some(mut cmd) = crate::tools::resolved_node_command() else {
        emsg!("{program} test --inspect: error: `node` was not found on PATH");
        return ExitCode::FAILURE;
    };
    emsg!("{program} test --inspect: launching the test runner under Node's inspector.");
    eprintln!("  Attach a JavaScript debugger to the inspector URL below; breakpoints set");
    eprintln!("  in `.bynk` sources resolve through the emitted source maps.");
    eprintln!("  (Requires Node \u{2265} 22.6 for TypeScript type-stripping.)");
    if let Some(hex) = seed_hex {
        cmd.env(env_protocol::TEST_SEED, hex);
    }
    if smoke {
        cmd.env(crate::smoke::STRICT_WIRE_ENV, "1");
    }
    filter.apply(program, &mut cmd);
    let default_free = std::net::TcpListener::bind(("127.0.0.1", NODE_INSPECT_PORT)).is_ok();
    if !default_free {
        eprintln!(
            "  Port {NODE_INSPECT_PORT} is in use, so the inspector takes a free port; use the URL below."
        );
    }
    cmd.arg("--experimental-strip-types")
        .arg(inspect_brk_arg(default_free))
        .arg(entry);
    match cmd
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
    {
        Ok(s) => exit_from(s.success()),
        Err(e) => {
            emsg!("{program} test --inspect: error: could not run node: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod inspect_port_tests {

    use super::inspect_brk_arg;

    #[test]
    fn uses_the_default_port_when_free_and_a_free_port_otherwise() {
        assert_eq!(inspect_brk_arg(true), "--inspect-brk");
        assert_eq!(inspect_brk_arg(false), "--inspect-brk=127.0.0.1:0");
    }
}

#[cfg(test)]
mod exit_from_document_tests {
    use super::*;

    fn exit_for(runner_ok: bool, stdout: &str) -> ExitCode {
        let doc = crate::test_json::parse_ndjson(stdout).into_document("");
        exit_from_document(runner_ok, &doc)
    }

    /// #4000: a runner that exits 0 without ever reaching `run-end` (its output
    /// clobbered or cut short, so a suite's `cases` are missing) is a failed run.
    #[test]
    fn a_stream_that_never_completes_fails_the_run_even_when_the_runner_exits_zero() {
        let failure = ExitCode::FAILURE;
        assert_eq!(exit_for(true, ""), failure);
        assert_eq!(
            exit_for(true, r#"{"type":"suite-begin","name":"s","kind":"system"}"#),
            failure
        );
        let complete = concat!(
            r#"{"type":"suite-begin","name":"s","kind":"system"}"#,
            "\n",
            r#"{"type":"case","name":"c","outcome":"pass"}"#,
            "\n",
            r#"{"type":"run-end","passed":1,"failed":0}"#,
            "\n",
        );
        assert_eq!(exit_for(true, complete), ExitCode::SUCCESS);
        assert_eq!(exit_for(false, complete), failure);
    }
}

#[cfg(test)]
mod output_within_tests {
    use super::*;

    /// #5164: a deadline that has passed is decisive. A child that has already ended when the
    /// loop first looks used to be reported as an ordinary result, so `--mutate-timeout 0` gave a
    /// mutant's own outcome now and then (a loaded machine delays the first look past the run).
    /// The ordering is forced here: the child has ended and is not yet reaped, the deadline has
    /// passed.
    #[cfg(unix)]
    #[test]
    fn an_expired_deadline_is_a_timeout_even_for_a_child_that_has_already_ended() {
        let mut child = ProcCommand::new("true").spawn().unwrap();
        // Ended, and still a zombie: nothing has waited for it.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let status = wait_until(&mut child, std::time::Instant::now()).unwrap();
        assert!(status.is_none(), "an expired deadline is a timeout");
        assert!(
            child.try_wait().unwrap().is_some(),
            "the timed-out child was reaped by the call"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_zero_timeout_is_always_a_timeout() {
        for i in 0..50 {
            let mut cmd = ProcCommand::new("true");
            cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
            let err = output_within(&mut cmd, Some(std::time::Duration::ZERO))
                .expect_err(&format!("iteration {i}: a zero timeout has always expired"));
            assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        }
    }

    #[cfg(unix)]
    #[test]
    fn output_within_kills_a_process_that_outlives_its_timeout() {
        let mut cmd = ProcCommand::new("sleep");
        cmd.arg("30").stdout(Stdio::piped()).stderr(Stdio::piped());
        let started = std::time::Instant::now();
        let err = output_within(&mut cmd, Some(std::time::Duration::from_millis(100)))
            .expect_err("sleep outlives 100ms");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < std::time::Duration::from_secs(10));

        // A grandchild that holds the pipes open must not outlast the kill.
        let mut tree = ProcCommand::new("sh");
        tree.args(["-c", "sleep 30 & wait"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let started = std::time::Instant::now();
        let err = output_within(&mut tree, Some(std::time::Duration::from_millis(200)))
            .expect_err("the shell outlives 200ms");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the grandchild was killed with its parent"
        );

        let mut quick = ProcCommand::new("echo");
        quick
            .arg("hi")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = output_within(&mut quick, Some(std::time::Duration::from_secs(30))).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hi");
    }

    /// #3086: the Windows path of `kill_tree` (`taskkill /T /F`), unrun until a
    /// Windows machine ran it. A runner whose grandchildren hold the output
    /// pipes open must still come back `TimedOut` promptly and have its whole
    /// tree killed. It carries its own outer deadline and prints what it saw, so
    /// a failure is a diagnosis in the log rather than a hung job.
    #[cfg(windows)]
    #[test]
    fn output_within_kills_a_windows_process_tree() {
        use std::os::windows::process::CommandExt;
        use std::time::{Duration, Instant};

        // A count no other test or tool uses, so the survivors are ours alone.
        const MARK: &str = "-n 37 127.0.0.1";

        fn survivors() -> Result<String, String> {
            let out = ProcCommand::new("powershell")
                .args([
                    "-NoProfile",
                    "-Command",
                    "Get-CimInstance Win32_Process -Filter \"Name='ping.exe'\" | \
                     Where-Object { $_.CommandLine -like '*-n 37 127.0.0.1*' } | \
                     ForEach-Object { \"$($_.ProcessId) $($_.CommandLine)\" }",
                ])
                .output()
                .map_err(|e| format!("could not run powershell: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "powershell failed ({}): {}",
                    out.status,
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
        fn cleanup() {
            let _ = ProcCommand::new("powershell")
                .args([
                    "-NoProfile",
                    "-Command",
                    "Get-CimInstance Win32_Process -Filter \"Name='ping.exe'\" | \
                     Where-Object { $_.CommandLine -like '*-n 37 127.0.0.1*' } | \
                     ForEach-Object { Stop-Process -Id $_.ProcessId -Force }",
                ])
                .output();
        }

        // `cmd` runs one ping detached (`start /b`) and waits on another: two
        // grandchildren that both inherit the pipes `output_within` reads.
        let mut cmd = ProcCommand::new("cmd");
        cmd.raw_arg(format!("/c \"start /b ping {MARK} & ping {MARK}\""))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // Its own deadline: if `output_within` hangs on the held pipes this
        // test fails with output instead of stalling the merge queue.
        let (tx, rx) = std::sync::mpsc::channel();
        let started = Instant::now();
        std::thread::spawn(move || {
            let _ = tx.send(output_within(&mut cmd, Some(Duration::from_millis(500))));
        });
        let result = match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(result) => result,
            Err(_) => {
                let seen = survivors();
                cleanup();
                panic!(
                    "output_within did not return within 60s of a 500ms timeout: the \
                     grandchildren still held the pipes after taskkill. ping processes \
                     alive: {seen:?}. Switch kill_tree to a Job Object (kill on close)."
                );
            }
        };
        let elapsed = started.elapsed();
        let err = match result {
            Err(e) => e,
            Ok(out) => {
                cleanup();
                panic!("expected a timeout, got status {:?}", out.status);
            }
        };
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut, "error: {err}");
        assert!(
            elapsed < Duration::from_secs(20),
            "TimedOut took {elapsed:?}; the pings last about 37s, so the tree was not killed"
        );

        // The tree is gone: no ping of ours outlives the kill (a short settle
        // for the OS to reap).
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen;
        loop {
            seen = survivors();
            if matches!(&seen, Ok(s) if s.is_empty()) || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        match seen {
            Ok(s) if s.is_empty() => {}
            Ok(s) => {
                cleanup();
                panic!("taskkill left processes running after the timeout:\n{s}");
            }
            // No PowerShell to inspect with: the prompt return above is the check.
            Err(e) => eprintln!("could not check for survivors ({e}); relying on the timing"),
        }
    }
}

/// #3328: a Worker built for a `system` case may import a first-party npm package
/// (`postal-mime`, for inbound email), which `tsc` and Node resolve from
/// `out/node_modules`. Install the npm packages the emitted `package.json` lists (the
/// toolchain's own first-party ones, ADR 0799 C, and an adapter's), into
/// `out/node_modules`, with the project's own package manager (#3350), and make
/// them resolvable from the compiled `out-js`. A tree that lists none, or whose
/// `node_modules` already holds them, runs nothing (offline-safe on a re-run).
/// `--no-install` (or `BYNK_NO_INSTALL`) stops instead of installing.
fn provision_npm(
    project_root: &Path,
    output_root: &Path,
    out_js_root: &Path,
    no_install: bool,
) -> Result<(), String> {
    let manifest = std::fs::read_to_string(output_root.join("package.json")).unwrap_or_default();
    if !manifest.contains("\"dependencies\"") {
        return Ok(());
    }
    let modules = output_root.join("node_modules");
    crate::npm_install::install_for_project(
        project_root,
        output_root,
        crate::npm_install::configured_manager(project_root).as_deref(),
        crate::npm_install::Mode::of(
            false,
            no_install || crate::npm_install::no_install_from_env(),
        ),
    )?;
    let link = out_js_root.join("node_modules");
    // A link left by an earlier run may dangle (`exists` follows it), so replace it.
    if link.symlink_metadata().is_ok() {
        // A symlink goes with `remove_file`, a Windows junction with `remove_dir`.
        let _ = std::fs::remove_file(&link).or_else(|_| std::fs::remove_dir(&link));
    }
    // Absolute, so a relative `--output` does not leave the link pointing
    // beside itself.
    let target = std::fs::canonicalize(&modules)
        .map_err(|e| format!("could not resolve {}: {e}", modules.display()))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link)
        .map_err(|e| format!("could not link {}: {e}", link.display()))?;
    // A directory junction, which needs no privilege (a symlink does on Windows).
    #[cfg(windows)]
    {
        // `canonicalize` gives a `\\?\` path, which `mklink` does not take.
        let plain = target
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_string();
        let made = ProcCommand::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(&link)
            .arg(&plain)
            .output()
            .map_err(|e| format!("could not link {}: {e}", link.display()))?;
        if !made.status.success() {
            return Err(format!(
                "could not link {}: {}",
                link.display(),
                String::from_utf8_lossy(&made.stdout)
            ));
        }
    }
    Ok(())
}

/// Report a failure of the run itself (not of a case) and give the exit code.
fn fail_run(program: &str, json: bool, stream: bool, msg: String) -> ExitCode {
    if json {
        crate::test_stream::print_run(stream, &TestRun::runtime_error(msg, None));
    } else {
        emsg!("{program} test: error: {msg}");
    }
    ExitCode::FAILURE
}
