//! #2138 (end-to-end testing track §3.5): `bynk test --against dev`, the
//! `system` suites run against a local `bynk dev` the runner starts itself.
//!
//! For each distinct `env` the `system` cases run with (one group), this:
//!
//! 1. starts `bynk dev --ready-json` (local `wrangler dev`/workerd only, never
//!    `-- --remote`) with the group's `env` and a fixed test value for every
//!    other secret the Workers declare, passed as `-- --var NAME:VALUE`;
//! 2. waits for the readiness file, whose URLs must all be loopback;
//! 3. runs the group's cases against those URLs (this binary again, with
//!    [`crate::remote::DEV_URLS_ENV`] and [`crate::remote::DEV_ENV_ENV`]),
//!    signing with the same secret values;
//! 4. stops `bynk dev` by its own pid (it stops its wranglers and their
//!    `workerd`s), then its process group if anything is left.
//!
//! Groups run in turn; their results are reported together.

use crate::emsg;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use crate::project::{BuildTarget, RemoteTests};

use crate::remote::{DEV, DEV_ENV_ENV, DEV_SECRETS_ENV, DEV_URLS_ENV, is_loopback_http};
use crate::test_json::TestRun;

/// The value every declared secret the case doesn't set takes, both in the
/// Workers (`-- --var`) and in the runner that signs for them.
pub const TEST_SECRET: &str = "__bynk_test_secret";

// 1B.2a (#4028): defined beside the test-harness generation that embeds it.
pub use bynk_emit::testgen::TEST_SESSION_KEY;

/// How long to wait for a `bynk dev` to answer before giving up.
const READY_TIMEOUT: Duration = Duration::from_secs(180);

/// How long a stopped `bynk dev` gets to stop its Workers before its process
/// group is killed.
const STOP_GRACE: Duration = Duration::from_secs(30);

/// What the orchestration needs from the `test` invocation.
#[derive(Debug, Clone)]
pub struct DevRunArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    pub json: bool,
    /// `--format ndjson`: the merged result is printed as a stream. The groups
    /// run as `--format json` children, so it is written when they have finished.
    pub stream: bool,
    pub seed: Option<String>,
    /// The `--suite`/`--case` set, forwarded to each group's run.
    pub filter: crate::test_filter::TestFilter,
    pub skip_unsupported: bool,
    /// `--settle`, forwarded to each group's run.
    pub settle: Option<String>,
    /// The `run.id` every group's run shares.
    pub run_id: String,
    /// The `bynk` binary that starts `bynk dev`.
    pub bynk: PathBuf,
    /// `--smoke` (#2658): run the synthesised smoke suites, forwarded to each
    /// group's run.
    pub smoke: bool,
}

