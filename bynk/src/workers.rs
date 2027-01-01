//! Shared Workers-build plumbing for `bynk dev` and `bynk deploy`.
//!
//! Both commands do the same four things before they diverge: prepare a managed
//! build directory, compile the project into it, discover the worker directories
//! that came out, and shell `wrangler`. That machinery grew up inside `dev.rs`
//! and `deploy.rs` reached across for it, which left `dev` reading as `deploy`'s
//! utility library. It lives here instead — a sibling of both, owned by neither.

use bynk_driver::emsg;
use std::path::{Path, PathBuf};

use bynk_driver::project::{BuildTarget, SchemaLock};

/// One compile of the project into `build_dir`, in-process, on the same rooting
/// rule as `bynk compile <project_root>` (#524, via
/// [`bynk_driver::project_options`]). Returns `false` on failure with the
/// diagnostics already rendered.
///
/// `schema_registry` (#980): `true` for the real `bynk dev`/`bynk deploy`
/// call sites — otherwise a deploy could ship a `schemaVersion` computed
/// purely from `@schema(N)` annotations, diverging from what `bynk compile`
/// would have shipped for the same source (the write is a no-op when the
/// tree is already up to date). `false` for
/// `compile_once_warnings_behaviour.rs`, the only other caller: it compiles a
/// **committed** repo fixture in place, the same hazard
/// `bynk-tests/tests/e2e.rs`'s in-place fixtures have — an unconditional write
/// would leave a real `bynk.schema.lock` in the tree on every test run.
pub fn compile_once(project_root: &Path, build_dir: &Path, schema_registry: bool) -> bool {
    // Never installs (#3350): the callers are `bynk tail` and fixtures compiled in
    // place, neither of which should run a package manager. A missing npm
    // package stops the build, naming the command, as it did before installing.
    compile_once_reporting(
        project_root,
        build_dir,
        Build::new(schema_registry, false).no_install(true),
        None,
    )
}

/// #5084: [`compile_once`] for `bynk tail`, which needs no npm package: it emits Worker files for
/// their source maps and runs `wrangler tail`, which does not bundle. Each run builds in a
/// directory of its own, so a missing package could never be installed "in the build directory"
/// for a later run to find.
pub fn compile_for_tail(project_root: &Path, build_dir: &Path, schema_registry: bool) -> bool {
    compile_once_reporting(
        project_root,
        build_dir,
        Build::new(schema_registry, false).packages_not_needed(),
        None,
    )
}

/// How a build is made: whether it reconciles `bynk.schema.lock`, whether it
/// only reports what a deploy would do (`--dry-run`), which never installs, and
/// whether a missing npm package stops it instead of being installed (#3350).
#[derive(Clone)]
pub struct Build {
    schema_registry: bool,
    /// #3941: the environment whose `[env.<name>.vars]` the build resolves
    /// `env(…)` constants from; `default` unless `bynk deploy --env` names one.
    environment: String,
    dry_run: bool,
    no_install: bool,
    /// #5084: the build's npm packages are not looked for (`bynk tail`).
    packages_not_needed: bool,
    /// #3580: record per-request traces (`bynk dev --trace-events`).
    trace_requests: bool,
    /// #3790: a deploy build records the sample of requests its environment's `trace_sample`
    /// names, and none without one.
    sampled_traces: bool,
    /// #3581: record agent instances and answer the inspect route (`bynk dev`).
    inspect_agents: bool,
    /// #3565: the phase variants of the agent moves `bynk deploy` applies.
    moves: bynk_project::worker_moves::MoveVariants,
    /// #4671: the text of `bynk.toml` to build with instead of the file's, so a cancel that the
    /// manifest no longer asks for builds the receiver the move recorded. Never written to disk.
    manifest: Option<String>,
}

