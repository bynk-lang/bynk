//! The compatibility corpus (ADR `frozen-compatibility-corpus`, track
//! `release-versioning-and-compatibility` D3): programs and stored agent state frozen at a release,
//! which every later 1.x build must still compile, run and load.
//!
//! `bynk-tests/compat/` holds it. `sources.toml` says what a snapshot takes, `state/` holds the
//! suites that write and read stored state, `<version>/` is a snapshot, and `known-changes.toml`
//! lists the outcomes a release was allowed to change.
//!
//! - [`snapshot`] writes `<version>/`, once, from the tree being released.
//! - [`run`] holds a build to every snapshot; `bynk-tests`' system tier calls it on every PR.
//! - [`frozen_problems`] refuses a diff that touches a released snapshot.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::stamp::{Version, parse_workspace_version};

/// The corpus, relative to the repository root.
pub const DIR: &str = "bynk-tests/compat";

const PRELOAD: &str = include_str!("compat_preload.mjs");

/// What a snapshot leaves out of a project: build output, another suite's goldens, and files
/// that only mean something in the project's own repository.
const LEFT_OUT: &[&str] = &[
    ".github",
    "expected",
    "expected_run.txt",
    "node_modules",
    "out",
    "target.txt",
];

/// `sources.toml`: what the next snapshot takes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sources {
    project: Vec<Source>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// The project's directory in a snapshot.
    pub name: String,
    /// Where it is in this repository. Exactly one of `from` and `repo` is given.
    pub from: Option<String>,
    /// The `owner/name` of the repository it is the root of, passed as `--checkout`.
    pub repo: Option<String>,
    /// The Foundations construct it is here for, if it was chosen for one.
    pub covers: Option<String>,
    /// The gates whose promotion it was added for (#5626), as `[unstable] allow` named them. The
    /// program uses each feature with no opt-in.
    #[serde(default)]
    pub stabilises: Vec<String>,
}

/// `<version>/snapshot.toml`: where each project came from.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    project: Vec<Origin>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Origin {
    name: String,
    origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    covers: Option<String>,
}

/// `known-changes.toml`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownChanges {
    #[serde(default)]
    change: Vec<KnownChange>,
}

/// One outcome a 1.x release was allowed to change.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownChange {
    /// The snapshot, such as `1.0.0`.
    pub release: String,
    pub project: String,
    /// The expectation that no longer holds, as [`Failure::expectation`] spells it.
    pub expectation: String,
    /// Text the failure must contain, so that an entry covers this failure and not any other.
    pub now: String,
    /// `security`, `carve-out` or `soundness`: the only reasons there are.
    pub reason: String,
    pub pr: u64,
    /// The ADR that records the decision, by number.
    pub adr: String,
    /// What the release notes tell adopters.
    pub note: String,
}

/// An expectation of the corpus that does not hold.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Failure {
    pub release: String,
    pub project: String,
    /// `check`, `test`, `test <kind> <suite> / <case>`, `state`, or `state <suite> / <case>`.
    pub expectation: String,
    pub detail: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} (frozen at {}): {}\n{}",
            self.project,
            self.release,
            self.expectation,
            self.detail.trim_end()
        )
    }
}

fn read_toml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The projects the next snapshot takes.
pub fn sources(root: &Path) -> Result<Vec<Source>, String> {
    let path = root.join(DIR).join("sources.toml");
    let sources = read_toml::<Sources>(&path)?.project;
    let mut names = BTreeSet::new();
    for s in &sources {
        if s.from.is_some() == s.repo.is_some() {
            return Err(format!(
                "sources.toml: {} needs one of `from` and `repo`",
                s.name
            ));
        }
        if s.name.is_empty() || s.name.contains(['/', '\\', '.']) {
            return Err(format!(
                "sources.toml: {:?} is not a directory name",
                s.name
            ));
        }
        if !names.insert(&s.name) {
            return Err(format!("sources.toml: {} is listed twice", s.name));
        }
    }
    Ok(sources)
}