/// Run every `system` suite against a local `bynk dev`, one per distinct
/// `env`.
pub fn run(program: &str, args: &DevRunArgs) -> ExitCode {
    let fail = |message: String| {
        if args.json {
            crate::test_stream::print_run(args.stream, &TestRun::runtime_error(message, None));
        } else {
            emsg!("{program} test: error: {message}");
        }
        ExitCode::FAILURE
    };
    let plan = match plan(program, args) {
        Ok(plan) => plan,
        Err(Planned::Failed(code)) => return code,
        Err(Planned::Message(m)) => return fail(m),
    };
    // The groups run in separate processes, each seeing only its own cases, so
    // the values that select nothing are judged here, over all of them, before
    // anything starts (#2273).
    let unmatched = args.filter.unmatched_in(&plan.cases);
    if !unmatched.is_empty() {
        return fail(unmatched.messages().join("; "));
    }
    if plan.groups.is_empty() {
        if args.json {
            crate::test_stream::print_run(
                args.stream,
                &TestRun::empty().with_remote(format!("remote:{DEV}"), &[]),
            );
        } else {
            emsg!("{program} test: warning: no `system` suites to run against `bynk dev`");
        }
        return ExitCode::SUCCESS;
    }
    let mut docs: Vec<serde_json::Value> = Vec::new();
    let mut all_ok = true;
    for (i, group) in plan.groups.iter().enumerate() {
        let vars = dev_vars(group, &plan.secrets, &plan.session_secrets);
        if !args.json {
            emsg!(
                "{program} test: starting `bynk dev`{}",
                if group.is_empty() {
                    String::new()
                } else {
                    format!(
                        " with env {}",
                        group
                            .iter()
                            .map(|(k, v)| format!("{k}={v:?}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            );
        }
        let ready = args.output.join(format!(".bynk-dev-ready-{i}.json"));
        let log = args.output.join(format!(".bynk-dev-{i}.log"));
        let mut dev = match Dev::start(&args.bynk, &args.input, &ready, &log, &vars) {
            Ok(dev) => dev,
            Err(e) => return fail(format!("could not start `bynk dev`: {e}")),
        };
        let urls = match dev.wait_ready(&ready) {
            Ok(urls) => urls,
            Err(e) => {
                drop(dev);
                return fail(format!("{e} (its output is in {})", log.display()));
            }
        };
        let outcome = run_group(args, group, &urls, &vars);
        dev.stop();
        match outcome {
            Ok((ok, doc)) => {
                all_ok &= ok;
                docs.extend(doc);
            }
            Err(e) => return fail(e),
        }
    }
    if args.json {
        crate::test_stream::print_run(args.stream, &merge(&docs));
    }
    if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The groups to run, and the secrets the Workers declare.
struct Plan {
    groups: Vec<BTreeMap<String, String>>,
    secrets: BTreeSet<String>,
    /// #3386: the variables holding a `SignedCookie` actor's signing key.
    session_secrets: BTreeSet<String>,
    /// Every (suite, case) a group can run, to judge `--suite`/`--case` against.
    cases: Vec<(String, String)>,
}

enum Planned {
    /// A compile failure, already reported.
    Failed(ExitCode),
    Message(String),
}

/// The options of the `--against dev` build: the Workers target, the remote-test
/// plan, and the `dev` profile's contracts (#3107: `[profile.dev] contracts`,
/// on by default).
fn plan_options(args: &DevRunArgs) -> Result<crate::project::CompileOptions, Planned> {
    Ok(crate::try_project_options(&args.input)
        .map_err(|e| Planned::Message(e.to_string()))?
        .contracts(
            crate::project_contracts(&args.input, crate::CliProfile::Dev)
                .map_err(Planned::Message)?,
        )
        .remote_tests(Some(RemoteTests {
            target: crate::remote::DEV.to_string(),
            skip_unsupported: args.skip_unsupported,
            dev: true,
            ..RemoteTests::default()
        }))
        .target(BuildTarget::Workers))
}

/// Compile the project as a `--against dev` build once: refuse what a real
/// runtime can't honour (as the group runs would), and read the distinct
/// `env` maps of its `system` cases and the secrets its Workers declare.
fn plan(program: &str, args: &DevRunArgs) -> Result<Plan, Planned> {
    let options = plan_options(args)?;
    // #2658: plan the smoke suites' run; this is where its skips are reported.
    let options = if args.smoke {
        crate::smoke::prepare(
            program,
            options,
            crate::smoke::Methods::All,
            args.json,
            args.stream,
            true,
        )
        .map_err(Planned::Failed)?
        .options
    } else {
        options
    };
    let out = match crate::project::compile_project(&options) {
        Ok(out) => out,
        Err(failure) => {
            if args.json {
                crate::test_stream::print_run(
                    args.stream,
                    &TestRun::compile_error(crate::project_failure_short_lines(&failure)),
                );
            } else {
                crate::print_project_failure(&failure);
            }
            return Err(Planned::Failed(ExitCode::FAILURE));
        }
    };
    let mut groups: Vec<BTreeMap<String, String>> = Vec::new();
    for env in out.discovered.iter().flat_map(|s| s.envs.iter()) {
        if !groups.contains(env) {
            groups.push(env.clone());
        }
    }
    // A suite the dev run executes has `envs` (the groups are built from them),
    // so its cases are the ones a value can select. A case the build skipped
    // (`--skip-unsupported`) still exists, so a value naming one is not unmatched.
    let cases = out
        .discovered
        .iter()
        .flat_map(|s| {
            s.cases
                .iter()
                .filter(|_| !s.envs.is_empty())
                .map(|c| (s.name.clone(), c.name.clone()))
                .chain(s.skipped.iter().map(|k| (s.name.clone(), k.case.clone())))
        })
        .collect();
    let mut secrets = BTreeSet::new();
    let mut session_secrets = BTreeSet::new();
    for (path, doc) in &out.artefacts.docs {
        if path.file_name().is_some_and(|n| n == "bynk-secrets.json") {
            let manifest: serde_json::Value = serde_json::from_str(&doc.text()).unwrap_or_default();
            for key in ["declared", "read"] {
                for name in manifest[key].as_array().into_iter().flatten() {
                    if let Some(name) = name.as_str() {
                        secrets.insert(name.to_string());
                    }
                }
            }
            for entry in manifest["session"].as_array().into_iter().flatten() {
                if let Some(name) = entry["secret"].as_str() {
                    session_secrets.insert(name.to_string());
                }
            }
        }
    }
    Ok(Plan {
        groups,
        secrets,
        session_secrets,
        cases,
    })
}

/// The variables one `bynk dev` serves: the group's `env`, then each declared
/// secret the group doesn't set at the fixed test value.
pub fn dev_vars(
    group: &BTreeMap<String, String>,
    secrets: &BTreeSet<String>,
    session_secrets: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let mut vars = group.clone();
    for s in session_secrets {
        vars.entry(s.clone())
            .or_insert_with(|| TEST_SESSION_KEY.to_string());
    }
    for s in secrets {
        vars.entry(s.clone())
            .or_insert_with(|| TEST_SECRET.to_string());
    }
    vars
}

/// Run one group's cases against `urls`: this binary again, as a run
/// against `dev` with the URLs and the group's `env`, and the group's
/// variables in its environment so the drivers sign with them. Returns
/// whether it passed and, under `--format json`, its document.
fn run_group(
    args: &DevRunArgs,
    group: &BTreeMap<String, String>,
    urls: &BTreeMap<String, String>,
    vars: &BTreeMap<String, String>,
) -> Result<(bool, Option<serde_json::Value>), String> {
    let me = std::env::current_exe().map_err(|e| format!("could not find this binary: {e}"))?;
    let mut cmd = Command::new(me);
    cmd.arg("test")
        .arg(&args.input)
        .arg("--output")
        .arg(&args.output);
    cmd.arg("--format")
        .arg(if args.json { "json" } else { "rich" });
    cmd.args(["--against", DEV]);
    if let Some(seed) = &args.seed {
        cmd.args(["--seed", seed]);
    }
    cmd.args(args.filter.args());
    if !args.filter.is_empty() {
        cmd.arg("--partial-selection");
    }
    if args.skip_unsupported {
        cmd.arg("--skip-unsupported");
    }
    if args.smoke {
        cmd.arg("--smoke");
    }
    if let Some(settle) = &args.settle {
        cmd.args(["--settle", settle]);
    }
    cmd.env_remove(crate::remote::DEV_COMMAND_ENV);
    // One `run.id` for every group of this run, through the orchestration's
    // own variable: the group's runner always sets the harness's.
    cmd.env(crate::remote::DEV_RUN_ID_ENV, &args.run_id);
    cmd.env(
        DEV_URLS_ENV,
        serde_json::to_string(urls).expect("a string map serialises"),
    );
    cmd.env(
        DEV_ENV_ENV,
        serde_json::to_string(group).expect("a string map serialises"),
    );
    // One JSON variable, never a variable per name: an `env` entry or secret
    // named `PATH` or `NODE_OPTIONS` must not change the runner itself.
    cmd.env(
        DEV_SECRETS_ENV,
        serde_json::to_string(vars).expect("a string map serialises"),
    );
    if args.json {
        let out = cmd
            .stderr(Stdio::inherit())
            .output()
            .map_err(|e| format!("could not run the suites: {e}"))?;
        let doc = serde_json::from_slice(&out.stdout)
            .map_err(|e| format!("the run printed no JSON document: {e}"))?;
        Ok((out.status.success(), Some(doc)))
    } else {
        let status = cmd
            .status()
            .map_err(|e| format!("could not run the suites: {e}"))?;
        Ok((status.success(), None))
    }
}

/// Fold the groups' documents into one: counts summed, suites of the same
/// name merged, the first error kept, `transport: "remote:dev"`.
fn merge(docs: &[serde_json::Value]) -> TestRun {
    use crate::test_json::{Case, Location, Suite, TestError};
    let count = |d: &serde_json::Value, k: &str| d[k].as_u64().unwrap_or(0) as u32;
    let mut run = TestRun::empty();
    run.transport = Some(format!("remote:{DEV}"));
    let suites = run.suites.get_or_insert_with(Vec::new);
    for doc in docs {
        run.passed += count(doc, "passed");
        run.failed += count(doc, "failed");
        run.skipped += count(doc, "skipped");
        for s in doc["suites"].as_array().into_iter().flatten() {
            let name = s["name"].as_str().unwrap_or_default().to_string();
            let unattributed =
                crate::test_json::log_lines(&s["unattributed_logs"]).unwrap_or_default();
            let cases = s["cases"].as_array().into_iter().flatten().map(|c| Case {
                name: c["name"].as_str().unwrap_or_default().to_string(),
                outcome: c["outcome"].as_str().unwrap_or_default().to_string(),
                message: c["message"].as_str().map(str::to_string),
                location: c["location"].as_object().map(|l| Location {
                    path: l["path"].as_str().unwrap_or_default().to_string(),
                    line: l["line"].as_u64().unwrap_or(0) as u32,
                    col: l["col"].as_u64().unwrap_or(0) as u32,
                }),
                retries: c["retries"].as_u64().map(|n| n as u32),
                detached_failures: c["detached_failures"].as_u64().map(|n| n as u32),
                tier: c["tier"].as_str().map(str::to_string),
                kind: c["kind"].as_str().map(str::to_string),
                seed: c["seed"].as_str().map(str::to_string),
                counterexample: c["counterexample"].as_str().map(str::to_string),
                violation: c
                    .get("violation")
                    .map(crate::test_json::violation_from_json),
                refusals: crate::test_json::refusals_from_json(c.get("refusals")),
                origin: c["origin"].as_str().map(str::to_string),
                warnings: crate::test_json::warnings_from_json(c.get("warnings")),
                actual: c["actual"].as_str().map(str::to_string),
                failed: crate::test_json::failed_from_json(c),
                operands: crate::test_json::operands_from_json(c),
                cases: c["cases"].as_u64().map(|n| n as u32),
                ran: c["ran"].as_u64().map(|n| n as u32),
                reached: crate::test_json::reached_from_json(c),
                logs: c.get("logs").and_then(crate::test_json::log_lines),
                // The groups run as `json`, whose document holds no durations.
                duration_ms: None,
            });
            match suites.iter_mut().find(|x| x.name == name) {
                Some(existing) => {
                    existing.unattributed_logs.extend(unattributed.clone());
                    // Every group's build reports the same skipped cases;
                    // list each once.
                    for case in cases {
                        let repeat = case.outcome == "skipped"
                            && existing
                                .cases
                                .iter()
                                .any(|c| c.outcome == "skipped" && c.name == case.name);
                        if repeat {
                            run.skipped = run.skipped.saturating_sub(1);
                        } else {
                            existing.cases.push(case);
                        }
                    }
                }
                None => suites.push(Suite {
                    name,
                    kind: s["kind"].as_str().unwrap_or("integration").to_string(),
                    cases: cases.collect(),
                    guard_only: Vec::new(),
                    unattributed_logs: unattributed,
                }),
            }
        }
        if run.error.is_none()
            && let Some(e) = doc["error"].as_object()
        {
            run.error = Some(TestError {
                kind: e["kind"].as_str().unwrap_or("runtime").to_string(),
                message: e
                    .get("message")
                    .and_then(|m| m.as_str())
                    .map(str::to_string),
                diagnostics: e
                    .get("diagnostics")
                    .and_then(|d| d.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|d| d.as_str().map(str::to_string))
                    .collect(),
                stderr: e.get("stderr").and_then(|m| m.as_str()).map(str::to_string),
            });
        }
    }
    run
}

/// Remove a readiness file left by an earlier run, so it is never read as
/// this session being ready. A missing file is fine.
pub fn remove_stale(ready: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(ready) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The ports `bynk test --against dev` picks for its session come from this band (#4578). It sits
/// below every OS's ephemeral range (Linux's starts at 32768, macOS's and Windows's at 49152),
/// which every outgoing connection and every `bind(":0")` of a booting workerd draws from, so a
/// port picked there and released was often taken by the time wrangler, seconds later, bound it.
/// It also sits below the test suite's own allocator band (28000..30000, `bynk-tests`'s
/// `support/ports.rs`, whose claims this crate cannot see), so a suite that runs this command in
/// its tests does not fight its own allocator. A port taken in the gap that is left is caught by
/// `bynk dev`, which refuses a port already in use and says so, instead of reading a stranger's
/// answer as its Worker's.
const SESSION_PORT_BAND: std::ops::Range<u16> = 24_000..28_000;

// The band ends where the test allocator's begins (`bynk-tests`'s `support/ports.rs`, 28000).
const _: () = assert!(SESSION_PORT_BAND.end <= 28_000);

/// How many contexts a session has room for.
const SESSION_PORT_SPAN: usize = 32;

/// The bases of the HTTP and the inspector allocations `bynk dev` makes for this session, each with
/// room for [`SESSION_PORT_SPAN`] contexts. `bynk dev` serves context `i` on `base + i` and its
/// inspector on `inspect_base + i`, and `bynk test --against dev` serves every context, so a base is
/// the start of a block that must be free whole, and the two blocks must not meet: the HTTP block
/// comes from the lower half of [`SESSION_PORT_BAND`] and the inspector block from the upper half,
/// which also keeps the last block inside the band, below the test allocator's. Every port of a block
/// was bound when it was picked.
fn free_ports() -> std::io::Result<(u16, u16)> {
    let half = SESSION_PORT_BAND.len() / 2;
    let lower = SESSION_PORT_BAND.start..SESSION_PORT_BAND.start + half as u16;
    let upper = lower.end..SESSION_PORT_BAND.end;
    Ok((free_block(lower)?, free_block(upper)?))
}

/// The first port of [`SESSION_PORT_SPAN`] consecutive bindable ports inside `within`, scanning from
/// a start that differs between processes and calls so concurrent sessions rarely meet.
fn free_block(within: std::ops::Range<u16>) -> std::io::Result<u16> {
    let starts = within.len() - SESSION_PORT_SPAN + 1;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as usize);
    let from = (nanos.wrapping_mul(2_654_435_761) ^ std::process::id() as usize) % starts;
    for step in 0..starts {
        let first = within.start + ((from + step) % starts) as u16;
        // Held until the whole block is found, so the block is free at the same moment.
        let held: Vec<_> = (first..first + SESSION_PORT_SPAN as u16)
            .map_while(|port| std::net::TcpListener::bind(("127.0.0.1", port)).ok())
            .collect();
        if held.len() == SESSION_PORT_SPAN {
            return Ok(first);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AddrInUse,
        format!(
            "no {SESSION_PORT_SPAN} consecutive free ports in {within:?} for the `bynk dev` session"
        ),
    ))
}

/// A directory name for one session's local data, different for every process and call.
fn fresh_state_dir() -> String {
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(".test-state-{}-{nanos}-{call}", std::process::id())
}

/// A running `bynk dev`, stopped on drop.
struct Dev {
    child: Child,
    stopped: bool,
}

impl Dev {
    fn start(
        bynk: &Path,
        input: &Path,
        ready: &Path,
        log: &Path,
        vars: &BTreeMap<String, String>,
    ) -> std::io::Result<Dev> {
        if let Some(dir) = ready.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // A file left by an earlier run that was killed must never read as
        // this session being ready.
        crate::dev_run::remove_stale(ready)?;
        let (port, inspector) = free_ports()?;
        let log_file = std::fs::File::create(log)?;
        let mut cmd = Command::new(bynk);
        cmd.arg("dev")
            .arg(input)
            .arg("--base-port")
            .arg(port.to_string())
            .arg("--inspect-port")
            .arg(inspector.to_string())
            .arg("--ready-json")
            .arg(ready)
            .arg("--")
            // #5778: `bynk dev` keeps local data between sessions, and a test run must neither
            // read nor change the developer's. A name no session has used starts empty, in each
            // Worker's own directory, and the next `bynk dev` clears it.
            .arg("--persist-to")
            .arg(fresh_state_dir());
        // Otherwise only variables are passed through: never `--remote`.
        for (k, v) in vars {
            cmd.arg("--var").arg(format!("{k}:{v}"));
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let child = cmd
            .stdin(Stdio::null())
            .stdout(log_file.try_clone()?)
            .stderr(log_file)
            .spawn()?;
        Ok(Dev {
            child,
            stopped: false,
        })
    }

    /// Wait for the readiness file and read its URLs, which must all be
    /// loopback.
    fn wait_ready(&mut self, ready: &Path) -> Result<BTreeMap<String, String>, String> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            if let Ok(text) = std::fs::read_to_string(ready)
                && let Ok(urls) = serde_json::from_str::<BTreeMap<String, String>>(&text)
            {
                if let Some(bad) = urls.values().find(|u| !is_loopback_http(u)) {
                    return Err(format!("`bynk dev` reported `{bad}`, which isn't loopback"));
                }
                return Ok(urls);
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(format!("`bynk dev` exited before it was ready ({status})"));
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "`bynk dev` wasn't ready within {}s",
                    READY_TIMEOUT.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Stop `bynk dev`: SIGTERM to its own pid, so it stops its Workers; then,
    /// always, its whole process group, so a wrangler or `workerd` it leaves
    /// behind (because it exited first, or didn't stop them in time) never
    /// leaks. Runs once; a second call (the drop after an explicit stop) does
    /// nothing.
    fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        #[cfg(unix)]
        {
            let pid = self.child.id().to_string();
            if !matches!(self.child.try_wait(), Ok(Some(_))) {
                let _ = Command::new("kill").args(["-s", "TERM", &pid]).status();
                let deadline = Instant::now() + STOP_GRACE;
                while Instant::now() < deadline {
                    if matches!(self.child.try_wait(), Ok(Some(_))) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            // `bynk dev` leads its own process group, so `-<pid>` names
            // exactly what it started and nothing else on the machine.
            let _ = Command::new("kill")
                .args(["-s", "KILL", "--", &format!("-{pid}")])
                .stderr(Stdio::null())
                .status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Dev {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #3107: the `--against dev` build is the `dev` profile, so
    /// `[profile.dev] contracts` decides its guard (on by default).
    #[test]
    fn the_plan_builds_the_dev_profile() {
        let dir = std::env::temp_dir().join(format!(
            "bynk_3107_plan_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/calc.bynk"),
            "commons calc {\n  fn dbl(n: Int) -> Int { n + n }\n}\n",
        )
        .unwrap();
        let args = DevRunArgs {
            input: dir.clone(),
            output: dir.join("out"),
            json: false,
            stream: false,
            seed: None,
            filter: crate::test_filter::TestFilter::default(),
            skip_unsupported: false,
            settle: None,
            run_id: String::new(),
            bynk: PathBuf::new(),
            smoke: false,
        };
        let manifest =
            |extra: &str| format!("[project]\nname = \"calc\"\nversion = \"0.1.0\"\n{extra}");
        let contracts = |extra: &str| {
            std::fs::write(dir.join("bynk.toml"), manifest(extra)).unwrap();
            plan_options(&args).ok().expect("options").contracts
        };
        assert!(contracts(""), "on by default");
        assert!(!contracts("\n[profile.dev]\ncontracts = false\n"));
        assert!(
            contracts("\n[profile.release]\ncontracts = false\n"),
            "release does not touch it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A merged `--against dev` document keeps each case's `tier`, which the
    /// groups' own documents carry.
    #[test]
    fn merging_the_groups_keeps_each_cases_tier() {
        let doc = serde_json::json!({
            "passed": 1, "failed": 0,
            "suites": [{"name": "shop", "kind": "integration", "cases": [
                {"name": "wired", "outcome": "pass", "tier": "system"},
                {"name": "plain", "outcome": "pass"}
            ]}]
        });
        let merged = merge(&[doc]);
        let cases = &merged.suites.as_ref().unwrap()[0].cases;
        assert_eq!(cases[0].tier.as_deref(), Some("system"));
        assert_eq!(cases[1].tier, None);
    }

    #[test]
    fn a_session_key_variable_gets_the_session_test_key() {
        let session = BTreeSet::from(["SESSION_KEY".to_string(), "OTHER_KEY".to_string()]);
        let group = BTreeMap::from([("OTHER_KEY".to_string(), "mine".to_string())]);
        let vars = dev_vars(&group, &BTreeSet::new(), &session);
        assert_eq!(vars["SESSION_KEY"], TEST_SESSION_KEY);
        assert_eq!(vars["OTHER_KEY"], "mine", "a group's own value wins");
        // A name that is both an ordinary secret and a session key takes the session key.
        let both = BTreeSet::from(["SESSION_KEY".to_string()]);
        let vars = dev_vars(&BTreeMap::new(), &both, &session);
        assert_eq!(vars["SESSION_KEY"], TEST_SESSION_KEY);
    }

    #[test]
    fn a_group_s_env_wins_and_other_secrets_get_the_test_value() {
        let group = BTreeMap::from([
            ("PAYMENTS".to_string(), "fake".to_string()),
            ("AUTH_SECRET".to_string(), "s3".to_string()),
        ]);
        let secrets = BTreeSet::from(["AUTH_SECRET".to_string(), "HOOK_SECRET".to_string()]);
        let vars = dev_vars(&group, &secrets, &BTreeSet::new());
        assert_eq!(vars["PAYMENTS"], "fake");
        assert_eq!(vars["AUTH_SECRET"], "s3");
        assert_eq!(vars["HOOK_SECRET"], TEST_SECRET);
    }

    /// #4578: the session's ports are the bases of two blocks in the band below the ephemeral
    /// range, with room for every context: `bynk dev` serves each context on `base + i` and its
    /// inspector on `inspect_base + i`, so two bases that sit next to each other collide as soon as
    /// there are two contexts. Each block stays inside the band, below the test allocator's.
    #[test]
    fn a_sessions_ports_leave_room_for_every_context_and_stay_in_the_band() {
        for _ in 0..50 {
            let (http, inspector) = free_ports().expect("ports in the band");
            let span = SESSION_PORT_SPAN as u16;
            assert!(
                http + span <= inspector,
                "the HTTP block {http}+{span} reaches the inspector block at {inspector}"
            );
            assert!(
                SESSION_PORT_BAND.contains(&http),
                "{http} is outside the band"
            );
            assert!(
                inspector + span <= SESSION_PORT_BAND.end,
                "the inspector block {inspector}+{span} leaves the band, whose end is the test allocator's"
            );
        }
    }

    #[test]
    fn a_stale_ready_file_is_removed_before_a_session_starts() {
        let dir = std::env::temp_dir().join(format!("bynk-dev-stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ready = dir.join(".bynk-dev-ready-0.json");
        // An earlier, killed run's file, pointing somewhere bogus.
        std::fs::write(&ready, r#"{"svc":"http://localhost:1"}"#).unwrap();
        // `Dev::start` removes it before spawning, even when the spawn then
        // fails (here: no such binary), so it can never read as ready.
        let started = Dev::start(
            &dir.join("no-such-bynk"),
            &dir,
            &ready,
            &dir.join("dev.log"),
            &BTreeMap::new(),
        );
        assert!(started.is_err());
        assert!(!ready.exists(), "the stale file is gone");
        remove_stale(&ready).expect("removing an absent file is fine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn group_documents_merge_into_one() {
        let a = serde_json::json!({"passed": 1, "failed": 0, "suites": [{"name": "s", "kind": "integration", "cases": [{"name": "a", "outcome": "pass"}]}], "transport": "remote:dev"});
        let b = serde_json::json!({"passed": 0, "failed": 1, "suites": [{"name": "s", "kind": "integration", "cases": [{"name": "b", "outcome": "fail", "message": "m"}]}], "transport": "remote:dev"});
        let run = merge(&[a, b]);
        assert_eq!((run.passed, run.failed), (1, 1));
        let suites = run.suites.expect("suites");
        assert_eq!(suites.len(), 1);
        assert_eq!(suites[0].cases.len(), 2);
        assert_eq!(run.transport.as_deref(), Some("remote:dev"));
    }
}