impl Build {
    pub fn new(schema_registry: bool, dry_run: bool) -> Self {
        Build {
            schema_registry,
            environment: bynk_project::vars::DEFAULT_ENVIRONMENT.to_string(),
            dry_run,
            no_install: false,
            packages_not_needed: false,
            trace_requests: false,
            sampled_traces: false,
            inspect_agents: false,
            moves: Default::default(),
            manifest: None,
        }
    }

    /// #4671: build with `manifest` as the text of `bynk.toml`.
    pub fn manifest(self, manifest: Option<String>) -> Self {
        Build { manifest, ..self }
    }

    /// #3565: also write the phase variants of `moves`.
    pub fn moves(mut self, moves: bynk_project::worker_moves::MoveVariants) -> Self {
        self.moves = moves;
        self
    }

    /// `bynk dev` (#3581): build the Workers so a running session can list and read
    /// its agent instances. Never set for a deploy build.
    pub fn inspect_agents(self, inspect_agents: bool) -> Self {
        Build {
            inspect_agents,
            ..self
        }
    }

    /// `bynk dev --trace-events` (#3580): build the Workers with per-request
    /// trace recording, and the compatibility flag its request scope needs.
    /// #3790: build for `bynk deploy`: record a sample of requests where the environment's
    /// `[deploy.environments.<env>] trace_sample` asks, and build exactly as before otherwise.
    pub fn sampled_traces(self) -> Self {
        Build {
            sampled_traces: true,
            ..self
        }
    }

    pub fn trace_requests(self, trace_requests: bool) -> Self {
        Build {
            trace_requests,
            ..self
        }
    }

    /// `bynk deploy --env <name>` (#3941): resolve `env(…)` constants from that
    /// environment's `bynk.toml` values.
    pub fn environment(self, environment: &str) -> Self {
        // `DeployOptions::default()` carries an empty name (tests only).
        let environment = if environment.is_empty() {
            bynk_project::vars::DEFAULT_ENVIRONMENT
        } else {
            environment
        };
        Build {
            environment: environment.to_string(),
            ..self
        }
    }

    /// #5084: the build needs no npm package, so none is looked for or installed.
    fn packages_not_needed(self) -> Self {
        Build {
            packages_not_needed: true,
            ..self
        }
    }

    /// `--no-install`, or `BYNK_NO_INSTALL` in the environment (#3350): a
    /// missing npm package stops the build, naming the install command,
    /// instead of being installed.
    pub fn no_install(self, no_install: bool) -> Self {
        Build {
            no_install: no_install || bynk_driver::npm_install::no_install_from_env(),
            ..self
        }
    }
}

/// #3580: a traced build records per-request steps, and finds the request's
/// record through `AsyncLocalStorage`, which a Worker has under `nodejs_als` (or
/// `nodejs_compat`, which includes it). #3895 made `nodejs_als` one of bynk's
/// own default compatibility flags (left out only where the project lists
/// `nodejs_compat`), so the traced build adds no flag of its own: adding it
/// again made every traced build of a project that set no flags warn that it
/// listed `nodejs_als` twice (#5186).
fn with_trace(
    options: bynk_driver::project::CompileOptions,
    trace_requests: bool,
) -> bynk_driver::project::CompileOptions {
    if !trace_requests {
        return options;
    }
    options.trace_requests(true)
}

/// #3790: whether a deploy `build` records a sample of requests: its environment names a
/// `trace_sample` above zero. Without one the Worker is built exactly as before.
fn records_sample(build: &Build, project_root: &Path) -> bool {
    build.sampled_traces
        && bynk_project::trace_sample::sample_for(
            project_root,
            &manifest_overlay(project_root, build.manifest.as_deref()),
            &build.environment,
        )
        .is_some()
}

/// The overlay that has the build read `manifest` as `project_root`'s `bynk.toml`: empty without one.
pub(crate) fn manifest_overlay(
    project_root: &Path,
    manifest: Option<&str>,
) -> std::collections::HashMap<std::path::PathBuf, String> {
    manifest
        .map(|text| {
            std::collections::HashMap::from([(project_root.join("bynk.toml"), text.to_string())])
        })
        .unwrap_or_default()
}