/// The snapshots there are, oldest first.
fn releases(root: &Path) -> Result<Vec<(Version, PathBuf)>, String> {
    let mut out = Vec::new();
    for path in children(&root.join(DIR))? {
        if let Some(v) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(Version::parse)
            && path.is_dir()
        {
            out.push((v, path));
        }
    }
    out.sort();
    Ok(out)
}

fn children(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let read = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out = Vec::new();
    for entry in read {
        out.push(entry.map_err(|e| format!("{}: {e}", dir.display()))?.path());
    }
    out.sort();
    Ok(out)
}

/// Every file under `dir`, relative to it.
fn files_under(dir: &Path) -> Result<Vec<PathBuf>, String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
        for path in children(dir)? {
            if path.is_dir() {
                walk(&path, base, out)?;
            } else {
                out.push(path.strip_prefix(base).expect("under base").to_path_buf());
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    Ok(out)
}

fn copy_files(files: &[PathBuf], from: &Path, to: &Path) -> Result<(), String> {
    for file in files {
        let target = to.join(file);
        let parent = target.parent().expect("a file has a parent");
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        std::fs::copy(from.join(file), &target).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    copy_files(&files_under(from)?, from, to)
}

fn empty_dir(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A finished command: whether it succeeded, its stdout, and both streams together.
struct Ran {
    ok: bool,
    stdout: String,
    all: String,
}

fn finish(command: &mut Command) -> Result<Ran, String> {
    let out = command
        .output()
        .map_err(|e| format!("cannot run {:?}: {e}", command.get_program()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let all = format!("{stdout}{}", String::from_utf8_lossy(&out.stderr));
    Ok(Ran {
        ok: out.status.success(),
        stdout,
        all,
    })
}

/// `bynk test --format json`'s cases that did not pass, as (`<kind> <suite> / <case>`, message),
/// or `None` when the output is not a report.
fn failed_cases(report: &str) -> Option<Vec<(String, String)>> {
    let doc: serde_json::Value = serde_json::from_str(report).ok()?;
    let mut out = Vec::new();
    for suite in doc["suites"].as_array()? {
        for case in suite["cases"].as_array()? {
            if case["outcome"] != "pass" {
                let text = |v: &serde_json::Value| v.as_str().unwrap_or("?").to_string();
                out.push((
                    format!(
                        "{} {} / {}",
                        text(&suite["kind"]),
                        text(&suite["name"]),
                        text(&case["name"])
                    ),
                    case["message"].as_str().unwrap_or("no message").to_string(),
                ));
            }
        }
    }
    Some(out)
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Record,
    Replay,
}

/// The `write …` and `read …` cases of a project's state suites, by agent name.
#[derive(Debug, Default, PartialEq)]
struct StateCases {
    write: BTreeSet<String>,
    read: BTreeSet<String>,
}

fn state_cases(suites: &Path) -> Result<StateCases, String> {
    let mut cases = StateCases::default();
    let case = regex::Regex::new(r#"(?m)^\s*case "([^"]*)""#).expect("a valid pattern");
    for file in files_under(suites)? {
        let text = std::fs::read_to_string(suites.join(&file)).map_err(|e| e.to_string())?;
        for found in case.captures_iter(&text) {
            let name = found[1].to_string();
            let (set, agent) = match name.split_once(' ') {
                Some(("write", agent)) => (&mut cases.write, agent),
                Some(("read", agent)) => (&mut cases.read, agent),
                _ => {
                    return Err(format!(
                        "{}: case {name:?} is neither `write <Agent>` nor `read <Agent>`",
                        file.display()
                    ));
                }
            };
            if !set.insert(agent.to_string()) {
                return Err(format!(
                    "{}: case {name:?} is written twice",
                    file.display()
                ));
            }
        }
    }
    Ok(cases)
}

/// The agent classes a project's own source declares.
fn agents_in(project: &Path) -> Result<BTreeSet<String>, String> {
    let mut agents = BTreeSet::new();
    let src = project.join("src");
    for file in files_under(&src)? {
        if file.extension().is_none_or(|e| e != "bynk") {
            continue;
        }
        let text = std::fs::read_to_string(src.join(&file)).map_err(|e| e.to_string())?;
        let (tokens, _) = bynk_syntax::lexer::tokenize_recovering(&text);
        let (units, errors) = bynk_syntax::parser::parse_units_with_recovery(&tokens, &text);
        if let (errors, _) = bynk_syntax::error::partition_by_severity(errors)
            && let Some(e) = errors.first()
        {
            return Err(format!("{}: {}", file.display(), e.message));
        }
        for unit in &units {
            if let bynk_syntax::ast::SourceUnit::Context(c) = unit {
                agents.extend(c.items.iter().filter_map(|i| match i {
                    bynk_syntax::ast::CommonsItem::Agent(a) => Some(a.name.name.clone()),
                    _ => None,
                }));
            }
        }
    }
    Ok(agents)
}

/// Builds `project` with its state suites in place of its own, in `work`, and returns the compiled
/// tree. The `write` cases run as an ordinary test, so they must pass.
fn build_state(
    bynk: &Path,
    project: &Path,
    suites: &Path,
    cases: &StateCases,
    work: &Path,
) -> Result<PathBuf, String> {
    empty_dir(work)?;
    let own: Vec<PathBuf> = files_under(project)?
        .into_iter()
        .filter(|f| !f.starts_with("tests"))
        .collect();
    copy_files(&own, project, work)?;
    copy_tree(suites, &work.join("tests"))?;
    let mut command = Command::new(bynk);
    command
        .arg("test")
        .arg(work)
        .arg("--output")
        .arg(work.join("out"));
    for agent in &cases.write {
        command.arg("--case").arg(format!("write {agent}"));
    }
    let ran = finish(&mut command)?;
    if !ran.ok {
        return Err(ran.all);
    }
    Ok(work.join("out/out-js"))
}

/// Runs the compiled state suites' `write` or `read` cases with `records` as the store.
fn drive_state(js: &Path, mode: Mode, cases: &StateCases, records: &Path) -> Result<Ran, String> {
    let (verb, agents) = match mode {
        Mode::Record => ("write", &cases.write),
        Mode::Replay => ("read", &cases.read),
    };
    let names: Vec<String> = agents.iter().map(|a| format!("{verb} {a}")).collect();
    let preload = js.join("compat_preload.mjs");
    std::fs::write(&preload, PRELOAD).map_err(|e| e.to_string())?;
    finish(
        Command::new("node")
            .arg("--import")
            .arg(&preload)
            .arg(js.join("tests/main.js"))
            .env("BYNK_COMPAT_OUT", js)
            .env(
                "BYNK_COMPAT_MODE",
                if mode == Mode::Record {
                    "record"
                } else {
                    "replay"
                },
            )
            .env("BYNK_COMPAT_FILE", records)
            .env(
                "BYNK_TEST_FILTER",
                serde_json::json!({ "cases": names }).to_string(),
            ),
    )
}

/// The `read` cases the runner printed as failed (`✗ read Book`).
fn failed_reads(output: &str, cases: &StateCases) -> Vec<String> {
    cases
        .read
        .iter()
        .filter(|agent| {
            output
                .lines()
                .any(|l| l.trim_start().strip_prefix("✗ ") == Some(&format!("read {agent}")))
        })
        .cloned()
        .collect()
}

/// Every expectation of one frozen project that `bynk` does not meet.
fn run_project(
    bynk: &Path,
    release: &str,
    dir: &Path,
    work: &Path,
) -> Result<Vec<Failure>, String> {
    let name = dir
        .file_name()
        .expect("a project directory")
        .to_string_lossy()
        .into_owned();
    let failure = |expectation: String, detail: String| Failure {
        release: release.to_string(),
        project: name.clone(),
        expectation,
        detail,
    };
    let project = dir.join("project");
    // A copy, so nothing a run writes can land in the frozen tree.
    let copy = work.join("project");
    empty_dir(&copy)?;
    copy_tree(&project, &copy)?;

    let checked = finish(Command::new(bynk).arg("check").arg(&copy))?;
    if !checked.ok {
        // What does not compile cannot run either, and one cause is reported once.
        return Ok(vec![failure("check".to_string(), checked.all)]);
    }

    let mut failures = Vec::new();
    let tested = finish(
        Command::new(bynk)
            .args(["test", "--require-tests", "--format", "json"])
            .arg(&copy)
            .arg("--output")
            .arg(work.join("out")),
    )?;
    match failed_cases(&tested.stdout) {
        Some(cases) if !cases.is_empty() => {
            failures.extend(
                cases
                    .into_iter()
                    .map(|(case, message)| failure(format!("test {case}"), message)),
            );
        }
        Some(_) if tested.ok => {}
        _ => failures.push(failure("test".to_string(), tested.all)),
    }

    let state = dir.join("state");
    if state.is_dir() {
        let suites = state.join("suites");
        let cases = state_cases(&suites)?;
        match build_state(bynk, &project, &suites, &cases, &work.join("state")) {
            Err(why) => failures.push(failure("state".to_string(), why)),
            Ok(js) => {
                let ran = drive_state(&js, Mode::Replay, &cases, &state.join("records.json"))?;
                if !ran.ok {
                    let reads = failed_reads(&ran.all, &cases);
                    if reads.is_empty() {
                        failures.push(failure("state".to_string(), ran.all));
                    } else {
                        failures.extend(
                            reads
                                .into_iter()
                                .map(|a| failure(format!("state {a}"), ran.all.clone())),
                        );
                    }
                }
            }
        }
    }
    Ok(failures)
}

/// The problems with `failures` once the listed changes are taken out: each failure that no entry
/// covers, and each entry that covers none.
pub fn unexplained(failures: &[Failure], known: &[KnownChange]) -> Vec<String> {
    let covers = |k: &KnownChange, f: &Failure| {
        k.release == f.release
            && k.project == f.project
            && k.expectation == f.expectation
            && f.detail.contains(&k.now)
    };
    let mut out: Vec<String> = failures
        .iter()
        .filter(|f| !known.iter().any(|k| covers(k, f)))
        .map(ToString::to_string)
        .collect();
    out.extend(
        known
            .iter()
            .filter(|k| !failures.iter().any(|f| covers(k, f)))
            .map(|k| {
                format!(
                    "known-changes.toml: {} (frozen at {}), {}: no such failure; remove the entry",
                    k.project, k.release, k.expectation
                )
            }),
    );
    out
}

/// The listed changes, each checked for what an entry has to say.
pub fn known_changes(root: &Path) -> Result<Vec<KnownChange>, String> {
    let known = read_toml::<KnownChanges>(&root.join(DIR).join("known-changes.toml"))?.change;
    for k in &known {
        let bad = |what: &str| {
            Err(format!(
                "known-changes.toml: {} {}: {what}",
                k.project, k.expectation
            ))
        };
        if !matches!(k.reason.as_str(), "security" | "carve-out" | "soundness") {
            return bad("`reason` is `security`, `carve-out` or `soundness`");
        }
        if k.now.trim().is_empty() || k.note.trim().is_empty() {
            return bad("`now` and `note` must say something");
        }
        if !root.join(DIR).join(&k.release).join(&k.project).is_dir() {
            return bad("the corpus has no such project");
        }
        let prefix = format!("{}-", k.adr);
        let decided = k.adr.len() == 4
            && children(&root.join("design/decisions"))?.iter().any(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(&prefix))
            });
        if !decided {
            return bad("`adr` is the four-digit number of an ADR in design/decisions");
        }
    }
    Ok(known)
}

/// Holds `bynk` to every snapshot, working in `scratch`. Returns how many projects ran and what is
/// wrong.
pub fn run(root: &Path, bynk: &Path, scratch: &Path) -> Result<(usize, Vec<String>), String> {
    let mut projects = Vec::new();
    for (version, dir) in releases(root)? {
        for path in children(&dir)? {
            if path.is_dir() {
                projects.push((version.to_string(), path));
            }
        }
    }
    let failures = run_projects(bynk, &projects, scratch)?;
    Ok((
        projects.len(),
        unexplained(&failures, &known_changes(root)?),
    ))
}

fn run_projects(
    bynk: &Path,
    projects: &[(String, PathBuf)],
    scratch: &Path,
) -> Result<Vec<Failure>, String> {
    let results = in_parallel(projects, |(release, dir)| {
        let work = scratch
            .join(release)
            .join(dir.file_name().expect("a project directory"));
        run_project(bynk, release, dir, &work)
    });
    let mut failures = Vec::new();
    for result in results {
        failures.extend(result?);
    }
    failures.sort();
    Ok(failures)
}

/// `f` of each item, a few at a time, in the items' order. Each call mostly waits on `tsc` and
/// `node`.
fn in_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = Mutex::new(items.iter().enumerate());
    let done = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(4);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    // Taken in its own statement, so the lock is not held while `f` runs.
                    let taken = next.lock().expect("no worker panics").next();
                    let Some((i, item)) = taken else { return };
                    let result = f(item);
                    done.lock().expect("no worker panics").push((i, result));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no worker panics");
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// Writes `<version>/` from the sources and the build `bynk`. `checkouts` maps each `repo` in
/// `sources.toml` to a clone of it; one that is missing keeps the copy the snapshot already has.
pub fn snapshot(
    root: &Path,
    version: Version,
    bynk: &Path,
    checkouts: &BTreeMap<String, PathBuf>,
    scratch: &Path,
) -> Result<usize, String> {
    let tag = format!("v{version}");
    if version.rc.is_some() {
        return Err(format!(
            "{version} is a candidate: a snapshot is of a release"
        ));
    }
    if !git(root, &["tag", "--list", &tag])?.trim().is_empty() {
        return Err(format!("{tag} is tagged, so its snapshot is frozen"));
    }
    let staged = scratch.join("snapshot").join(version.to_string());
    empty_dir(&staged)?;
    let dir = root.join(DIR).join(version.to_string());
    let mut origins = Vec::new();
    let mut problems = Vec::new();
    let taken = in_parallel(&sources(root)?, |source| {
        let work = scratch.join("take").join(&source.name);
        take(root, source, bynk, checkouts, &dir, &staged, &work)
            .map_err(|e| format!("{}: {e}", source.name))
    });
    for result in taken {
        match result {
            Ok(origin) => origins.push(origin),
            Err(e) => problems.push(e),
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n\n"));
    }

    // The snapshot has to hold for the build it was taken from.
    let projects: Vec<(String, PathBuf)> = origins
        .iter()
        .map(|o| (version.to_string(), staged.join(&o.name)))
        .collect();
    let failures = run_projects(bynk, &projects, &scratch.join("run"))?;
    if !failures.is_empty() {
        let text: Vec<String> = failures.iter().map(ToString::to_string).collect();
        return Err(text.join("\n\n"));
    }

    let toml = toml::to_string(&Snapshot { project: origins }).map_err(|e| e.to_string())?;
    let header = format!(
        "# Written by `cargo xtask compat snapshot {version}`. Frozen once {tag} is tagged: see ../README.md.\n\n"
    );
    std::fs::write(staged.join("snapshot.toml"), header + &toml).map_err(|e| e.to_string())?;
    empty_dir(&dir)?;
    copy_tree(&staged, &dir)?;
    Ok(projects.len())
}

/// The files of `dir` that git tracks and a snapshot takes.
fn tracked(dir: &Path) -> Result<Vec<PathBuf>, String> {
    Ok(git(dir, &["ls-files", "-z"])?
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(PathBuf::from)
        .filter(|f| {
            !f.components()
                .any(|c| LEFT_OUT.iter().any(|l| c.as_os_str() == *l))
        })
        .collect())
}

/// The project and origin of `name` in the snapshot being taken again, `earlier`.
fn already_taken(earlier: &Path, name: &str) -> Option<(PathBuf, String)> {
    let taken: Snapshot = read_toml(&earlier.join("snapshot.toml")).ok()?;
    let origin = taken.project.into_iter().find(|o| o.name == name)?.origin;
    let project = earlier.join(name).join("project");
    project.is_dir().then_some((project, origin))
}

/// Copies one source into the staged snapshot and records its stored state.
fn take(
    root: &Path,
    source: &Source,
    bynk: &Path,
    checkouts: &BTreeMap<String, PathBuf>,
    earlier: &Path,
    staged: &Path,
    work: &Path,
) -> Result<Origin, String> {
    let (from, origin, files) = match (&source.from, &source.repo) {
        (Some(path), _) => {
            let from = root.join(path);
            let files = tracked(&from)?;
            (from, path.clone(), files)
        }
        (None, Some(repo)) => match checkouts.get(repo) {
            Some(dir) => {
                if !git(dir, &["status", "--porcelain"])?.trim().is_empty() {
                    return Err(format!("{} has uncommitted changes", dir.display()));
                }
                let commit = git(dir, &["rev-parse", "HEAD"])?;
                let origin = format!("https://github.com/{repo}/tree/{}", commit.trim());
                (dir.clone(), origin, tracked(dir)?)
            }
            None => {
                let (from, origin) = already_taken(earlier, &source.name).ok_or(format!(
                    "pass --checkout {repo}=DIR, a clone of the repository"
                ))?;
                let files = files_under(&from)?;
                (from, origin, files)
            }
        },
        (None, None) => unreachable!("sources() refuses it"),
    };
    let project = staged.join(&source.name).join("project");
    copy_files(&files, &from, &project)?;

    // A fixture may leave the manifest out; a frozen project is a whole one.
    let manifest_path = project.join("bynk.toml");
    if !manifest_path.exists() {
        let text = format!(
            "[project]\nname = \"{}\"\nversion = \"0.1.0\"\n",
            source.name
        );
        std::fs::write(&manifest_path, text).map_err(|e| e.to_string())?;
    }
    let manifest: toml::Table = read_toml(&manifest_path)?;
    if manifest.contains_key("unstable") {
        return Err(
            "`[unstable]` allows an experimental surface, which carries no promise".to_string(),
        );
    }
    if manifest.contains_key("dependencies") {
        return Err("it depends on packages, and the corpus does not vendor them yet".to_string());
    }

    let suites = root.join(DIR).join("state").join(&source.name);
    let agents = agents_in(&project)?;
    let cases = if suites.is_dir() {
        state_cases(&suites)?
    } else {
        StateCases::default()
    };
    let wanted = StateCases {
        write: agents.clone(),
        read: agents,
    };
    if cases != wanted {
        return Err(format!(
            "{DIR}/state/{} needs one `write <Agent>` and one `read <Agent>` case for each agent \
             class.\n  the project declares: {:?}\n  it has: {cases:?}",
            source.name, wanted.write
        ));
    }
    if !cases.write.is_empty() {
        let state = staged.join(&source.name).join("state");
        copy_tree(&suites, &state.join("suites"))?;
        let js = build_state(bynk, &project, &suites, &cases, work)?;
        let records = state.join("records.json");
        let ran = drive_state(&js, Mode::Record, &cases, &records)?;
        if !ran.ok {
            return Err(ran.all);
        }
        // A `read` that passes on an empty store would pass whatever the record said.
        let nothing = work.join("nothing.json");
        std::fs::write(&nothing, "{}").map_err(|e| e.to_string())?;
        let ran = drive_state(&js, Mode::Replay, &cases, &nothing)?;
        let failed: BTreeSet<String> = failed_reads(&ran.all, &cases).into_iter().collect();
        let idle: Vec<&String> = cases.read.difference(&failed).collect();
        if !idle.is_empty() {
            return Err(format!(
                "the `read` cases of {idle:?} pass with nothing stored, so they check nothing"
            ));
        }
    }
    Ok(Origin {
        name: source.name.clone(),
        origin,
        covers: source.covers.clone(),
    })
}

/// The files of `changed` that belong to a snapshot already released at `base`, the version of the
/// tree the change is made to. A release is its snapshot's last chance to move.
pub fn frozen_among<'a>(changed: impl Iterator<Item = &'a str>, base: Version) -> Vec<&'a str> {
    changed
        .filter(|path| {
            path.strip_prefix(DIR)
                .and_then(|p| p.strip_prefix('/'))
                .and_then(|p| p.split_once('/'))
                .and_then(|(release, _)| Version::parse(release))
                .is_some_and(|release| release <= base)
        })
        .collect()
}

/// Refuses a working tree that differs from `base` in a frozen snapshot.
pub fn frozen_problems(root: &Path, base: &str) -> Result<Vec<String>, String> {
    let cargo = git(root, &["show", &format!("{base}:Cargo.toml")])?;
    let version = parse_workspace_version(&cargo).ok_or(format!("{base}: no workspace version"))?;
    // CI's checkout is the change merged into its base, with no history to find a merge base in.
    let from =
        git(root, &["merge-base", base, "HEAD"]).map_or(base.to_string(), |c| c.trim().to_string());
    let changed = git(
        root,
        &["diff", "--name-only", "--no-renames", &from, "--", DIR],
    )?;
    Ok(frozen_among(changed.lines(), version)
        .into_iter()
        .map(|path| {
            format!(
                "{path}: a released snapshot is never changed. If a 1.x fix has to change what it \
                 expects, list the change in {DIR}/known-changes.toml"
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).expect("a version")
    }

    #[test]
    fn a_snapshot_freezes_when_its_release_is_the_base() {
        let changed = [
            "bynk-tests/compat/1.0.0/orders/project/bynk.toml",
            "bynk-tests/compat/1.1.0/orders/project/bynk.toml",
            "bynk-tests/compat/known-changes.toml",
            "bynk-tests/compat/state/orders/orders.bynk",
        ];
        let frozen = |base: &str| frozen_among(changed.into_iter(), v(base));
        assert!(frozen("1.0.0-rc.30").is_empty());
        assert_eq!(frozen("1.0.0"), &changed[..1]);
        assert_eq!(frozen("1.1.0-rc.1"), &changed[..1]);
        assert_eq!(frozen("1.1.0"), &changed[..2]);
    }

    fn failure(expectation: &str, detail: &str) -> Failure {
        Failure {
            release: "1.0.0".into(),
            project: "orders".into(),
            expectation: expectation.into(),
            detail: detail.into(),
        }
    }

    fn known(expectation: &str, now: &str) -> KnownChange {
        KnownChange {
            release: "1.0.0".into(),
            project: "orders".into(),
            expectation: expectation.into(),
            now: now.into(),
            reason: "soundness".into(),
            pr: 1,
            adr: "0001".into(),
            note: "a note".into(),
        }
    }

    #[test]
    fn a_known_change_covers_its_own_failure_only() {
        let failed = [
            failure("check", "error[some.code]"),
            failure("state Book", "0 == 3"),
        ];
        let left = unexplained(&failed, &[known("check", "some.code")]);
        assert_eq!(left.len(), 1);
        assert!(left[0].contains("state Book"), "{left:?}");
        // The same expectation failing for another reason is not the listed change.
        assert_eq!(
            unexplained(&failed[..1], &[known("check", "another.code")]).len(),
            2
        );
    }

    #[test]
    fn a_known_change_that_no_longer_happens_is_reported() {
        let left = unexplained(&[], &[known("check", "x")]);
        assert_eq!(left.len(), 1);
        assert!(left[0].contains("remove the entry"), "{left:?}");
    }

    #[test]
    fn every_example_is_in_the_corpus() {
        let root = crate::repo_root();
        let listed: BTreeSet<String> = sources(&root)
            .expect("sources.toml")
            .into_iter()
            .filter_map(|s| s.from)
            .collect();
        for dir in children(&root.join("examples")).expect("examples") {
            if dir.join("bynk.toml").is_file() {
                let path = format!("examples/{}", dir.file_name().unwrap().to_string_lossy());
                assert!(
                    listed.contains(&path),
                    "{path} is not in {DIR}/sources.toml"
                );
            }
        }
    }

    #[test]
    fn the_known_changes_list_is_well_formed() {
        known_changes(&crate::repo_root()).expect("known-changes.toml");
    }
}