/// #4671: `options` reading `manifest` as `bynk.toml`, through the sources overlay every manifest
/// read of the build honours; unchanged without one.
fn with_manifest(
    options: bynk_driver::project::CompileOptions,
    project_root: &Path,
    manifest: Option<&str>,
) -> bynk_driver::project::CompileOptions {
    let Some(text) = manifest else {
        return options;
    };
    let mut sources = options.sources.clone().unwrap_or_default();
    sources.insert(project_root.join("bynk.toml"), text.to_string());
    options.sources(sources)
}

/// [`compile_once`], reporting each context to `progress` as it compiles (#3100).
pub fn compile_once_reporting(
    project_root: &Path,
    build_dir: &Path,
    build: Build,
    progress: Option<bynk_driver::project::ProgressSink>,
) -> bool {
    compile_built(project_root, build_dir, build, progress).is_some()
}

/// [`compile_once_reporting`], handing back the binding model the build wrote
/// its Workers from (1C.3a, #4040), or `None` when the build failed (already
/// reported). The commands that act on a Worker's bindings read this rather
/// than reading them back out of the files.
pub fn compile_built(
    project_root: &Path,
    build_dir: &Path,
    build: Build,
    progress: Option<bynk_driver::project::ProgressSink>,
) -> Option<bynk_emit::emit_model::WorkersBuild> {
    // #1078: `bynk-emit` touches no disk for `bynk.schema.lock` — read its
    // current content here (verified-absent `None` for a fresh project) and
    // hand it in; write the reconciled content back after a clean compile.
    let schema_lock = if build.schema_registry {
        match bynk_driver::schema_lock::read(project_root) {
            Ok(existing) => SchemaLock::On { existing },
            Err(e) => {
                emsg!(
                    "bynk: error: could not read {}: {e}",
                    bynk_driver::schema_lock::lock_path(project_root).display()
                );
                return None;
            }
        }
    } else {
        SchemaLock::Off
    };
    let options = match bynk_driver::try_project_options(project_root) {
        // #1821 (ADR 0147 D3): the deployable carries no `suite`.
        Ok(o) => o
            .target(BuildTarget::Workers)
            .schema_registry(schema_lock)
            .progress(progress)
            .environment(build.environment.as_str())
            .moves(build.moves.clone())
            .tests(false),
        Err(e) => {
            emsg!("bynk: error: {e}");
            return None;
        }
    };
    let options = with_manifest(options, project_root, build.manifest.as_deref());
    let sampled = records_sample(&build, project_root);
    let options = with_trace(options, build.trace_requests || sampled)
        .sample_traces(sampled)
        .inspect_agents(build.inspect_agents);
    let output = match bynk_driver::project::compile_project(&options) {
        Ok(out) => out,
        Err(failure) => {
            // Render with full source context, exactly as the shelled `bynk
            // compile` did — the front-end's flatten-then-delegate (ADR 0100),
            // shared with `bynk check` (see `crate::diagnostics`).
            crate::diagnostics::render_project_failure(&failure);
            return None;
        }
    };
    // A write failure here is reported but does not fail the build — the
    // same non-fatal handling `schema_registry::write`'s own eprintln used
    // to give it when this lived inside `compile_project`.
    // #3796: a dry run reconciles the lock in memory only; the project's
    // committed lock changes when a real build does.
    if let Some(content) = &output.schema_lock
        && !build.dry_run
        && let Err(e) = bynk_driver::schema_lock::write_reporting("bynk", project_root, content)
    {
        emsg!(
            "bynk: warning: could not write {}: {e}",
            bynk_driver::schema_lock::lock_path(project_root).display()
        );
    }
    if let Err(e) = bynk_driver::write_output(&output, build_dir) {
        emsg!(
            "bynk: error: could not write build output under `{}`: {e}",
            build_dir.display()
        );
        return None;
    }
    // ADR 0117: surface non-failing warnings.
    crate::diagnostics::print_project_warnings(
        &output.warnings,
        &output.snapshots,
        &output.display_root,
    );
    // #3350: install the emitted `package.json`'s packages with the project's
    // own package manager before wrangler runs. A dry run reports instead, and
    // `--no-install` stops, naming the detected command.
    let mode = if build.packages_not_needed {
        bynk_driver::npm_install::Mode::Skip
    } else {
        bynk_driver::npm_install::Mode::of(build.dry_run, build.no_install)
    };
    let setting = bynk_driver::npm_install::configured_manager(project_root);
    // #3796: a dry run builds in a scratch directory; its report names where a
    // real deploy installs.
    let shown_dir = if build.dry_run {
        project_root.join(".bynk").join("deploy")
    } else {
        build_dir.to_path_buf()
    };
    if let Err(e) = bynk_driver::npm_install::install_for_project_shown_as(
        project_root,
        build_dir,
        &shown_dir,
        setting.as_deref(),
        mode,
    ) {
        emsg!("bynk: error: {e}");
        return None;
    }
    output.workers
}

/// #3796: where a `bynk deploy --dry-run` builds: a fresh directory under the
/// system's temporary directory, removed when this is dropped, so previewing a
/// deploy leaves the project as it found it.
pub struct ScratchBuildDir(std::path::PathBuf);

impl ScratchBuildDir {
    pub fn new() -> std::io::Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("bynk-deploy-plan-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(ScratchBuildDir(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchBuildDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Ensure `.bynk/` is gitignored on first build (cargo's `target/.gitignore`
/// precedent — a `dev` run never dirties `git status`), then clear the
/// `workers/` tree so selection only ever sees this build's contexts (D1).
///
/// `keep` names paths inside each Worker's directory that are not the build's and
/// stay: for `bynk dev`, the local data wrangler stores there (#5778). A directory
/// left holding only that has no `wrangler.toml`, so no later step takes it for a Worker.
pub fn prepare_build_dir(
    project_root: &Path,
    build_dir: &Path,
    keep: &[PathBuf],
) -> std::io::Result<()> {
    let bynk_dir = project_root.join(".bynk");
    std::fs::create_dir_all(&bynk_dir)?;
    let gitignore = bynk_dir.join(".gitignore");
    if !gitignore.exists() {
        std::fs::write(&gitignore, "*\n")?;
    }
    let workers = build_dir.join("workers");
    let entries = match std::fs::read_dir(&workers) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let keep: Vec<&Path> = keep.iter().map(PathBuf::as_path).collect();
    for entry in entries {
        remove_except(&entry?.path(), &keep)?;
    }
    Ok(())
}

/// Remove `path`, except what `keep` names inside it (paths relative to `path`).
/// A symbolic link is removed, never followed.
fn remove_except(path: &Path, keep: &[&Path]) -> std::io::Result<()> {
    if !std::fs::symlink_metadata(path)?.is_dir() {
        // On Windows a link to a directory is removed as a directory.
        return std::fs::remove_file(path).or_else(|e| std::fs::remove_dir(path).map_err(|_| e));
    }
    if !keep
        .iter()
        .any(|k| std::fs::symlink_metadata(path.join(k)).is_ok())
    {
        return std::fs::remove_dir_all(path);
    }
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        let inside: Vec<&Path> = keep
            .iter()
            .filter_map(|k| k.strip_prefix(&name).ok())
            .collect();
        if inside.iter().any(|k| k.as_os_str().is_empty()) {
            continue;
        }
        remove_except(&entry.path(), &inside)?;
    }
    Ok(())
}

/// The worker directories under `<build>/workers/` that carry a `wrangler.toml`
/// (the unit `wrangler dev` can serve), sorted for deterministic messages.
pub fn discover_workers(workers_dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let Ok(entries) = std::fs::read_dir(workers_dir) else {
        return names;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.join("wrangler.toml").is_file()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    names
}

/// Why context selection failed — rendered to the user with the next step.
#[derive(Debug, PartialEq, Eq)]
pub enum SelectError {
    /// No worker was produced by the compile (e.g. an empty project).
    NoneBuilt,
    /// `--context NAME` named a context that doesn't exist.
    NotFound {
        requested: String,
        available: Vec<String>,
    },
}

impl std::fmt::Display for SelectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SelectError::NoneBuilt => {
                write!(
                    f,
                    "no workers were built — does the project define any contexts?"
                )
            }
            SelectError::NotFound {
                requested,
                available,
            } => write!(
                f,
                "no context `{requested}` — available: {}",
                available.join(", ")
            ),
        }
    }
}

/// Match one requested context against the built worker dirs, accepting either
/// the dotted name or its dasherised form (`commerce.payment` /
/// `commerce-payment`).
fn resolve_one(available: &[String], name: &str) -> Result<String, SelectError> {
    let dashed = name.replace('.', "-");
    available
        .iter()
        .find(|d| d.as_str() == name || d.as_str() == dashed)
        .cloned()
        .ok_or_else(|| SelectError::NotFound {
            requested: name.to_string(),
            available: available.to_vec(),
        })
}

/// Pick the workers `dev` will serve **together** (#552). No `--context` serves
/// every context in the project — the whole point of the increment, since a
/// cross-context call only resolves when its callee is up too. `--context` is
/// repeatable and narrows to a subset, in `available`'s deterministic order
/// rather than the order they were typed, and duplicates collapse.
///
/// There is no `Ambiguous` case: several contexts is the expected shape, not a
/// failure. Pure (the FS scan is the caller's) so the rule is unit-tested.
pub fn select_contexts(
    available: &[String],
    requested: &[String],
) -> Result<Vec<String>, SelectError> {
    if available.is_empty() {
        return Err(SelectError::NoneBuilt);
    }
    if requested.is_empty() {
        return Ok(available.to_vec());
    }
    let mut chosen = Vec::new();
    for name in requested {
        let worker = resolve_one(available, name)?;
        if !chosen.contains(&worker) {
            chosen.push(worker);
        }
    }
    chosen.sort();
    Ok(chosen)
}

#[cfg(test)]
mod trace_flag_tests {
    use super::with_trace;

    fn flags(listed: &[&str], trace: bool) -> Vec<String> {
        let mut o = bynk_driver::project::CompileOptions::single(".");
        o.compatibility_flags = listed.iter().map(|s| s.to_string()).collect();
        with_trace(o, trace).compatibility_flags
    }

    /// The duplicates `compatibility_flags` reports for `listed` after `with_trace`: what the
    /// build warns about (`bynk.project.duplicate_compatibility_flag`).
    fn duplicates(listed: &[&str], trace: bool) -> Vec<String> {
        bynk_emit::compatibility_flags(&flags(listed, trace)).1
    }

    /// #5186: `nodejs_als` is one of bynk's own default flags, so a traced build needs to add
    /// nothing, and adding it made every traced build of a project that set no flags warn that
    /// it listed `nodejs_als` twice.
    #[test]
    fn a_traced_build_of_a_project_with_no_flags_adds_none_and_does_not_warn() {
        assert!(flags(&[], true).is_empty());
        assert_eq!(flags(&["x"], true), ["x"]);
        assert!(duplicates(&[], true).is_empty());
        assert!(duplicates(&["x"], true).is_empty());
        // The traced Worker still gets the request scope: the default flags carry it.
        let (merged, _) = bynk_emit::compatibility_flags(&flags(&[], true));
        assert!(merged.iter().any(|f| f == "nodejs_als"), "{merged:?}");
    }

    /// A flag the user lists twice, or one the defaults already carry, is still reported, traced
    /// or not.
    #[test]
    fn a_genuinely_duplicated_user_flag_still_warns() {
        assert_eq!(duplicates(&["x", "x"], true), ["x"]);
        assert_eq!(duplicates(&["nodejs_als"], true), ["nodejs_als"]);
        assert_eq!(duplicates(&["nodejs_als"], false), ["nodejs_als"]);
    }

    #[test]
    fn a_flag_that_already_provides_it_is_left_alone() {
        assert_eq!(flags(&["nodejs_compat"], true), ["nodejs_compat"]);
        assert_eq!(flags(&["nodejs_als"], true), ["nodejs_als"]);
        let (merged, _) = bynk_emit::compatibility_flags(&flags(&["nodejs_compat"], true));
        assert!(!merged.iter().any(|f| f == "nodejs_als"), "{merged:?}");
    }

    #[test]
    fn an_untraced_build_is_untouched() {
        assert!(flags(&[], false).is_empty());
    }
}

#[cfg(test)]
mod sampled_trace_tests {
    use super::{Build, records_sample};

    fn deploy(environment: &str, manifest: &str) -> bool {
        let build = Build::new(true, false)
            .environment(environment)
            .sampled_traces()
            .manifest(Some(manifest.to_string()));
        records_sample(&build, std::path::Path::new("/nowhere"))
    }

    const STAGING: &str =
        "[project]\nname = \"shop\"\n[deploy.environments.staging]\ntrace_sample = 0.01\n";

    /// #3790 (a): a deploy build records requests only for an environment that names a rate
    /// above zero; every other build is the Worker built as before.
    #[test]
    fn only_an_environment_with_a_rate_records_a_sample() {
        assert!(deploy("staging", STAGING));
        assert!(!deploy("prod", STAGING), "another environment");
        assert!(!deploy("default", STAGING), "the default environment");
        assert!(
            !deploy("staging", "[project]\nname = \"shop\"\n"),
            "no entry"
        );
        assert!(!deploy(
            "staging",
            "[project]\nname = \"shop\"\n[deploy.environments.staging]\ntrace_sample = 0\n"
        ));
    }

    #[test]
    fn a_build_that_is_not_a_deploy_build_never_samples() {
        let build = Build::new(true, false)
            .environment("staging")
            .manifest(Some(STAGING.to_string()));
        assert!(!records_sample(&build, std::path::Path::new("/nowhere")));
    }
}

#[cfg(test)]
mod prepare_build_dir_tests {
    use super::*;

    fn write(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    }

    #[test]
    fn only_the_kept_paths_survive() {
        let root = std::env::temp_dir().join(format!("bynk-prepare-build-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let build = root.join(".bynk").join("dev");
        let workers = build.join("workers");
        let shop = workers.join("shop");
        write(&shop.join("wrangler.toml"));
        write(&shop.join(".wrangler/tmp/bundle.js"));
        write(&shop.join(".wrangler/state/v3/do/a.sqlite"));
        write(&shop.join("mine/v3/do/b.sqlite"));
        write(&shop.join("mine/other.txt"));
        write(&workers.join("renamed/index.ts"));
        let keep = [PathBuf::from(".wrangler/state"), PathBuf::from("mine/v3")];

        prepare_build_dir(&root, &build, &keep).unwrap();
        assert!(shop.join(".wrangler/state/v3/do/a.sqlite").exists());
        assert!(shop.join("mine/v3/do/b.sqlite").exists());
        assert!(!shop.join(".wrangler/tmp").exists());
        assert!(!shop.join("mine/other.txt").exists());
        assert!(!workers.join("renamed").exists());
        assert!(discover_workers(&workers).is_empty());

        prepare_build_dir(&root, &build, &[]).unwrap();
        assert!(!shop.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
