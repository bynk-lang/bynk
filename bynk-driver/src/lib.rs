//! bynk-driver — the front-end of the `bynk` CLI (#521).
//!
//! Both binaries expose `fmt` and `check` with identical semantics; before
//! this crate each re-implemented the command bodies (and the project-failure
//! flattening layer, and the project-rooting rule) as by-hand copies pinned
//! only by comments and a skip-able parity test. The single implementation
//! lives here, parameterised by the program name that prefixes messages.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bynk_fmt::{FormatOptions, IndentStyle, format_source};
use project::{CompileOptions, ProjectPathsError, try_read_project_paths_with};
use render::LabelHome;

/// The name of the environment a build uses when `--env` is omitted (#3941).
pub use bynk_project::vars::DEFAULT_ENVIRONMENT;
pub mod check_json;
pub mod colour;
pub mod compile_cmd;
pub mod contracts_lock;
pub mod coverage;
pub mod dev_run;
pub mod discovery;
pub mod doc_examples;
pub mod eval;
mod fast_strip;
pub mod fix;
pub mod int_overflow_cmd;
pub mod mutate;
mod mutate_scope;
pub mod npm_install;
pub mod output;
pub mod phase_timing;
pub mod probe;
pub mod progress;
pub mod project;
pub mod remote;
pub mod render;
pub mod run_timeout;
pub mod schema_lock;
pub mod smoke;
pub mod snapshots;
pub mod source_overlay;
pub mod strip;
pub mod test_filter;
pub mod test_json;
pub mod test_runner;
pub mod test_stream;
pub mod tools;
pub mod tsc_report;
pub mod unsafe_html_cmd;

pub use compile_cmd::{
    BuildArgs, BuiltOutput, CliPlatform, CliProfile, CliTarget, CompileArgs, EmitFormat,
    profile_contracts, project_contracts, refuse_release_contracts, refuse_undeployable_project,
    run_build, run_build_resolved, run_compile,
};
pub use output::{write_document, write_modules, write_modules_for_node, write_output};

/// Root a directory project the way every project command should (#46): a
/// `bynk.toml` or a `src/` subdir selects **project** mode, whose flat
/// `[paths] include`/`exclude` layout (v0.113, DECISION S) defaults to the
/// conventional roots that exist (`src`, `tests`) or the project root itself;
/// otherwise the legacy **single-tree** where `<dir>` is itself the root.
/// `check`, `compile`, `test`, and `dev` all route through this so the
/// conventional layout works the same from any of them.
///
/// #1077 (R2.3/T0.7 residue): reads and populates `.sources(...)` itself —
/// `bynk-emit` no longer discovers or reads project files on disk, so this is
/// now the one real place that walk happens for the live CLI path.
///
/// #1081 review: returns `Result` because that walk is real I/O against a
/// user-controlled `bynk.toml` (a missing `include` root, an unreadable
/// directory) — [`discovery::DiscoveryError`], not a panic.
pub fn project_options(input: &Path) -> Result<CompileOptions, discovery::DiscoveryError> {
    if input.join("bynk.toml").exists() || input.join("src").is_dir() {
        let overlay = manifest_overlay(input);
        let paths = try_read_project_paths_with(input, &overlay)
            .unwrap_or_else(|_| project::ProjectPaths::conventional(input));
        // #1890: degrades like `[paths]` above; `try_project_options` refuses.
        let workers = project::try_read_workers_config_with(input, &overlay).unwrap_or_default();
        Ok(options_for_split(input, paths)?
            .compatibility_flags(workers.compatibility_flags)
            .workers_dev(workers.workers_dev)
            .observability(workers.observability)
            .tuning(workers.tuning)
            .asset_files(discovery::list_asset_folder(input)?)
            .embed_files(discovery::list_embed_folder(input)?)
            .fixture_files(discovery::list_fixture_folder(input)?)
            .migration_files(discovery::list_migration_folder(input)?))
    } else {
        let sources = discovery::read_bynk_tree_single(input)?;
        Ok(CompileOptions::single(input.to_path_buf())
            .sources(sources)
            .asset_files(discovery::list_asset_folder(input)?)
            .embed_files(discovery::list_embed_folder(input)?)
            .fixture_files(discovery::list_fixture_folder(input)?)
            .migration_files(discovery::list_migration_folder(input)?))
    }
}

/// [`project_options`], but a malformed `bynk.toml` is an error rather than a
/// silent fall-back to the conventional layout — the one input a user
/// hand-edits that the compiler otherwise reads without checking, after which
/// a cascade of `bynk.uses.unknown_target` errors points at units that
/// plainly exist on disk.
///
/// #1890: project mode also reads `[workers] compatibility_flags` into the
/// options, so every CLI build (`bynk compile`, `bynk dev`/`deploy`, which
/// all come through here) writes the project's flags into `wrangler.toml`.
pub fn try_project_options(input: &Path) -> Result<CompileOptions, ProjectOptionsError> {
    // #1883, slice 1b: the `assets/` folder is listed once here, beside the
    // sources; the build reads only the declared files through it, so
    // `bynk-emit` never touches the disk.
    let asset_files = discovery::list_asset_folder(input)?;
    // #2387, slice 2: the `embeds/` folder, listed the same way.
    let embed_files = discovery::list_embed_folder(input)?;
    // #2841: the `fixtures/` folder, listed the same way.
    let fixture_files = discovery::list_fixture_folder(input)?;
    // P4b (#2608): the `migrations/` folder, listed the same way.
    let migration_files = discovery::list_migration_folder(input)?;
    // #2554: the older contracts each callee still accepts. Read here, with
    // the manifest, so every CLI build (`bynk compile`, `bynk dev`/`deploy`)
    // honours the lock without its own plumbing. An unreadable file is an
    // error, as for the schema lock: absent is the only "accepts nothing".
    let contracts_lock = contracts_lock::read(input).map_err(|e| {
        ProjectOptionsError::ContractsLock(format!(
            "could not read {}: {e}",
            contracts_lock::lock_path(input).display()
        ))
    })?;
    Ok(match project_sources(input, Projects::Separate)? {
        (Some(paths), sources) => {
            let workers = project::try_read_workers_config_with(input, &manifest_overlay(input))?;
            CompileOptions::split(input.to_path_buf(), paths)
                .sources(sources)
                .compatibility_flags(workers.compatibility_flags)
                .workers_dev(workers.workers_dev)
                .observability(workers.observability)
                .tuning(workers.tuning)
                .asset_files(asset_files)
                .embed_files(embed_files)
                .fixture_files(fixture_files)
                .migration_files(migration_files.clone())
                .contracts_lock(contracts_lock)
        }
        (None, sources) => CompileOptions::single(input.to_path_buf())
            .sources(sources)
            .asset_files(asset_files)
            .embed_files(embed_files)
            .fixture_files(fixture_files)
            .migration_files(migration_files)
            .contracts_lock(contracts_lock),
    })
}

/// The `.bynk` files [`try_project_options`] reads for the directory `input`,
/// sorted: what `check`, `test` and `compile` see. #1753: `fmt` expands a
/// directory argument through this, so `fmt --check <dir>` and
/// `check <dir>` cover the same files.
pub fn project_source_files(input: &Path) -> Result<Vec<PathBuf>, ProjectOptionsError> {
    let (_, sources) = project_sources(input, Projects::Separate)?;
    let mut files: Vec<PathBuf> = sources.into_keys().collect();
    files.sort();
    Ok(files)
}

/// [`project_source_files`] for `fmt`: a directory of projects with no manifest
/// of its own is formatted as one tree (#3242). Formatting reads no fixtures or
/// migrations and takes each file's `[fmt]` settings from its own project, so
/// walking through a project boundary is harmless, unlike compiling across it.
fn fmt_source_files(input: &Path) -> Result<Vec<PathBuf>, ProjectOptionsError> {
    let (_, sources) = project_sources(input, Projects::AsOneTree)?;
    let mut files: Vec<PathBuf> = sources.into_keys().collect();
    files.sort();
    Ok(files)
}

/// #3242: how [`project_sources`] treats a directory with no manifest of its own
/// that holds other projects.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Projects {
    /// What compiling needs: a nested `bynk.toml` marks another project, so it
    /// is not walked, and a directory that is no project and holds several is
    /// refused ([`ProjectOptionsError::NestedProjects`]).
    Separate,
    /// What formatting can do: one tree, nested projects and all.
    AsOneTree,
}

/// [`try_project_options`]' rooting and walk, shared with
/// [`project_source_files`] so the two can't disagree on which files a
/// directory holds. A `bynk.toml` or a `src/` subdir selects project mode,
/// returning its `[paths]` layout alongside the sources; otherwise `input` is
/// a single tree and the layout is `None`.
fn project_sources(
    input: &Path,
    projects: Projects,
) -> Result<(Option<project::ProjectPaths>, HashMap<PathBuf, String>), ProjectOptionsError> {
    if input.join("bynk.toml").exists() || input.join("src").is_dir() {
        let overlay = manifest_overlay(input);
        // #1665: an unknown table is refused here, on the CLIs' path, before
        // `[paths]` is read. (The language server reads `[paths]` alone.)
        project::check_manifest(input, &overlay)?;
        // #2207 (decision C): a workspace root is not a project. Walking it as
        // one would read every member's sources as a single tree.
        if project::is_workspace_root(input) {
            return Err(ProjectPathsError::WorkspaceRoot.into());
        }
        let paths = try_read_project_paths_with(input, &overlay)?;
        let sources = split_sources(input, &paths, projects)?;
        if projects == Projects::Separate {
            note_skipped_projects(
                input,
                &project::Roots::Split {
                    project_root: input.to_path_buf(),
                    paths: paths.clone(),
                },
            );
        }
        Ok((Some(paths), sources))
    } else if projects == Projects::AsOneTree {
        Ok((None, discovery::read_bynk_tree_across_projects(input)?))
    } else {
        // #3242: no manifest here. If none is above either, this directory is
        // not a project, and a tree of projects would compile as one program
        // against the wrong roots (fixtures, migrations, `[paths]`, `[check]`).
        // Say so rather than produce errors that don't name the cause.
        let nested = bynk_project::nested_projects(input, &[]);
        if !nested.is_empty() && !has_manifest_above(input) {
            return Err(ProjectOptionsError::NestedProjects {
                root: input.to_path_buf(),
                projects: nested,
            });
        }
        let sources = discovery::read_bynk_tree_single(input)?;
        note_skipped_nested_projects(input, &nested);
        Ok((None, sources))
    }
}

/// Whether a `bynk.toml` sits above `dir` (not in it): `dir` is then inside a
/// project, even if it has no manifest of its own.
fn has_manifest_above(dir: &Path) -> bool {
    let Ok(abs) = dir.canonicalize() else {
        return false;
    };
    abs.ancestors()
        .skip(1)
        .any(|a| a.join("bynk.toml").is_file())
}

/// #3242: the one-line note for a nested project discovery stepped over, once
/// per project per process, so a command that reads a tree twice says it once.
fn note_skipped_nested_projects(root: &Path, nested: &[PathBuf]) {
    static SAID: std::sync::Mutex<Option<std::collections::HashSet<PathBuf>>> =
        std::sync::Mutex::new(None);
    for project in nested {
        if !bynk_project::holds_bynk_source(project) {
            continue;
        }
        let first = SAID
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(Default::default)
            .insert(project.clone());
        if first {
            crate::emsg!(
                "bynk: note: skipped `{}`: it has its own bynk.toml, so it is a separate project; run the command inside it",
                shown(project.strip_prefix(root).map_or(project.as_path(), |p| p))
            );
        }
    }
}

/// [`note_skipped_nested_projects`] for a manifest-backed project: the projects
/// nested under any of its `include` trees.
fn note_skipped_projects(root: &Path, roots: &project::Roots) {
    let excludes = roots.excludes();
    let mut nested: Vec<PathBuf> = Vec::new();
    for (tree, _) in roots.trees() {
        nested.extend(bynk_project::nested_projects(&tree, &excludes));
    }
    nested.sort();
    nested.dedup();
    note_skipped_nested_projects(root, &nested);
}

/// `bynk.toml`'s own content, keyed exactly as [`try_read_project_paths_with`]
/// looks it up (`project_root.join("bynk.toml")`, unmodified — the literal-path
/// branch of `discovery::read_source`'s overlay lookup, so this never needs to
/// match a canonicalised key).
///
/// #1077 review: without this, both entry points above read `bynk.toml`
/// through `bynk-emit`'s own disk-fallback (`read_source`'s `fs::read_to_string`
/// on an overlay miss) — the one on-disk read #1081 left the CLI path still
/// implicitly depending on `bynk-emit` for, despite that PR's claim of a fully
/// fallback-free CLI path. A missing/unreadable `bynk.toml` yields an empty
/// overlay, which `try_read_project_paths_with` already treats as "no
/// manifest" (falls back to the conventional layout) — the same degrade
/// `try_read_project_paths` itself provides.
fn manifest_overlay(input: &Path) -> HashMap<PathBuf, String> {
    let toml_path = input.join("bynk.toml");
    match fs::read_to_string(&toml_path) {
        Ok(text) => HashMap::from([(toml_path, text)]),
        Err(_) => HashMap::new(),
    }
}

/// The split-layout half of `project_options`: walk the project's sources
/// ([`split_sources`]) and hand them to `CompileOptions::split` alongside the
/// layout.
fn options_for_split(
    input: &Path,
    paths: project::ProjectPaths,
) -> Result<CompileOptions, discovery::DiscoveryError> {
    let sources = split_sources(input, &paths, Projects::Separate)?;
    Ok(CompileOptions::split(input.to_path_buf(), paths).sources(sources))
}

/// The sources of a project rooted at `input` with layout `paths`: build the
/// one `Roots` value the project resolves to and walk exactly that (via
/// [`discovery::sources_for_roots`] — #1081 review, so the CLI's walk can't
/// drift from what `Roots::trees`/`Roots::excludes` themselves say). The one
/// copy of the split-layout walk, shared by [`project_options`] and
/// [`try_project_options`]/[`project_source_files`] (#1755 review).
fn split_sources(
    input: &Path,
    paths: &project::ProjectPaths,
    projects: Projects,
) -> Result<HashMap<PathBuf, String>, discovery::DiscoveryError> {
    let roots = project::Roots::Split {
        project_root: input.to_path_buf(),
        paths: paths.clone(),
    };
    match projects {
        Projects::Separate => discovery::sources_for_roots(&roots),
        Projects::AsOneTree => discovery::sources_for_roots_across_projects(&roots),
    }
}

/// Why [`try_project_options`] could not produce a usable [`CompileOptions`]:
/// either the manifest itself is unreadable ([`ProjectPathsError`]), or a
/// well-formed manifest names a project tree that can't be walked
/// ([`discovery::DiscoveryError`]) — #1081 review.
#[derive(Debug)]
pub enum ProjectOptionsError {
    Paths(ProjectPathsError),
    Discovery(discovery::DiscoveryError),
    /// #2554: `bynk.contracts.lock` exists but could not be read.
    ContractsLock(String),
    /// #3242: the directory has no `bynk.toml`, nor does any above it, but
    /// projects with their own manifests are nested below.
    NestedProjects {
        root: PathBuf,
        projects: Vec<PathBuf>,
    },
}

impl std::fmt::Display for ProjectOptionsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paths(e) => write!(f, "{e}"),
            Self::Discovery(e) => write!(f, "{e}"),
            Self::ContractsLock(e) => write!(f, "{e}"),
            Self::NestedProjects { root, projects } => {
                write!(f, "{}", nested_projects_message(root, projects, true))
            }
        }
    }
}

impl ProjectOptionsError {
    /// The message, for a command that cannot take `--each` (#3274): the
    /// refusal of a directory of projects then advises only running inside one
    /// or adding a root manifest. Every other error reads as [`std::fmt::Display`] does,
    /// and so does a directory of projects for `check` and `test`, which can.
    pub fn render(&self, each_applies: bool) -> String {
        match self {
            Self::NestedProjects { root, projects } => {
                nested_projects_message(root, projects, each_applies)
            }
            other @ (Self::Paths(_) | Self::Discovery(_) | Self::ContractsLock(_)) => {
                other.to_string()
            }
        }
    }
}

/// #3242/#3274: the refusal of a directory that is not a project but holds some.
fn nested_projects_message(root: &Path, projects: &[PathBuf], each_applies: bool) -> String {
    const SHOWN: usize = 5;
    let names: Vec<String> = projects
        .iter()
        .take(SHOWN)
        .map(|p| format!("`{}`", shown(p.strip_prefix(root).unwrap_or(p))))
        .collect();
    let more = projects.len().saturating_sub(SHOWN);
    format!(
        "`{}` is not a project (no `bynk.toml` here or above) but holds {} that have their own: {}{}.\n\
         Run the command inside one of them, {}or add a `bynk.toml` here with\n\
         \n    [workspace]\n    members = [\"*\"]\n\n\
         to {}",
        dir_label(root),
        if projects.len() == 1 {
            "a project".to_string()
        } else {
            format!("{} projects", projects.len())
        },
        names.join(", "),
        if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        },
        if each_applies {
            "pass `--each` to run it over each, "
        } else {
            ""
        },
        if each_applies {
            "keep that choice in the repository"
        } else {
            "run it over each"
        },
    )
}

/// A directory as a message names it: `.` rather than an empty string.
fn dir_label(dir: &Path) -> String {
    match shown(dir) {
        s if s.is_empty() => ".".to_string(),
        s => s,
    }
}

impl std::error::Error for ProjectOptionsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            // `ProjectPathsError` doesn't itself implement `Error` (no
            // further cause to chain to — it's already a leaf).
            Self::Paths(_) | Self::ContractsLock(_) | Self::NestedProjects { .. } => None,
            Self::Discovery(e) => Some(e),
        }
    }
}

impl From<ProjectPathsError> for ProjectOptionsError {
    fn from(e: ProjectPathsError) -> Self {
        Self::Paths(e)
    }
}

impl From<discovery::DiscoveryError> for ProjectOptionsError {
    fn from(e: discovery::DiscoveryError) -> Self {
        Self::Discovery(e)
    }
}

/// Render a project build failure with per-file ariadne context, exactly as
/// single-file mode had rich rendering. Unattributed (project-level) errors
/// keep the plain form.
///
/// This is the **flattening layer** (ADR 0100): it attributes each
/// `AttributedError` to its file snapshot and delegates the actual rendering to
/// [`crate::render::print_errors`]. The `ProjectFailure → CompileError` flattening
/// stays here, above the `render` module, so there is no `render → emit` edge.
pub fn print_project_failure(failure: &project::ProjectFailure) {
    for ae in failure.errors.iter().filter(|ae| !is_hint(ae)) {
        match attributed_snapshot(ae, &failure.snapshots, &failure.display_root) {
            Some((label, text)) => {
                print_attributed(ae, &label, text, &failure.snapshots, &failure.display_root);
            }
            None => {
                eprintln!("[{}] {}", ae.error.category, ae.error.message);
                for note in &ae.error.notes {
                    crate::emsg!("  note: {note}");
                }
                // Finding #47: a label's text still surfaces even with no
                // file to underline it against.
                for (_, label) in &ae.error.labels {
                    eprintln!("  label: {label}");
                }
            }
        }
    }
}

/// #2838: a hint is for the editor and machine-readable surfaces; the terminal
/// reports (`check`, `build`) leave it out.
fn is_hint(ae: &project::AttributedError) -> bool {
    bynk_syntax::Severity::for_error(&ae.error) == bynk_syntax::Severity::Hint
}

/// v0.89 (ADR 0117): print a successful build's non-failing warnings, with
/// real per-file ariadne context now that a successful build's `snapshots`
/// (mirroring `ProjectFailure::snapshots`) make that possible. A warning whose
/// source isn't attributable (or doesn't fit the snapshot) falls back to the
/// plain `warning[<category>]: <message>` form.
pub fn print_project_warnings(
    warnings: &[project::AttributedError],
    snapshots: &[(PathBuf, String)],
    display_root: &Path,
) {
    for w in warnings.iter().filter(|w| !is_hint(w)) {
        match attributed_snapshot(w, snapshots, display_root) {
            Some((label, text)) => print_attributed(w, &label, text, snapshots, display_root),
            None => {
                let where_ = w
                    .source_path
                    .as_deref()
                    .map(|p| format!("{}: ", p.to_string_lossy().replace('\\', "/")))
                    .unwrap_or_default();
                eprintln!("{where_}warning[{}]: {}", w.error.category, w.error.message);
                for note in &w.error.notes {
                    crate::emsg!("  note: {note}");
                }
                for (_, label) in &w.error.labels {
                    eprintln!("  label: {label}");
                }
            }
        }
    }
}

/// [`print_project_warnings`]'s `--format short` analogue: one
/// `path:line:col: warning[category]: message` line per warning, falling
/// back to `warning[category]: message` when unattributed. Strictly one
/// line per warning throughout (like [`crate::render::render_errors_short`],
/// this mirrors the VS Code problem-matcher's contract), so — unlike
/// [`print_project_warnings`] — finding #47 doesn't reach this one.
pub fn print_project_warnings_short(
    warnings: &[project::AttributedError],
    snapshots: &[(PathBuf, String)],
    display_root: &Path,
) {
    for w in warnings.iter().filter(|w| !is_hint(w)) {
        match attributed_snapshot(w, snapshots, display_root) {
            Some((label, text)) => {
                eprintln!("{}", crate::render::short_line(&label, text, &w.error))
            }
            // Every entry in `warnings` is warning-severity by construction
            // (ADR 0117's own split), so `severity_word` here is always
            // "warning" — read off the shared helper (finding #48) rather
            // than hardcoding the string a second time.
            None => eprintln!(
                "{}[{}]: {}",
                crate::render::severity_word(&w.error),
                w.error.category,
                w.error.message
            ),
        }
    }
}

/// The `(label, source text)` an `AttributedError`'s `source_path` resolves
/// to in `snapshots`, if any — the one attribution lookup every renderer in
/// this file shares (finding #48; previously `print_project_failure` and
/// [`project_failure_short_lines`] each hand-rolled their own copy).
///
/// #1772: the label is the file's path as typed from the working directory
/// ([`display_path`]), not its identity path. `snapshots` stay keyed by
/// identity.
///
/// #5632: an error that carries its file's text (`bynk.toml`, which is no
/// project source) resolves to that.
fn attributed_snapshot<'a>(
    ae: &'a project::AttributedError,
    snapshots: &'a [(PathBuf, String)],
    display_root: &Path,
) -> Option<(String, &'a str)> {
    let path = ae.source_path.as_deref()?;
    let text = match &ae.text {
        Some(text) => text,
        None => snapshots
            .iter()
            .find(|(p, _)| p.as_path() == path)
            .map(|(_, t)| t.as_str())?,
    };
    Some((display_path(display_root, path), text))
}

/// Render `ae` with ariadne against its own file's `text` (shown as `label`),
/// each secondary label against the file it lies in: a "previously declared
/// here" in a sibling file of a multi-file unit is drawn in a snippet of that
/// file, from `snapshots`, not at the same offsets in this one. A label into a
/// first-party unit (#1956) is drawn against that unit's own source, named by
/// its bare identity path (`bynk.bynk`) — it is not under the project root, so
/// [`display_path`] would name a file that doesn't exist. A label whose file
/// has no text becomes a note.
fn print_attributed(
    ae: &project::AttributedError,
    label: &str,
    text: &str,
    snapshots: &[(PathBuf, String)],
    display_root: &Path,
) {
    let others: Vec<Option<(String, &str)>> = (0..ae.error.labels.len())
        .map(|i| match ae.label_file(i) {
            project::LabelFile::Other(path) => snapshots
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, t)| (display_path(display_root, path), t.as_str())),
            project::LabelFile::FirstParty {
                identity_path,
                source,
            } => Some(((*identity_path).to_string(), *source)),
            project::LabelFile::Primary | project::LabelFile::Unavailable => None,
        })
        .collect();
    let homes: Vec<LabelHome<'_>> = others
        .iter()
        .enumerate()
        .map(|(i, other)| match (ae.label_file(i), other) {
            (project::LabelFile::Primary, _) => LabelHome::Primary,
            (_, Some((filename, source))) => LabelHome::File { filename, source },
            (_, None) => LabelHome::Unavailable,
        })
        .collect();
    crate::render::print_error_in(&ae.error, text, label, &homes, crate::colour::stderr());
}

/// #1772: the path a diagnostic names, as a user would type it from the
/// working directory: the build's root as the caller spelled it, joined with
/// the file's identity path (relative to that root). A relative root is
/// already relative to the working directory; an absolute one (`bynk dev`
/// resolves the project root) is shown relative to the working directory when
/// it lies inside it. This matches the path `fmt` reports for the same file,
/// so a problem matcher resolving against the working directory finds it.
/// Separators print as `/` on every platform.
///
/// #1774 review: a `.` component is dropped (`bynk check`'s default input is
/// `.`, and `Roots::trees` already keeps `./` out of identity paths for the
/// same reason), and an absolute path is compared against the cwd both as
/// given and canonicalised, since a canonical root on Windows is a verbatim
/// `\\?\C:\…` path that a plain cwd never prefixes. One that still isn't
/// under the cwd is shown absolute, without a verbatim prefix.
pub fn display_path(display_root: &Path, identity: &Path) -> String {
    use std::path::Component;
    let joined: PathBuf = display_root
        .join(identity)
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let shown = if joined.is_absolute() {
        let cwd = std::env::current_dir().ok();
        let canonical_cwd = cwd.as_ref().and_then(|c| c.canonicalize().ok());
        cwd.iter()
            .chain(canonical_cwd.iter())
            .find_map(|base| joined.strip_prefix(base).ok().map(Path::to_path_buf))
            .unwrap_or(joined)
    } else {
        joined
    };
    let text = shown.to_string_lossy().replace('\\', "/");
    // A verbatim prefix (`//?/C:/…`, `//?/UNC/server/…`) is Windows-internal.
    if let Some(unc) = text.strip_prefix("//?/UNC/") {
        format!("//{unc}")
    } else if let Some(rest) = text.strip_prefix("//?/") {
        rest.to_string()
    } else {
        text
    }
}

/// #1774: a path the user named directly (a `fmt` input, a single-file
/// `check`), shown by the same rule as [`display_path`], so `fmt` and `check`
/// print one file identically on every platform. On Windows a directory's
/// expansion joined `\` onto a `/`-typed input, giving mixed separators.
fn shown(path: &Path) -> String {
    display_path(Path::new(""), path)
}

/// The project-failure analogue of [`crate::render::print_errors_short`]: each
/// attributed error is positioned against its file's snapshot; an unattributed
/// (project-level) error falls back to `<severity>[<category>]: <message>`.
pub fn print_project_failure_short(failure: &project::ProjectFailure) {
    // #2838: the lines keep hints for the machine consumers that re-parse them
    // (the `test --format json` document); the terminal drops them.
    for ae in failure.errors.iter().filter(|ae| !is_hint(ae)) {
        eprintln!("{}", failure_short_line(failure, ae));
    }
}

/// The string form of [`print_project_failure_short`]: one `path:line:col:
/// severity[category]: message` line per attributed error (an unattributed
/// project-level error falls back to `severity[category]: message`). Backs both
/// the printer above and the `bynk test --format json` compile-error document,
/// whose `diagnostics` the VS Code `bynk` problem-matcher re-parses — each
/// `Vec` entry is exactly one line by that contract, so unlike the other
/// renderers in this file this one deliberately does *not* grow note/label
/// continuation lines (finding #47): doing so would break a machine consumer
/// that re-parses every entry as a single diagnostic line.
///
/// The flattening layer (ADR 0100): it delegates the per-error formatting to
/// [`crate::render::short_line`] / [`crate::render::severity_word`], and the
/// attribution lookup to the crate-private `attributed_snapshot` (finding #48).
pub fn project_failure_short_lines(failure: &project::ProjectFailure) -> Vec<String> {
    failure
        .errors
        .iter()
        .map(|ae| failure_short_line(failure, ae))
        .collect()
}

/// One error of `failure` as its single `--format short` line.
fn failure_short_line(failure: &project::ProjectFailure, ae: &project::AttributedError) -> String {
    match attributed_snapshot(ae, &failure.snapshots, &failure.display_root) {
        Some((label, text)) => crate::render::short_line(&label, text, &ae.error),
        None => format!(
            "{}[{}]: {}",
            crate::render::severity_word(&ae.error),
            ae.error.category,
            ae.error.message
        ),
    }
}

/// Render every diagnostic from a [`project::ProjectCheck`] (finding #64) with
/// the same per-file ariadne context [`print_project_failure`] gives its own,
/// errors-only list. Unlike that renderer, a `ProjectCheck`'s list can
/// legitimately mix both severities — the unattributed fallback line names its
/// actual severity ([`crate::render::severity_word`]) rather than
/// `print_project_failure`'s bare `[category]: message` (silently correct only
/// because that list is errors-only by construction).
pub fn print_project_check(check: &project::ProjectCheck) {
    for ae in check.errors.iter().filter(|ae| !is_hint(ae)) {
        match attributed_snapshot(ae, &check.snapshots, &check.display_root) {
            Some((label, text)) => {
                print_attributed(ae, &label, text, &check.snapshots, &check.display_root);
            }
            None => {
                eprintln!(
                    "{}[{}]: {}",
                    crate::render::severity_word(&ae.error),
                    ae.error.category,
                    ae.error.message
                );
                for note in &ae.error.notes {
                    crate::emsg!("  note: {note}");
                }
                for (_, label) in &ae.error.labels {
                    eprintln!("  label: {label}");
                }
            }
        }
    }
}

/// [`print_project_check`]'s `--format short` analogue, mirroring
/// [`project_failure_short_lines`].
pub fn project_check_short_lines(check: &project::ProjectCheck) -> Vec<String> {
    check
        .errors
        .iter()
        .filter(|ae| !is_hint(ae))
        .map(|ae| project_error_short_line(check, ae))
        .collect()
}

/// One error of `check` as a `path:line:col: severity[category]: message` line
/// (the message alone when the error has no source file).
pub fn project_error_short_line(
    check: &project::ProjectCheck,
    ae: &project::AttributedError,
) -> String {
    match attributed_snapshot(ae, &check.snapshots, &check.display_root) {
        Some((label, text)) => crate::render::short_line(&label, text, &ae.error),
        None => format!(
            "{}[{}]: {}",
            crate::render::severity_word(&ae.error),
            ae.error.category,
            ae.error.message
        ),
    }
}

/// #4123: record that an input could not be checked (see
/// [`check_json::Collector::incomplete`]).
fn mark_unchecked(sink: Option<&mut check_json::Collector>) {
    if let Some(sink) = sink {
        sink.incomplete = true;
    }
}

/// #4123: a project check's diagnostics, hints included, for a machine format.
/// Each is positioned against its own file's text; a secondary label against
/// the file it lies in, as [`print_attributed`] draws it, and one whose file has
/// no text is kept without positions.
fn collect_project_check(check: &project::ProjectCheck, out: &mut Vec<check_json::Diagnostic>) {
    use check_json::{Home, diagnostic};
    for ae in &check.errors {
        let label_names: Vec<Option<(String, &str)>> = (0..ae.error.labels.len())
            .map(|i| match ae.label_file(i) {
                project::LabelFile::Other(path) => check
                    .snapshots
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, t)| (display_path(&check.display_root, path), t.as_str())),
                project::LabelFile::FirstParty {
                    identity_path,
                    source,
                } => Some(((*identity_path).to_string(), *source)),
                project::LabelFile::Primary | project::LabelFile::Unavailable => None,
            })
            .collect();
        let primary = attributed_snapshot(ae, &check.snapshots, &check.display_root);
        let primary = primary.as_ref().map(|(name, text)| Home::new(name, text));
        let others: Vec<Option<Home<'_>>> = label_names
            .iter()
            .map(|n| n.as_ref().map(|(name, text)| Home::new(name, text)))
            .collect();
        let labels: Vec<Option<&Home<'_>>> = (0..ae.error.labels.len())
            .map(|i| match ae.label_file(i) {
                project::LabelFile::Primary => primary.as_ref(),
                project::LabelFile::Other(_)
                | project::LabelFile::FirstParty { .. }
                | project::LabelFile::Unavailable => others[i].as_ref(),
            })
            .collect();
        out.push(diagnostic(&ae.error, primary.as_ref(), &labels));
    }
}

/// [`print_project_check`] via [`project_check_short_lines`].
pub fn print_project_check_short(check: &project::ProjectCheck) {
    for line in project_check_short_lines(check) {
        eprintln!("{line}");
    }
}

/// How `--indent` spells the two [`IndentStyle`] variants. The words match the
/// `[fmt] indent` key in `bynk.toml`, which the language server already reads,
/// so a project states the same choice the same way in either place.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentKind {
    /// One tab per nesting level. The default — a reader sets their own tab
    /// width in the editor, which space indentation takes away from them.
    Tab,
    /// `--indent-width` spaces per nesting level.
    Spaces,
}

/// The `fmt` subcommand's arguments, flattened by
/// `bynk::cli` so the two spell one contract rather than two copies of it (the
/// [`test_runner::TestArgs`] pattern, findings #40/#72). Field docs here are
/// the CLI help text for both commands' flags.
///
/// Every style field is an `Option`, and deliberately carries no clap
/// `default_value` (#972). The three sources are layered — spec default, then
/// the project's `bynk.toml` `[fmt]`, then the flag — and a clap default would
/// make "the user asked for 100" indistinguishable from "the user said
/// nothing", so a manifest's `max_line_width = 120` would be overwritten by a
/// flag nobody passed. `None` means *defer to the layer below*.
#[derive(clap::Args, Debug)]
pub struct FmtArgs {
    /// Files or directories to format. A directory formats the `.bynk` files
    /// `check` would read in it: a project root's `[paths] include` trees minus
    /// `exclude`, a workspace root's members, or any other directory walked
    /// recursively. With none, formats the project holding the working
    /// directory (the same files `check` reads); outside a project that is an
    /// error. Use `-` for stdin → stdout.
    pub inputs: Vec<PathBuf>,
    /// Check formatting without writing changes. Exits non-zero if any
    /// file is not already canonical.
    #[arg(long)]
    pub check: bool,
    /// Indent with tabs or spaces. Defaults to the project's `[fmt] indent`,
    /// or tabs.
    #[arg(long, value_enum)]
    pub indent: Option<IndentKind>,
    /// Spaces per nesting level, with spaces indentation. Defaults to the
    /// project's `[fmt] indent_width`, or 2. Rejected when the effective
    /// indentation is tabs, where it would have no effect.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(0..=64))]
    pub indent_width: Option<u8>,
    /// Soft target line width in columns. A construct wider than this wraps
    /// across lines where the grammar allows; one with no break point in it
    /// (a long string literal) is left long. Defaults to the project's
    /// `[fmt] max_line_width`, or 100.
    #[arg(long, value_name = "COLUMNS", value_parser = clap::value_parser!(u32).range(1..))]
    pub max_line_width: Option<u32>,
    /// Emit a trailing comma in multi-line records, sums, list literals and
    /// `exports` clauses. Overrides a project's `trailing_comma = false`, and
    /// overrides an earlier `--no-trailing-comma`.
    #[arg(long, overrides_with = "no_trailing_comma")]
    pub trailing_comma: bool,
    /// Omit the trailing comma in multi-line records, sums, list literals and
    /// `exports` clauses. (Parameter and argument lists never carry one — the
    /// grammar rejects it — regardless of this flag.)
    #[arg(long, overrides_with = "trailing_comma")]
    pub no_trailing_comma: bool,
    /// Ignore the project's `bynk.toml` `[fmt]` section and format to the
    /// canonical style, plus whatever flags this run passes. For a script that
    /// wants one fixed rendering whatever project it is pointed at.
    #[arg(long)]
    pub no_config: bool,
}

impl FmtArgs {
    /// Layer these arguments over `base` — the manifest-resolved options for
    /// the file about to be formatted — or report why they describe nothing
    /// usable. A field the run did not state leaves `base` untouched.
    pub fn apply_to(&self, base: FormatOptions) -> Result<FormatOptions, String> {
        // The width already in `base` (from `[fmt] indent_width`, or the spec
        // default), so `--indent spaces` alone over a manifest's `indent_width
        // = 4` lands on four spaces rather than resetting to two.
        let base_width = match base.indent {
            IndentStyle::Spaces(n) => Some(n),
            IndentStyle::Tab => None,
        };
        let kind = self.indent.unwrap_or(match base.indent {
            IndentStyle::Tab => IndentKind::Tab,
            IndentStyle::Spaces(_) => IndentKind::Spaces,
        });
        let indent = match (kind, self.indent_width) {
            (IndentKind::Tab, None) => IndentStyle::Tab,
            // A width alongside tab indentation is silently meaningless, which
            // is exactly the kind of ignored flag that costs an hour to
            // notice. Say so instead — naming the *effective* indentation,
            // since it may have come from the manifest rather than this run.
            (IndentKind::Tab, Some(_)) => {
                return Err(
                    "`--indent-width` applies only to spaces indentation, and this run resolves \
                     to tabs (pass `--indent spaces`, or set `[fmt] indent` in bynk.toml)"
                        .to_string(),
                );
            }
            // 2 matches the `bynk.toml` `[fmt] indent_width` fallback, so the
            // CLI and the editor agree from the same words.
            (IndentKind::Spaces, width) => IndentStyle::Spaces(width.or(base_width).unwrap_or(2)),
        };
        Ok(FormatOptions {
            indent,
            max_line_width: self.max_line_width.unwrap_or(base.max_line_width),
            // Neither flag set defers to `base`; clap's `overrides_with` pair
            // makes the last one given win.
            trailing_comma: if self.no_trailing_comma {
                false
            } else if self.trailing_comma {
                true
            } else {
                base.trailing_comma
            },
        })
    }
}

/// Why a run could not settle on the options to format an input with.
enum FmtOptionsError {
    /// The project's `bynk.toml` `[fmt]` section is unusable.
    Manifest(PathBuf, bynk_fmt::ConfigError),
    /// #1665: the project's `bynk.toml` has a table (or a `[project]`/`[lsp]`
    /// key) it doesn't define.
    ManifestTables(PathBuf, project::ProjectPathsError),
    /// The flags this run passed contradict each other or the manifest.
    Args(String),
}

impl std::fmt::Display for FmtOptionsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Named, because the manifest governing a file is not necessarily
            // the one in the working directory.
            Self::Manifest(path, e) => write!(f, "{}: {e}", path.display()),
            Self::ManifestTables(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Args(e) => write!(f, "{e}"),
        }
    }
}

/// Per-directory memo of the `[fmt]` section governing an input.
///
/// A run typically formats many files under one project (`fmt src/*.bynk`), so
/// the upward walk for `bynk.toml` and its parse happen once per starting
/// directory rather than once per file.
struct ManifestCache {
    /// `--no-config`: skip discovery entirely and hand back the spec defaults.
    disabled: bool,
    by_dir: std::collections::HashMap<PathBuf, FormatOptions>,
}

impl ManifestCache {
    fn new(disabled: bool) -> Self {
        Self {
            disabled,
            by_dir: std::collections::HashMap::new(),
        }
    }

    /// The options `input` inherits from its project, before this run's flags.
    fn options_for(&mut self, input: &Path) -> Result<FormatOptions, FmtOptionsError> {
        if self.disabled {
            return Ok(FormatOptions::default());
        }
        // Stdin carries no path to search from; the working directory is the
        // only project context a pipe has.
        let start: PathBuf = if input.as_os_str() == "-" {
            PathBuf::from(".")
        } else {
            match input.parent() {
                // A bare `x.bynk` has an empty parent, which is the cwd.
                Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
                _ => PathBuf::from("."),
            }
        };
        // Absolutise before walking. A relative start has no ancestors to walk
        // *through*: `Path::new("src").parent()` is `""` and `""`'s parent is
        // `None`, so the search stops at the working directory and never
        // reaches the project root above it. Run from `src/`, `fmt calc.bynk`
        // therefore missed the very manifest `fmt src/calc.bynk` from the root
        // found — silently formatting to the canonical style, and (under
        // `--check`) gating CI on a style the editor never produces. Joining
        // onto the cwd also collapses `src` and `/abs/src` to one cache key.
        //
        // `current_dir()` rather than `std::path::absolute`: same result here,
        // and it does not raise the crate's MSRV.
        let start = std::env::current_dir()
            .map(|cwd| cwd.join(&start))
            .unwrap_or(start);
        if let Some(hit) = self.by_dir.get(&start) {
            return Ok(*hit);
        }
        let opts = match bynk_fmt::find_manifest(&start) {
            None => FormatOptions::default(),
            Some(manifest) => {
                let text = std::fs::read_to_string(&manifest).map_err(|e| {
                    FmtOptionsError::Manifest(
                        manifest.clone(),
                        bynk_fmt::ConfigError::Read(e.to_string()),
                    )
                })?;
                // `[fmt]` first: its reader owns the detailed TOML parse error
                // and its own keys. #1665: then the manifest's table set.
                let config = bynk_fmt::FmtConfig::from_manifest_str(&text)
                    .map_err(|e| FmtOptionsError::Manifest(manifest.clone(), e))?;
                let options = config.apply(FormatOptions::default());
                // #2207: path-aware, so a workspace member's own
                // `[registries]` or `[workspace]` is refused here as in `check`.
                let root = manifest.parent().unwrap_or(Path::new("."));
                project::check_manifest(root, &HashMap::from([(root.join("bynk.toml"), text)]))
                    .map_err(|e| FmtOptionsError::ManifestTables(manifest, e))?;
                options
            }
        };
        self.by_dir.insert(start, opts);
        Ok(opts)
    }
}

/// #3826: the project a `bynk check` directory belongs to. A directory with no `bynk.toml` of its
/// own, inside a project's source trees, is checked as that project, as `cargo` and `tsc` do, so a
/// `bynk check src` reads the manifest (its `[unstable] allow`, its `[paths]`) rather than checking
/// `src` as a bare tree. Returns the project root, as a path that reads from where the command
/// ran (`.`, `..`, or a path under the working directory), and `None` (the directory is checked as
/// itself) when `input` is a file, has its own manifest or its own `src/` (which already select
/// project mode), sits in no project, sits in a workspace root (not a project), or is not under
/// one of the project's `[paths] include` trees, or is under an `exclude`d one: the project would
/// not read it, so checking the project would check something else.
pub fn enclosing_check_project(input: &Path) -> Option<PathBuf> {
    if !input.is_dir() || input.join("bynk.toml").is_file() || input.join("src").is_dir() {
        return None;
    }
    let abs = std::fs::canonicalize(input).ok()?;
    let root = bynk_fmt::find_manifest(&abs)?.parent()?.to_path_buf();
    if project::is_workspace_root(&root) {
        return None;
    }
    // An unreadable manifest redirects too: the project check is what reports it.
    if let Ok(paths) = try_read_project_paths_with(&root, &manifest_overlay(&root)) {
        let under = |trees: &[PathBuf]| {
            trees.iter().any(|t| {
                std::fs::canonicalize(root.join(t)).is_ok_and(|tree| abs.starts_with(tree))
            })
        };
        if !under(&paths.include) || under(&paths.exclude) {
            return None;
        }
    }
    let cwd = std::env::current_dir()
        .ok()
        .and_then(|c| std::fs::canonicalize(c).ok());
    Some(match cwd {
        Some(cwd) if cwd.starts_with(&root) => {
            let depth = cwd.strip_prefix(&root).ok()?.components().count();
            if depth == 0 {
                PathBuf::from(".")
            } else {
                (0..depth).map(|_| "..").collect()
            }
        }
        Some(cwd) if root.starts_with(&cwd) => root.strip_prefix(&cwd).ok()?.to_path_buf(),
        _ => root,
    })
}

/// #3826: what `bynk check <input>` checks: the enclosing project of [`enclosing_check_project`],
/// else `input` itself. `each` asks for a directory of projects, which is refused inside one, so
/// it is never redirected. Resolved once per run, so the check and `--emit` agree on the target.
pub fn check_target(input: &Path, each: bool) -> PathBuf {
    if each {
        return input.to_path_buf();
    }
    enclosing_check_project(input).unwrap_or_else(|| input.to_path_buf())
}

/// #4124: the nearest ancestor of the working directory holding a `bynk.toml`,
/// as a path relative to it (`.`, `..`, `../..`), so the files `fmt` names and
/// reports read the way a typed `bynk fmt <dir>` would. The search is
/// [`bynk_fmt::find_manifest`], the one [`ManifestCache::options_for`] uses for
/// the `[fmt]` style, so a run's file set and its style come from one manifest.
fn enclosing_project_root() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let manifest = bynk_fmt::find_manifest(&cwd)?;
    let root = manifest.parent()?;
    let depth = cwd.strip_prefix(root).ok()?.components().count();
    Some(if depth == 0 {
        PathBuf::from(".")
    } else {
        (0..depth).map(|_| "..").collect()
    })
}

/// The `fmt` command body run by `bynk fmt`: each input is
/// formatted and rewritten only when it changes; `--check` reports
/// non-canonical files without writing; `-` reads stdin and writes the
/// formatted result to stdout. `prog` prefixes messages (`bynk fmt: …`).
pub fn run_fmt(prog: &str, args: &FmtArgs) -> ExitCode {
    let check = args.check;
    // #4124: with no paths, format the enclosing project, the same file set
    // `check` reads (`[paths] include` minus `exclude`). Outside a project
    // there is nothing to default to, so today's error stands.
    let defaulted;
    let given: &[PathBuf] = if args.inputs.is_empty() {
        match enclosing_project_root() {
            Some(root) => {
                defaulted = [root];
                &defaulted
            }
            None => {
                crate::emsg!(
                    "{prog} fmt: error: no input files (pass file or directory paths, or `-` for stdin)"
                );
                return ExitCode::FAILURE;
            }
        }
    } else {
        &args.inputs
    };
    let inputs = match expand_fmt_inputs(given) {
        Ok(inputs) => inputs,
        Err(e) => {
            crate::emsg!("{prog} fmt: error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let inputs = &inputs;
    // Resolve *every* input's options before formatting any of them. Options
    // are per-input — `[fmt]` belongs to the project the file sits in, so a
    // path outside the current project obeys that project's style — but a
    // manifest error found on the third input must not land after the first two
    // have already been rewritten. Configuration is a whole-run precondition:
    // it fails before a byte is written, or not at all.
    let mut manifests = ManifestCache::new(args.no_config);
    let mut resolved: Vec<FormatOptions> = Vec::with_capacity(inputs.len());
    for input in inputs {
        match manifests
            .options_for(input)
            .and_then(|base| args.apply_to(base).map_err(FmtOptionsError::Args))
        {
            Ok(opts) => resolved.push(opts),
            Err(e) => {
                crate::emsg!("{prog} fmt: error: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    let mut had_diff = false;
    let mut had_error = false;
    for (input, opts) in inputs.iter().zip(resolved) {
        if input.as_os_str() == "-" {
            use std::io::Read;
            let mut source = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut source) {
                crate::emsg!("{prog} fmt: error: read from stdin: {e}");
                return ExitCode::FAILURE;
            }
            // #1763: compared, and errors rendered, modulo line endings.
            let source = bynk_fmt::normalize_line_endings(&source);
            match format_source(&source, &opts) {
                Ok(formatted) => {
                    if check {
                        // `--check` on stdin must not print the formatted text
                        // (it would pollute a CI log) and must report a diff the
                        // same way the file path does — a `generator | bynk fmt
                        // --check -` gate is otherwise dead, passing green on
                        // non-canonical input.
                        if formatted != source {
                            crate::emsg!("{prog} fmt: error: <stdin> is not canonically formatted");
                            had_diff = true;
                        }
                    } else {
                        print!("{formatted}");
                    }
                }
                Err(e) => {
                    crate::render::print_errors(
                        &e.errors,
                        &source,
                        "<stdin>",
                        crate::colour::stderr(),
                    );
                    return ExitCode::FAILURE;
                }
            }
            continue;
        }
        let raw = match std::fs::read_to_string(input) {
            Ok(s) => s,
            Err(e) => {
                crate::emsg!("{prog} fmt: error: read `{}`: {e}", shown(input));
                had_error = true;
                continue;
            }
        };
        // #1763: line endings are not a formatting difference. A CRLF copy of a
        // canonical file passes `--check` and isn't rewritten; a file that does
        // need formatting is written in the LF canonical form. Errors render
        // against the normalised text, whose spans they carry.
        let source = bynk_fmt::normalize_line_endings(&raw);
        let filename = shown(input);
        match format_source(&source, &opts) {
            Ok(formatted) => {
                if check {
                    if formatted != source {
                        crate::emsg!(
                            "{prog} fmt: error: {} is not canonically formatted",
                            filename
                        );
                        had_diff = true;
                    }
                } else if formatted != source
                    && let Err(e) = atomic_write(input, &formatted)
                {
                    crate::emsg!("{prog} fmt: error: write `{}`: {e}", filename);
                    had_error = true;
                }
            }
            Err(e) => {
                crate::render::print_errors(&e.errors, &source, &filename, crate::colour::stderr());
                had_error = true;
            }
        }
    }
    if had_error || (check && had_diff) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// #1753: expand `fmt`'s arguments to the files it formats. A directory
/// becomes the `.bynk` files [`project_source_files`] finds in it, which is what
/// `check` and `test` read for the same argument: a project root's `[paths]`
/// `include` trees minus `exclude`, or a plain directory walked recursively,
/// hidden directories skipped either way. A file or `-` passes through. A file
/// named more than once, directly or through a directory, is formatted once.
///
/// A directory with no `.bynk` files is an error rather than an empty run, so
/// a mistyped path cannot pass `--check`. Expansion happens before any file is
/// read, so its errors, like a manifest error, land before anything is written.
fn expand_fmt_inputs(inputs: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for input in inputs {
        // #2207 (decision C): a workspace root formats every member's files,
        // named from the root as the command was given it.
        if input.as_os_str() != "-"
            && let Some(workspace) = workspace_at(input)
        {
            let workspace = workspace.map_err(|e| format!("`{}`: {e}", input.display()))?;
            for member in &workspace.members {
                let member = member_dir(input, member);
                let files =
                    fmt_source_files(&member).map_err(|e| format!("`{}`: {e}", shown(&member)))?;
                for file in files {
                    let key = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
                    if seen.insert(key) {
                        out.push(file);
                    }
                }
            }
            continue;
        }
        let files = if input.as_os_str() != "-" && input.is_dir() {
            let files =
                fmt_source_files(input).map_err(|e| format!("`{}`: {e}", input.display()))?;
            if files.is_empty() {
                return Err(format!("no `.bynk` files under `{}`", input.display()));
            }
            files
        } else {
            vec![input.clone()]
        };
        for file in files {
            let key = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
            if seen.insert(key) {
                out.push(file);
            }
        }
    }
    Ok(out)
}

/// Write `contents` to `path` atomically: the bytes land in a sibling temp
/// file that is then `rename`d over `path`. A plain `std::fs::write` truncates
/// the destination *before* writing, so an ENOSPC, a signal, or a crash
/// mid-write leaves the file truncated or empty — and for `fmt`, whose only
/// copy of the original is the in-memory `source`, that original is then gone.
/// The rename is atomic on POSIX and Windows, so a reader sees either the whole
/// old file or the whole new one, never a half-written mix.
///
/// The temp file is a sibling (same directory) so the rename stays within one
/// filesystem — a cross-device rename would fail with `EXDEV`. Its name carries
/// the PID and a per-process counter so concurrent `fmt` runs, or two files in
/// one run, never collide, and it is opened with `create_new` (`O_EXCL`): a
/// pre-existing path — a stale temp from an earlier crashed run, or a symlink a
/// local actor pre-planted to redirect the formatted bytes — is refused rather
/// than opened, and we bump the counter and retry. On any failure the temp file
/// is removed so a botched write leaves no litter beside the untouched original.
///
/// The `rename` swaps in a fresh inode, so if `path` was a symlink or a
/// hardlink the formatted file replaces the link rather than being written
/// through it (the old `std::fs::write` wrote through). Uncommon for source
/// files, and the atomicity is worth it.
fn atomic_write(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    // Open a fresh sibling temp file exclusively, bumping the counter past any
    // name that is already taken (stale temp or planted symlink).
    let (mut file, tmp) = loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{file_name}.bynk-fmt.{}.{n}.tmp", std::process::id());
        let tmp = match dir {
            Some(d) => d.join(tmp_name),
            None => PathBuf::from(tmp_name),
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => break (f, tmp),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };

    // Scope the write so the handle is flushed and closed before the rename.
    // The rename replaces the destination inode, so carry the original file's
    // permissions onto the temp file first — otherwise a formatted file would
    // silently pick up the process umask's default mode (e.g. an executable or
    // group-restricted source would lose its bits).
    let write_result = (|| {
        // Best-effort: a filesystem that cannot honour the mode must not fail
        // the whole write.
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = file.set_permissions(meta.permissions());
        }
        file.write_all(contents.as_bytes())?;
        file.sync_all()
    })();
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// The `check` command body run by `bynk check`: a
/// directory routes through [`project::check_project`] (finding #64 —
/// non-bailing, so a structural error anywhere does not hide diagnostics
/// elsewhere the way `compile_project`'s bail-fast `Mode::Build` would), a
/// single file through [`bynk_emit::check_with_warnings`]. `short` selects
/// the one-line `--format short` rendering. `prog` prefixes messages
/// (`bynk: …`).
///
/// #2642: `fix` first applies the machine-applicable suggestions ([`fix`]) to
/// the input, or to each workspace member in turn, then reports what remains
/// as an ordinary check does. A refused or failed fix fails the run.
///
/// #3537: `fix` is `None` for no fixing, `Some(&[])` for `--fix` (every
/// diagnostic `check` shows) and `Some(codes)` for `--fix=<code>,…`, which
/// takes only those codes' fixes. An unknown code is refused before any work.
pub fn run_check(
    prog: &str,
    input: &Path,
    target: &Path,
    output: CheckOutput,
    fix: Option<&[String]>,
    each: bool,
    environment: &str,
) -> ExitCode {
    let short = output == CheckOutput::Short;
    // #3826: `target` is what is checked (the enclosing project, for a directory inside one); `--fix`
    // edits only what `input` names, so it never reaches past the directory it was given.
    if target != input && output == CheckOutput::Rich {
        crate::emsg!(
            "{prog}: note: `{}` is inside the project at `{}`; checking the project",
            shown(input),
            shown(target)
        );
    }
    // #4123: a machine format collects every member's diagnostics and writes one
    // document at the end, rather than printing as it goes.
    let mut collected = output.is_machine().then(check_json::Collector::default);
    let scope = match fix.map(fix::Scope::codes).transpose() {
        Ok(scope) => scope,
        Err(message) => {
            crate::emsg!("{prog}: error: --fix: {message}");
            return ExitCode::FAILURE;
        }
    };
    // #2207 (decision C): at a workspace root, check every member in order.
    // Every member runs, and the run fails if any does. `rich` heads each
    // member's report with its path; `short` adds no headers, and its paths
    // are already relative to where the command ran.
    // #3274: `each` makes a manifest-less directory of projects the same.
    let workspace = match workspace_at_each(input, each) {
        Ok(w) => w,
        Err(message) => {
            crate::emsg!("{prog}: error: {message}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(workspace) = workspace {
        let workspace = match workspace {
            Ok(w) => w,
            Err(e) => {
                crate::emsg!("{prog}: error: {}: {e}", shown(&input.join("bynk.toml")));
                return ExitCode::FAILURE;
            }
        };
        let members: Vec<PathBuf> = workspace
            .members
            .iter()
            .map(|m| member_dir(input, m))
            .collect();
        // #2642: plan every member before writing any, so a refusal in one
        // leaves the whole workspace untouched.
        let mut failed = false;
        if let Some(scope) = &scope {
            let named: Vec<(&Path, String)> = members
                .iter()
                .map(|m| (m.as_path(), format!("{prog}: {}", shown(m))))
                .collect();
            failed |= !fix::fix_all(prog, scope, &named);
        }
        for member in &members {
            if !short && collected.is_none() {
                eprintln!("{}", member_header(member));
            }
            failed |= !check_one(
                prog,
                member,
                short,
                Some(member),
                environment,
                collected.as_mut(),
            );
        }
        emit_collected(output, collected);
        return if failed {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }
    let fixed = scope
        .as_ref()
        .is_none_or(|scope| fix::fix_all(prog, scope, &[(input, prog.to_string())]));
    let passed = check_one(prog, target, short, None, environment, collected.as_mut());
    emit_collected(output, collected);
    if passed && fixed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// How `bynk check` reports its diagnostics (`--format`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CheckOutput {
    /// Ariadne rendering with source context, on stderr.
    Rich,
    /// One `path:line:col: severity[category]: message` line each, on stderr.
    Short,
    /// #4123: one JSON document on stdout ([`check_json`]).
    Json,
    /// #4123: one JSON diagnostic per line, then a summary line, on stdout.
    Ndjson,
}

impl CheckOutput {
    /// Whether the output is a machine format, written to stdout when the run
    /// ends, rather than printed to stderr as diagnostics are found.
    pub fn is_machine(self) -> bool {
        matches!(self, Self::Json | Self::Ndjson)
    }
}

/// #4123: write the diagnostics a machine format collected. Nothing is written
/// for the human formats, which printed as they went, nor when an input could
/// not be checked at all: stderr has said why, and a document would read as
/// "checked, nothing found".
fn emit_collected(output: CheckOutput, collected: Option<check_json::Collector>) {
    let Some(collected) = collected else {
        return;
    };
    if collected.incomplete {
        return;
    }
    let diagnostics = collected.diagnostics;
    match output {
        CheckOutput::Ndjson => print!("{}", check_json::render_ndjson(diagnostics)),
        CheckOutput::Rich | CheckOutput::Short | CheckOutput::Json => {
            print!("{}", check_json::render_json(diagnostics))
        }
    }
}

/// #2207: if `input` is a workspace root (a directory whose `bynk.toml` holds
/// `[workspace]`), the workspace it loads to, or why it doesn't.
pub fn workspace_at(input: &Path) -> Option<Result<project::Workspace, ProjectPathsError>> {
    (input.is_dir() && project::is_workspace_root(input)).then(|| project::load_workspace(input))
}

/// #3274: [`workspace_at`], or, with `each`, the workspace `--each` stands for:
///
/// - a real workspace root is itself (the flag changes nothing there);
/// - a manifest-less directory with no `bynk.toml` above it is the implicit
///   workspace of its immediate-subdirectory projects, with a note for each
///   manifest-less subdirectory holding `.bynk` files;
/// - anything else (a file, a project, a directory inside a project, a
///   directory with no project directly below it, or one with `.bynk` files of
///   its own) is refused with a message, so the flag never quietly does nothing.
///
/// The `Err` is the message, without a command prefix.
pub fn workspace_at_each(
    input: &Path,
    each: bool,
) -> Result<Option<Result<project::Workspace, ProjectPathsError>>, String> {
    if !each || project::is_workspace_root(input) {
        return Ok(workspace_at(input));
    }
    let name = dir_label(input);
    if !input.is_dir() {
        return Err(format!(
            "`--each` takes a directory of projects, not `{name}`"
        ));
    }
    if input.join("bynk.toml").exists() || input.join("src").is_dir() {
        return Err(format!(
            "`--each` applies to a directory of projects, but `{name}` is a project: run the command without it"
        ));
    }
    if has_manifest_above(input) {
        return Err(format!(
            "`--each` applies to a directory of projects, but `{name}` is inside a project (a `bynk.toml` is above it): run the command without it"
        ));
    }
    match bynk_project::implicit_workspace(input) {
        Ok(implicit) => {
            for dir in &implicit.skipped {
                note_skipped_manifestless(input, dir);
            }
            Ok(Some(Ok(implicit.workspace)))
        }
        Err(bynk_project::ImplicitWorkspaceError::RootSources) => Err(format!(
            "`{name}` holds `.bynk` files of its own, which no project under it would read: move them into a project, or drop `--each`"
        )),
        Err(bynk_project::ImplicitWorkspaceError::NoProjects { deeper }) => {
            if deeper.is_empty() {
                Err(format!(
                    "`{name}` holds no project: no subdirectory of it has a `bynk.toml`"
                ))
            } else {
                let shown_deeper: Vec<String> = deeper
                    .iter()
                    .take(5)
                    .map(|p| format!("`{}`", shown(p.strip_prefix(input).unwrap_or(p))))
                    .collect();
                let more = deeper.len().saturating_sub(5);
                Err(format!(
                    "`{name}` holds no project directly inside it, but {} further down: {}{}.\n\
                     `--each` runs the projects directly inside a directory: pass the directory that holds them",
                    if deeper.len() == 1 {
                        "one".to_string()
                    } else {
                        format!("{}", deeper.len())
                    },
                    shown_deeper.join(", "),
                    if more > 0 {
                        format!(" and {more} more")
                    } else {
                        String::new()
                    }
                ))
            }
        }
    }
}

/// #3274: the one-line note for a subdirectory `--each` set aside because it
/// holds `.bynk` files but no `bynk.toml`, once per directory per process.
fn note_skipped_manifestless(root: &Path, dir: &Path) {
    static SAID: std::sync::Mutex<Option<std::collections::HashSet<PathBuf>>> =
        std::sync::Mutex::new(None);
    let key = root.join(dir);
    let first = SAID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Default::default)
        .insert(key);
    if first {
        crate::emsg!(
            "bynk: note: skipped `{}`: it has no bynk.toml, so it is not a project",
            shown(dir)
        );
    }
}

/// #2207: a member's directory as the command names it: `root` (as the user
/// typed it) joined with the member's relative path, without `.` components,
/// so a run at `.` names `packages/money`, not `./packages/money`.
pub fn member_dir(root: &Path, member: &Path) -> PathBuf {
    root.join(member)
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect()
}

/// #2207 (decision C): the line that heads one member's report in a
/// workspace run, `── packages/money ──`, its path as typed from the working
/// directory.
pub fn member_header(member: &Path) -> String {
    format!("── {} ──", shown(member))
}

/// [`run_check`] over one project or file; `true` when it passes. `member`
/// names the workspace member being checked, so a project-level error says
/// which one it is.
fn check_one(
    prog: &str,
    input: &Path,
    short: bool,
    member: Option<&Path>,
    environment: &str,
    mut sink: Option<&mut check_json::Collector>,
) -> bool {
    let prog = match member {
        Some(m) => format!("{prog}: {}", shown(m)),
        None => prog.to_string(),
    };
    let prog = prog.as_str();
    if input.is_dir() {
        let options = match try_project_options(input) {
            // #3941: `--env` selects whose `env(…)` values the check resolves.
            Ok(o) => o.environment(environment),
            Err(e) => {
                crate::emsg!("{prog}: error: {e}");
                mark_unchecked(sink.as_deref_mut());
                return false;
            }
        };
        // #2078: reconcile events against the committed `bynk.schema.lock`,
        // read-only, so a non-additive change fails `check` as it fails a
        // build. Nothing is written: an additive change is left for a build
        // to record.
        let options = match schema_lock::read_only(input) {
            Ok(lock) => options.schema_registry(lock),
            Err(e) => {
                crate::emsg!("{prog}: error: {e}");
                mark_unchecked(sink.as_deref_mut());
                return false;
            }
        };
        let check = project::check_project(&options);
        let has_errors = check.has_errors();
        if let Some(sink) = sink {
            collect_project_check(&check, &mut sink.diagnostics);
        } else if short {
            print_project_check_short(&check);
        } else {
            print_project_check(&check);
        }
        !has_errors
    } else {
        let source = match std::fs::read_to_string(input) {
            Ok(s) => s,
            Err(e) => {
                crate::emsg!("{prog}: error: could not read `{}`: {e}", shown(input));
                mark_unchecked(sink.as_deref_mut());
                return false;
            }
        };
        let filename = shown(input);
        let checked = bynk_emit::check_with_warnings(&source, &filename);
        if let Some(sink) = sink {
            // #4123: hints included; the diagnostics are the whole of the output.
            let (found, passed) = match &checked {
                Ok(warnings) => (warnings, true),
                Err(errors) => (errors, false),
            };
            check_json::collect_source(found, &filename, &source, &mut sink.diagnostics);
            return passed;
        }
        match checked {
            Ok(warnings) => {
                let warnings = crate::render::without_hints(&warnings);
                if !warnings.is_empty() {
                    if short {
                        crate::render::print_errors_short(&warnings, &source, &filename);
                    } else {
                        crate::render::print_errors(
                            &warnings,
                            &source,
                            &filename,
                            crate::colour::stderr(),
                        );
                    }
                }
                true
            }
            Err(errors) => {
                if short {
                    crate::render::print_errors_short(&errors, &source, &filename);
                } else {
                    crate::render::print_errors(
                        &errors,
                        &source,
                        &filename,
                        crate::colour::stderr(),
                    );
                }
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    /// A minimal parser around [`FmtArgs`], so these assert what the real CLIs
    /// parse rather than what a hand-built struct claims.
    #[derive(clap::Parser, Debug)]
    struct Harness {
        #[command(flatten)]
        args: FmtArgs,
    }

    fn parse(argv: &[&str]) -> FmtArgs {
        let mut full = vec!["fmt"];
        full.extend_from_slice(argv);
        Harness::parse_from(full).args
    }

    /// The options a run resolves with no manifest in play.
    fn resolve(argv: &[&str]) -> Result<FormatOptions, String> {
        parse(argv).apply_to(FormatOptions::default())
    }

    /// A stand-in for what `bynk.toml` `[fmt]` resolved to.
    fn manifest(toml: &str) -> FormatOptions {
        bynk_fmt::FmtConfig::from_manifest_str(toml)
            .expect("manifest parses")
            .apply(FormatOptions::default())
    }

    #[test]
    fn no_flags_is_the_canonical_style() {
        let opts = resolve(&["a.bynk"]).expect("valid");
        assert_eq!(opts, FormatOptions::default());
    }

    #[test]
    fn spaces_without_a_width_falls_back_to_two() {
        // The same fallback `bynk.toml`'s `[fmt] indent_width` uses, so the CLI
        // and the language server land on the same style from the same words.
        let opts = resolve(&["--indent", "spaces", "a.bynk"]).expect("valid");
        assert_eq!(opts.indent, IndentStyle::Spaces(2));
    }

    #[test]
    fn spaces_takes_the_given_width() {
        let opts =
            resolve(&["--indent", "spaces", "--indent-width", "4", "a.bynk"]).expect("valid");
        assert_eq!(opts.indent, IndentStyle::Spaces(4));
    }

    #[test]
    fn a_width_with_tabs_is_an_error_not_a_silent_no_op() {
        let err = resolve(&["--indent", "tab", "--indent-width", "4", "a.bynk"])
            .expect_err("a meaningless width must be reported");
        assert!(err.contains("--indent-width"), "{err}");
        assert!(err.contains("spaces"), "{err}");
    }

    #[test]
    fn the_trailing_comma_pair_is_last_one_wins() {
        // `overrides_with` in both directions: a script may append either flag
        // to a shared argument list and have it win rather than conflict-error.
        assert!(
            resolve(&["--no-trailing-comma", "--trailing-comma", "a.bynk"])
                .expect("valid")
                .trailing_comma
        );
        assert!(
            !resolve(&["--trailing-comma", "--no-trailing-comma", "a.bynk"])
                .expect("valid")
                .trailing_comma
        );
    }

    #[test]
    fn max_line_width_is_taken_verbatim_and_zero_is_refused() {
        assert_eq!(
            resolve(&["--max-line-width", "60", "a.bynk"])
                .expect("valid")
                .max_line_width,
            60
        );
        // A zero-column budget is a nonsense input; clap rejects it at parse
        // time rather than the formatter wrapping every construct maximally.
        assert!(
            Harness::try_parse_from(["fmt", "--max-line-width", "0", "a.bynk"]).is_err(),
            "`--max-line-width 0` must not parse"
        );
    }

    // -- #972: the `bynk.toml` `[fmt]` layer beneath the flags --

    #[test]
    fn an_unflagged_run_takes_the_manifest_whole() {
        let base = manifest(
            "[fmt]\nindent = \"spaces\"\nindent_width = 4\nmax_line_width = 120\ntrailing_comma = false\n",
        );
        let opts = parse(&["a.bynk"]).apply_to(base).expect("valid");
        assert_eq!(opts.indent, IndentStyle::Spaces(4));
        assert_eq!(opts.max_line_width, 120);
        assert!(!opts.trailing_comma);
    }

    #[test]
    fn a_flag_beats_the_manifest_field_it_names_and_no_other() {
        let base = manifest("[fmt]\nindent = \"spaces\"\nindent_width = 4\nmax_line_width = 120\n");
        let opts = parse(&["--max-line-width", "80", "a.bynk"])
            .apply_to(base)
            .expect("valid");
        assert_eq!(opts.max_line_width, 80, "the flag wins where it speaks");
        assert_eq!(
            opts.indent,
            IndentStyle::Spaces(4),
            "and stays silent everywhere else"
        );
    }

    #[test]
    fn an_absent_flag_does_not_reset_the_manifest_to_the_default() {
        // The regression a clap `default_value` would have caused: "the user
        // said 100" is indistinguishable from "the user said nothing", so a
        // project's 120 would be overwritten by a flag nobody passed.
        let base = manifest("[fmt]\nmax_line_width = 120\n");
        assert_eq!(
            parse(&["a.bynk"])
                .apply_to(base)
                .expect("valid")
                .max_line_width,
            120
        );
    }

    #[test]
    fn indent_spaces_alone_keeps_the_manifest_width() {
        let base = manifest("[fmt]\nindent = \"spaces\"\nindent_width = 4\n");
        let opts = parse(&["--indent", "spaces", "a.bynk"])
            .apply_to(base)
            .expect("valid");
        assert_eq!(opts.indent, IndentStyle::Spaces(4), "not reset to 2");
    }

    #[test]
    fn indent_width_alone_applies_to_a_manifest_that_chose_spaces() {
        let base = manifest("[fmt]\nindent = \"spaces\"\n");
        let opts = parse(&["--indent-width", "8", "a.bynk"])
            .apply_to(base)
            .expect("valid");
        assert_eq!(opts.indent, IndentStyle::Spaces(8));
    }

    #[test]
    fn indent_width_alone_is_refused_when_the_run_resolves_to_tabs() {
        // No `--indent`, and a manifest that says tabs (or none at all): the
        // width has nothing to apply to, and the message says so rather than
        // the flag vanishing.
        let err = parse(&["--indent-width", "8", "a.bynk"])
            .apply_to(manifest("[fmt]\nindent = \"tab\"\n"))
            .expect_err("refused");
        assert!(err.contains("resolves"), "{err}");
    }

    #[test]
    fn an_explicit_tab_flag_overrides_a_manifest_choosing_spaces() {
        let base = manifest("[fmt]\nindent = \"spaces\"\nindent_width = 4\n");
        let opts = parse(&["--indent", "tab", "a.bynk"])
            .apply_to(base)
            .expect("valid");
        assert_eq!(opts.indent, IndentStyle::Tab);
    }

    #[test]
    fn trailing_comma_flag_overrides_a_manifest_that_turned_it_off() {
        let base = manifest("[fmt]\ntrailing_comma = false\n");
        assert!(
            parse(&["--trailing-comma", "a.bynk"])
                .apply_to(base)
                .expect("valid")
                .trailing_comma
        );
        // …and an unflagged run still honours the manifest.
        assert!(
            !parse(&["a.bynk"])
                .apply_to(base)
                .expect("valid")
                .trailing_comma
        );
    }

    #[test]
    fn no_config_is_parsed_and_defaults_are_used_in_its_presence() {
        // `--no-config` is honoured by the manifest *lookup* (ManifestCache),
        // so here it is enough that it parses and leaves the flag layer alone.
        let args = parse(&["--no-config", "a.bynk"]);
        assert!(args.no_config);
        assert_eq!(
            args.apply_to(FormatOptions::default()).expect("valid"),
            FormatOptions::default()
        );
    }

    /// A throwaway on-disk directory, removed on drop (including on panic) —
    /// mirrors `bynk-driver/tests/project_diagnostics.rs`'s own `Scratch`.
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scratch_dir(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "bynk_1077_{tag}_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    /// #1077 review: `manifest_overlay` keys its entry exactly as
    /// `try_read_project_paths_with` looks it up — `root.join("bynk.toml")`,
    /// literal, no canonicalisation — and reads `bynk.toml`'s real content.
    /// This is what stops that lookup from falling through to `bynk-emit`'s
    /// own disk fallback; a mismatched key would silently degrade to the
    /// conventional layout instead of surfacing as a test failure here, so
    /// this asserts the map entry directly rather than only the end-to-end
    /// behaviour (which the integration test in `project_diagnostics.rs`
    /// covers).
    #[test]
    fn manifest_overlay_keys_and_reads_a_real_bynk_toml() {
        let dir = scratch_dir("manifest_overlay");
        let toml = "[paths]\ninclude = [\"lib\"]\n";
        fs::write(dir.0.join("bynk.toml"), toml).unwrap();

        let overlay = manifest_overlay(&dir.0);

        assert_eq!(
            overlay.get(&dir.0.join("bynk.toml")).map(String::as_str),
            Some(toml)
        );
    }

    #[test]
    fn manifest_overlay_is_empty_with_no_bynk_toml() {
        let dir = scratch_dir("manifest_overlay_missing");
        assert!(manifest_overlay(&dir.0).is_empty());
    }

    /// Review of #1084: `ProjectOptionsError::Paths` had no test anywhere in
    /// the repo, despite being the one arm where an overlay/disk divergence
    /// in the manifest read would actually be observable — everywhere else,
    /// `read_source`'s still-present disk fallback quietly reproduces the
    /// same result either way. This also re-pins that `?`'s automatic
    /// `From<ProjectPathsError>` conversion (not an explicit `map_err`) still
    /// reaches the caller correctly.
    #[test]
    fn try_project_options_surfaces_an_unknown_paths_key() {
        let dir = scratch_dir("try_project_options_unknown_key");
        fs::write(dir.0.join("bynk.toml"), "[paths]\ninculde = [\"src\"]\n").unwrap();
        fs::create_dir_all(dir.0.join("src")).unwrap();
        fs::write(dir.0.join("src/thing.bynk"), "context thing\n").unwrap();

        let err = match try_project_options(&dir.0) {
            Err(e) => e,
            Ok(_) => panic!("an unrecognised [paths] key must be reported, not silently ignored"),
        };
        assert!(
            matches!(
                &err,
                ProjectOptionsError::Paths(ProjectPathsError::UnknownKey(k)) if k == "inculde"
            ),
            "expected Paths(UnknownKey(\"inculde\")), got: {err:?}"
        );
    }

    /// #1665: an unknown table reaches the caller from the same strict path,
    /// even with a valid `[paths]`. Before, `[pahts]` built cleanly.
    #[test]
    fn try_project_options_surfaces_an_unknown_table() {
        let dir = scratch_dir("try_project_options_unknown_table");
        fs::write(
            dir.0.join("bynk.toml"),
            "[paths]\ninclude = [\"src\"]\n\n[pahts]\nexclude = []\n",
        )
        .unwrap();
        fs::create_dir_all(dir.0.join("src")).unwrap();
        fs::write(dir.0.join("src/thing.bynk"), "context thing\n").unwrap();

        let err = match try_project_options(&dir.0) {
            Err(e) => e,
            Ok(_) => panic!("an unknown table must be reported, not silently ignored"),
        };
        assert!(
            matches!(
                &err,
                ProjectOptionsError::Paths(ProjectPathsError::UnknownTable(t)) if t == "pahts"
            ),
            "expected Paths(UnknownTable(\"pahts\")), got: {err:?}"
        );
        assert!(err.to_string().contains("did you mean `[paths]`?"), "{err}");
    }

    /// A one-context project with `bynk.toml` `manifest`, for the #1890 tests.
    fn workers_project(name: &str, manifest: &str) -> Scratch {
        let dir = scratch_dir(name);
        fs::write(dir.0.join("bynk.toml"), manifest).unwrap();
        fs::create_dir_all(dir.0.join("src")).unwrap();
        fs::write(
            dir.0.join("src/greet.bynk"),
            "context greet\n\nservice hello {\n  on call(name: String) -> Effect[Result[String, ()]] by Caller {\n    Ok(name)\n  }\n}\n",
        )
        .unwrap();
        dir
    }

    /// The `wrangler.toml` a Workers build of `options` writes for `greet`,
    /// and the build's warnings' codes.
    fn greet_wrangler(options: CompileOptions) -> (String, Vec<&'static str>) {
        let out = project::compile_project(&options.target(project::BuildTarget::Workers))
            .unwrap_or_else(|f| {
                let msgs: Vec<&str> = f.errors.iter().map(|e| e.error.message.as_str()).collect();
                panic!("builds: {msgs:?}")
            });
        let text = out.artefacts.docs[Path::new("workers/greet/wrangler.toml")].text();
        (
            text,
            out.warnings.iter().map(|w| w.error.category).collect(),
        )
    }

    /// #1890: `[workers] compatibility_flags` reaches every emitted
    /// `wrangler.toml`, after the default, from both option builders. A flag
    /// already on by default is dropped with a warning.
    #[test]
    fn manifest_compatibility_flags_reach_wrangler_toml() {
        let dir = workers_project(
            "compat_flags_1890",
            "[workers]\ncompatibility_flags = [\"nodejs_compat\", \"global_fetch_strictly_public\"]\n",
        );
        let want = "compatibility_flags = [\"global_fetch_strictly_public\", \"nodejs_compat\"]\n";
        for options in [
            try_project_options(&dir.0).expect("reads"),
            project_options(&dir.0).expect("reads"),
        ] {
            let (text, warnings) = greet_wrangler(options);
            assert!(text.contains(want), "{text}");
            assert_eq!(
                warnings,
                ["bynk.project.duplicate_compatibility_flag"],
                "the repeated default is reported"
            );
        }
    }

    /// `[workers] workers_dev` is written into every `wrangler.toml` when set,
    /// and left out when it isn't; a non-boolean is refused.
    #[test]
    fn manifest_workers_dev_reaches_wrangler_toml() {
        let dir = workers_project("workers_dev_off", "[workers]\nworkers_dev = false\n");
        for options in [
            try_project_options(&dir.0).expect("reads"),
            project_options(&dir.0).expect("reads"),
        ] {
            let (text, _) = greet_wrangler(options);
            assert!(text.contains("workers_dev = false\n"), "{text}");
        }
        let dir = workers_project("workers_dev_unset", "[workers]\ncompatibility_flags = []\n");
        let (text, _) = greet_wrangler(try_project_options(&dir.0).expect("reads"));
        assert!(!text.contains("workers_dev"), "{text}");
        let dir = workers_project("workers_dev_bad", "[workers]\nworkers_dev = \"no\"\n");
        assert!(matches!(
            try_project_options(&dir.0),
            Err(ProjectOptionsError::Paths(
                ProjectPathsError::NotABool { .. }
            ))
        ));
    }

    /// #3941: `env(NAME[, default])` constants take the default environment's
    /// values from `bynk.toml`, then their own default; the rest is refused.
    #[test]
    fn env_constants_resolve_from_bynk_toml_then_their_default() {
        let build = |name: &str, manifest: &str, source: &str| {
            let dir = scratch_dir(name);
            fs::write(dir.0.join("bynk.toml"), manifest).unwrap();
            fs::create_dir_all(dir.0.join("src")).unwrap();
            fs::write(dir.0.join("src/config.bynk"), source).unwrap();
            let options = try_project_options(&dir.0).expect("reads");
            project::compile_project(&options).map(|_| ()).map_err(|f| {
                f.errors
                    .iter()
                    .map(|e| e.error.category)
                    .collect::<Vec<_>>()
            })
        };
        let project = "[project]\nname = \"p\"\n\n";
        let consts = "commons config\n\nconst Origin: String = env(APP_ORIGIN)\nconst Lines: Int = env(MAX_LINES, 100)\n";
        // A `[vars]` value, and a default for the unset one.
        assert_eq!(
            build(
                "env_ok",
                &format!("{project}[vars]\nAPP_ORIGIN = \"https://app\"\n"),
                consts
            ),
            Ok(())
        );
        // A required variable with no value, in the default environment.
        assert_eq!(
            build("env_missing", project, consts),
            Err(vec!["bynk.env.missing"])
        );
        // A value of the wrong kind, a variable nothing reads, and an
        // environment's own variable that is read.
        assert_eq!(
            build(
                "env_bad",
                &format!("{project}[vars]\nAPP_ORIGIN = 3\n"),
                consts
            ),
            Err(vec!["bynk.env.bad_value"])
        );
        assert_eq!(
            build(
                "env_unknown",
                &format!("{project}[vars]\nAPP_ORIGIN = \"x\"\nAPP_ORIGN = \"y\"\n"),
                consts
            ),
            Err(vec!["bynk.env.unknown_variable"])
        );
        assert_eq!(
            build(
                "env_staging_var_read",
                &format!(
                    "{project}[vars]\nAPP_ORIGIN = \"x\"\n\n[env.staging.vars]\nMAX_LINES = 5\n"
                ),
                consts
            ),
            Ok(())
        );
    }

    /// #3941 slice 2: a build for a named environment resolves `env(…)` constants
    /// from `[env.<name>.vars]` first, then `[vars]`, then the default; a required
    /// variable unset for that environment is `bynk.env.missing`.
    #[test]
    fn env_constants_resolve_per_named_environment() {
        let dir = scratch_dir("env_named_environment");
        fs::write(
            dir.0.join("bynk.toml"),
            "[project]\nname = \"p\"\n\n[vars]\nBILLING = \"live\"\nAPP = \"prod\"\n\n[env.staging.vars]\nBILLING = \"staging\"\n",
        )
        .unwrap();
        fs::create_dir_all(dir.0.join("src")).unwrap();
        fs::write(
            dir.0.join("src/config.bynk"),
            "commons config\n\nconst Billing: String = env(BILLING)\nconst App: String = env(APP)\n",
        )
        .unwrap();
        let build = |environment: &str| {
            let options = try_project_options(&dir.0)
                .expect("reads")
                .environment(environment);
            let out = project::compile_project(&options).unwrap_or_else(|f| {
                let msgs: Vec<&str> = f.errors.iter().map(|e| e.error.message.as_str()).collect();
                panic!("builds: {msgs:?}")
            });
            out.artefacts
                .docs
                .values()
                .map(|d| d.text().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let default = build("default");
        assert!(
            default.contains("\"live\"") && default.contains("\"prod\""),
            "{default}"
        );
        let staging = build("staging");
        assert!(
            staging.contains("\"staging\"") && staging.contains("\"prod\""),
            "{staging}"
        );
        assert!(!staging.contains("\"live\""), "{staging}");
    }

    /// #3941 decision H: the report lists each `env(…)` constant with its value
    /// and where it came from, for the environment being built.
    #[test]
    fn env_const_report_names_each_values_origin() {
        use bynk_project::vars::ValueSource;
        let dir = scratch_dir("env_report");
        fs::write(
            dir.0.join("bynk.toml"),
            "[project]\nname = \"p\"\n\n[vars]\nBILLING = \"live\"\n\n[env.staging.vars]\nBILLING = \"staging\"\nORIGIN = \"https://s\"\n",
        )
        .unwrap();
        fs::create_dir_all(dir.0.join("src")).unwrap();
        fs::write(
            dir.0.join("src/config.bynk"),
            "commons config\n\nconst Billing: String = env(BILLING)\nconst Origin: String = env(ORIGIN, \"https://p\")\nconst Lines: Int = env(LINES, 100)\n",
        )
        .unwrap();
        let report = |environment: &str| {
            let options = try_project_options(&dir.0)
                .expect("reads")
                .environment(environment);
            project::env_const_report(&options)
        };
        let staging = report("staging");
        let by = |name: &str| staging.iter().find(|r| r.constant == name).unwrap().clone();
        assert_eq!(by("Billing").source, ValueSource::EnvVars("staging".into()));
        assert_eq!(by("Billing").value, "\"staging\"");
        assert_eq!(by("Origin").source, ValueSource::EnvVars("staging".into()));
        assert_eq!(by("Lines").source, ValueSource::Default);
        assert_eq!(by("Lines").value, "100");
        let default = report("default");
        let by = |name: &str| default.iter().find(|r| r.constant == name).unwrap().clone();
        assert_eq!(by("Billing").source, ValueSource::Vars);
        assert_eq!(by("Origin").source, ValueSource::Default);
        assert_eq!(by("Origin").value, "\"https://p\"");
    }

    /// #3941 review: the pass's edges. A secret-looking name warns and still
    /// builds; a negative default repeated is not a conflict; a default of the
    /// wrong kind is refused even when `bynk.toml` supplies the value; an
    /// `Int` beyond the safe range and a doubly nested `env` are refused.
    #[test]
    fn env_constants_edges_report_precisely() {
        let build = |name: &str, manifest: &str, source: &str| {
            let dir = scratch_dir(name);
            fs::write(dir.0.join("bynk.toml"), manifest).unwrap();
            fs::create_dir_all(dir.0.join("src")).unwrap();
            fs::write(dir.0.join("src/config.bynk"), source).unwrap();
            let options = try_project_options(&dir.0).expect("reads");
            match project::compile_project(&options) {
                Ok(out) => Ok(out
                    .warnings
                    .iter()
                    .map(|w| w.error.category)
                    .collect::<Vec<_>>()),
                Err(f) => Err(f
                    .errors
                    .iter()
                    .map(|e| e.error.category)
                    .collect::<Vec<_>>()),
            }
        };
        let project = "[project]\nname = \"p\"\n\n";
        assert_eq!(
            build(
                "env_secret_like",
                &format!("{project}[vars]\nAPI_TOKEN = \"t\"\n"),
                "commons config\n\nconst Token: String = env(API_TOKEN)\n"
            ),
            Ok(vec!["bynk.env.secret_like_name"])
        );
        assert_eq!(
            build(
                "env_negative_defaults",
                project,
                "commons config\n\nconst A: Int = env(RETRIES, -1)\nconst B: Int = env(RETRIES, -1)\n"
            ),
            Ok(vec![])
        );
        assert_eq!(
            build(
                "env_bad_default_with_value",
                &format!("{project}[vars]\nMAX_LINES = 5\n"),
                "commons config\n\nconst Lines: Int = env(MAX_LINES, \"oops\")\n"
            ),
            Err(vec!["bynk.env.bad_value"])
        );
        assert_eq!(
            build(
                "env_out_of_range",
                &format!("{project}[vars]\nMAX_LINES = 9007199254740993\n"),
                "commons config\n\nconst Lines: Int = env(MAX_LINES, 1)\n"
            ),
            Err(vec!["bynk.env.bad_value"])
        );
        assert_eq!(
            build(
                "env_nested_in_env",
                project,
                "commons config\n\nconst Lines: String = env(A, env(B, \"x\"))\n"
            ),
            Err(vec!["bynk.env.not_initialiser"])
        );
        // In a function body it is the same refusal, not an unknown function.
        assert_eq!(
            build(
                "env_in_fn_body",
                project,
                "commons config\n\nfn origin() -> String { env(APP_ORIGIN, \"x\") }\n"
            ),
            Err(vec!["bynk.env.not_initialiser"])
        );
        // Nested where the default cannot stand in, it is reported once.
        assert_eq!(
            build(
                "env_in_arithmetic",
                project,
                "commons config\n\nconst Lines: Int = env(A, 1) + 1\n"
            ),
            Err(vec!["bynk.env.not_initialiser"])
        );
    }

    /// #3942: a derived capability instance's option takes a constant, and the
    /// binding is the one the literal gives. A constant of the wrong type keeps
    /// the option's own error.
    #[test]
    fn instance_options_take_constants() {
        let build = |name: &str, worker_arg: &str, consts: &str| {
            let dir = scratch_dir(name);
            fs::write(
                dir.0.join("bynk.toml"),
                "[project]\nname = \"p\"\n\n[unstable]\nallow = [\"bynk.cloudflare.Service\"]\n",
            )
            .unwrap();
            fs::create_dir_all(dir.0.join("src/shop")).unwrap();
            let source = format!(
                "context shop.billing\n\nconsumes bynk\nconsumes bynk.cloudflare {{ Service }}\n\n{consts}capability Billing = Service @worker({worker_arg})\n\nservice charge {{\n\ton call(id: String) -> Effect[Int] by Caller given Billing {{\n\t\tlet req = Request {{\n\t\t\tmethod: Post,\n\t\t\turl: \"https://legacy-billing/charge\",\n\t\t\tcontentType: Some(\"text/plain\"),\n\t\t\tauthorization: None,\n\t\t\theaders: Map.empty(),\n\t\t\tbody: Some(id),\n\t\t}}\n\t\tlet res <- Billing.send(req)\n\t\tmatch res {{\n\t\t\tOk(r) => r.status,\n\t\t\tErr(_) => 0,\n\t\t}}\n\t}}\n}}\n"
            );
            fs::write(dir.0.join("src/shop/billing.bynk"), source).unwrap();
            let options = try_project_options(&dir.0)
                .expect("reads")
                .target(project::BuildTarget::Workers);
            project::compile_project(&options)
                .map(|out| {
                    out.artefacts
                        .docs
                        .iter()
                        .filter(|(p, _)| p.ends_with("wrangler.toml"))
                        .map(|(_, d)| d.text().to_string())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .map_err(|f| {
                    f.errors
                        .iter()
                        .map(|e| e.error.category)
                        .collect::<Vec<_>>()
                })
        };
        let literal = build("inst_literal", "\"legacy-billing\"", "").expect("builds");
        assert!(literal.contains("legacy-billing"), "{literal}");
        let named = build(
            "inst_const",
            "BillingWorker",
            "const BillingWorker: String = \"legacy-billing\"\n\n",
        )
        .expect("builds");
        assert_eq!(literal, named, "a constant gives the literal's binding");
        let chained = build(
            "inst_chain",
            "Outer",
            "const Inner: String = \"legacy-billing\"\nconst Outer: String = Inner\n\n",
        )
        .expect("builds");
        assert_eq!(literal, chained);
        // The wrong type is refused with the option's own error.
        assert_eq!(
            build("inst_wrong_type", "Lines", "const Lines: Int = 3\n\n"),
            Err(vec!["bynk.capability.invalid_option"])
        );
    }

    /// #3942 review: the `Int`, `Duration` and list options, a constant through
    /// `uses`, and what an error about a constant's value says.
    #[test]
    fn instance_option_constants_cover_each_kind_and_say_where_a_value_came_from() {
        // A context with `body` after the consumes line, plus extra files; the
        // wrangler text, or each error as `(code, message, notes, labels)`.
        type Failure = (String, String, Vec<String>, usize);
        let build = |name: &str, base: &str, body: &str, extra: &[(&str, &str)]| {
            let dir = scratch_dir(name);
            fs::write(
                dir.0.join("bynk.toml"),
                format!(
                    "[project]\nname = \"p\"\n\n[unstable]\nallow = [\"bynk.cloudflare.{}\"]\n",
                    base.split(',').next().unwrap_or(base).trim()
                ),
            )
            .unwrap();
            fs::create_dir_all(dir.0.join("src/shop")).unwrap();
            fs::write(
                dir.0.join("src/shop/main.bynk"),
                format!("context shop.main\n\nconsumes bynk\nconsumes bynk.cloudflare {{ {base} }}\n\n{body}"),
            )
            .unwrap();
            for (rel, text) in extra {
                fs::write(dir.0.join(rel), text).unwrap();
            }
            let options = try_project_options(&dir.0)
                .expect("reads")
                .target(project::BuildTarget::Workers);
            project::compile_project(&options)
                .map(|out| {
                    out.artefacts
                        .docs
                        .iter()
                        .filter(|(p, _)| p.ends_with("wrangler.toml"))
                        .map(|(_, d)| d.text().to_string())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .map_err(|f| -> Vec<Failure> {
                    f.errors
                        .iter()
                        .map(|e| {
                            (
                                e.error.category.to_string(),
                                e.error.message.clone(),
                                e.error.notes.clone(),
                                e.error.labels.len(),
                            )
                        })
                        .collect()
                })
        };
        let use_rate = "service api from http {\n\ton GET(\"/x\") () -> Effect[HttpResult[String]] by Visitor given Gate {\n\t\tlet ok <- Gate.allow(\"k\")\n\t\tOk(\"x\")\n\t}\n}\n";
        // `Int` and `Duration` options.
        let literal = build(
            "inst_rate_literal",
            "RateLimit",
            &format!("capability Gate = RateLimit @limit(20) @period(1.minute)\n\n{use_rate}"),
            &[],
        )
        .expect("builds");
        let named = build(
            "inst_rate_const",
            "RateLimit",
            &format!("const Cap: Int = 20\nconst Window: Duration = 1.minute\n\ncapability Gate = RateLimit @limit(Cap) @period(Window)\n\n{use_rate}"),
            &[],
        )
        .expect("builds");
        assert_eq!(literal, named, "`Int` and `Duration` constants");
        // A `Duration` constant outside the window set keeps the window error,
        // and says where the value came from.
        let errors = build(
            "inst_rate_bad_window",
            "RateLimit",
            &format!("const Odd: Duration = 7.seconds\n\ncapability Gate = RateLimit @limit(20) @period(Odd)\n\n{use_rate}"),
            &[],
        )
        .expect_err("a window the platform does not offer");
        assert!(
            errors.iter().any(
                |(code, _, notes, labels)| code == "bynk.capability.invalid_option"
                    && notes
                        .iter()
                        .any(|n| n.contains("the value comes from `const Odd`"))
                    && *labels == 1
            ),
            "{errors:?}"
        );
        // A correctly typed constant whose value fails the option's own rule.
        let use_svc = "service charge {\n\ton call(id: String) -> Effect[Int] by Caller given Billing {\n\t\tlet req = Request { method: Post, url: \"https://x/c\", contentType: None, authorization: None, headers: Map.empty(), body: Some(id) }\n\t\tlet res <- Billing.send(req)\n\t\tmatch res { Ok(r) => r.status, Err(_) => 0 }\n\t}\n}\n";
        let errors = build(
            "inst_bad_value",
            "Service",
            &format!("const W: String = \"Legacy Billing\"\n\ncapability Billing = Service @worker(W)\n\n{use_svc}"),
            &[],
        )
        .expect_err("not a Worker name");
        assert!(
            errors.iter().any(
                |(code, message, notes, _)| code == "bynk.capability.invalid_option"
                    && message.contains("Legacy Billing")
                    && notes
                        .iter()
                        .any(|n| n.contains("the value comes from `const W`"))
            ),
            "{errors:?}"
        );
        // A constant reached through `uses` from a commons.
        let names = (
            "src/shop/names.bynk",
            "commons shop.names\n\nconst BillingWorker: String = \"legacy-billing\"\n",
        );
        let through_uses = build(
            "inst_uses",
            "Service",
            &format!(
                "uses shop.names\n\ncapability Billing = Service @worker(BillingWorker)\n\n{use_svc}"
            ),
            &[names],
        );
        let via_literal = build(
            "inst_uses_literal",
            "Service",
            &format!("capability Billing = Service @worker(\"legacy-billing\")\n\n{use_svc}"),
            &[],
        )
        .expect("builds");
        assert_eq!(
            through_uses.expect("a used commons' constant resolves"),
            via_literal
        );
        // List elements: a constant resolves; one of the wrong type is refused
        // with the note on what a constant must be.
        let use_mail = "service api from http {\n\ton POST(\"/r\") () -> Effect[HttpResult[String]] by Visitor given Mail {\n\t\tlet sent <- Mail.send(EmailMessage { from: \"a@shop.example\", to: [\"audit@shop.example\"], subject: \"s\", text: Some(\"t\") })\n\t\tOk(\"x\")\n\t}\n}\n";
        let literal = build(
            "inst_list_literal",
            "Email, EmailMessage",
            &format!(
                "capability Mail = Email @allowedRecipients([\"audit@shop.example\"])\n\n{use_mail}"
            ),
            &[],
        )
        .expect("builds");
        let named = build(
            "inst_list_const",
            "Email, EmailMessage",
            &format!("const Audit: String = \"audit@shop.example\"\n\ncapability Mail = Email @allowedRecipients([Audit])\n\n{use_mail}"),
            &[],
        )
        .expect("builds");
        assert_eq!(literal, named, "a constant list element");
        let errors = build(
            "inst_list_unresolved",
            "Email, EmailMessage",
            &format!("const Bad: Int = 3\n\ncapability Mail = Email @allowedRecipients([Bad])\n\n{use_mail}"),
            &[],
        )
        .expect_err("an `Int` is not an address");
        assert!(
            errors.iter().any(
                |(code, _, notes, _)| code == "bynk.capability.invalid_option"
                    && notes
                        .iter()
                        .any(|n| n.contains("`Bad` is not a constant declared exactly"))
            ),
            "{errors:?}"
        );
        // A constant element whose value is not an address says where it came from.
        let errors = build(
            "inst_list_bad_address",
            "Email, EmailMessage",
            &format!("const Audit: String = \"not an address\"\n\ncapability Mail = Email @allowedRecipients([Audit])\n\n{use_mail}"),
            &[],
        )
        .expect_err("not an address");
        assert!(
            errors.iter().any(|(_, _, notes, _)| notes
                .iter()
                .any(|n| n.contains("some of the values come from `const Audit`"))),
            "{errors:?}"
        );
    }

    /// #3941 decision I: a package consumed as a dependency cannot read the
    /// consuming project's variables.
    #[test]
    fn env_constants_are_refused_in_a_dependency() {
        let root = scratch_dir("env_in_dependency");
        let write = |rel: &str, text: &str| {
            let path = root.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(
            "bynk.toml",
            "[workspace]\nmembers = [\"packages/*\", \"apps/*\"]\n",
        );
        write(
            "packages/money/bynk.toml",
            "[package]\nname = \"acme/money\"\nversion = \"1.0.0\"\nexports = [\"currency\"]\n",
        );
        write(
            "packages/money/src/currency.bynk",
            "commons currency\n\nconst Home: String = env(HOME_ORIGIN, \"https://x\")\n\nfn id(n: Int) -> Int {\n  n\n}\n",
        );
        write(
            "apps/shop/bynk.toml",
            "[project]\nname = \"shop\"\n\n[dependencies]\nmoney = { package = \"acme/money\", path = \"../../packages/money\" }\n\n[vars]\nHOME_ORIGIN = \"https://app\"\n",
        );
        write(
            "apps/shop/src/pricing.bynk",
            "commons pricing\n\nuses money.currency\n\nfn total(n: Int) -> Int {\n  id(n)\n}\n",
        );
        let options = try_project_options(&root.0.join("apps/shop")).expect("reads");
        let codes: Vec<&str> = match project::compile_project(&options) {
            Ok(_) => Vec::new(),
            Err(f) => f.errors.iter().map(|e| e.error.category).collect(),
        };
        assert!(codes.contains(&"bynk.env.in_dependency"), "{codes:?}");
    }

    /// #4127: Workers Logs is on, keeping every invocation, unless the manifest
    /// says otherwise; `false` and a sampling rate round-trip; an out-of-range
    /// rate is refused.
    #[test]
    fn manifest_observability_reaches_wrangler_toml() {
        let text_of = |name: &str, manifest: &str| {
            let dir = workers_project(name, manifest);
            greet_wrangler(try_project_options(&dir.0).expect("reads")).0
        };
        let dir = workers_project("observability_default", "[project]\nname = \"p\"\n");
        let (text, _) = greet_wrangler(try_project_options(&dir.0).expect("reads"));
        assert!(
            text.contains("[observability]\nenabled = true\nhead_sampling_rate = 1.0\n"),
            "{text}"
        );
        let dir = workers_project(
            "observability_set",
            "[workers.observability]\nenabled = false\nhead_sampling_rate = 0.1\n",
        );
        for options in [
            try_project_options(&dir.0).expect("reads"),
            project_options(&dir.0).expect("reads"),
        ] {
            let (text, _) = greet_wrangler(options);
            assert!(
                text.contains("[observability]\nenabled = false\nhead_sampling_rate = 0.1\n"),
                "{text}"
            );
        }
        // #5719: `issues` is written only when set, whichever way it is set.
        assert!(!text_of("observability_no_issues", "").contains("issues"));
        for (name, on) in [
            ("observability_issues_on", true),
            ("observability_issues_off", false),
        ] {
            let text = text_of(name, &format!("[workers.observability]\nissues = {on}\n"));
            assert!(
                text.contains(&format!(
                    "head_sampling_rate = 1.0\nissues = {{ enabled = {on} }}\n"
                )),
                "{text}"
            );
        }
        let dir = workers_project(
            "observability_bad_rate",
            "[workers.observability]\nhead_sampling_rate = 1.5\n",
        );
        assert!(matches!(
            try_project_options(&dir.0),
            Err(ProjectOptionsError::Paths(
                ProjectPathsError::BadObservability { .. }
            ))
        ));
    }

    /// #3565: a two-context project for the agent-move variants: `shop.orders` hosts agent
    /// `Cart` and runs a cron, `shop.pricing` serves a route.
    fn moving_project(name: &str, manifest: &str) -> Scratch {
        let dir = scratch_dir(name);
        fs::write(
            dir.0.join("bynk.toml"),
            format!("[build]\ntarget = \"workers\"\n{manifest}"),
        )
        .unwrap();
        fs::create_dir_all(dir.0.join("src/shop")).unwrap();
        fs::write(
            dir.0.join("src/shop/orders.bynk"),
            "context shop.orders\n\nagent Cart {\n  key id: String\n  store n: Cell[Int] = 0\n\n  on call bump() -> Effect[Int] { Effect.pure(1) }\n}\n\nservice tick from cron {\n  on schedule(\"0 * * * *\") () -> Effect[Result[(), String]] {\n    Effect.pure(Ok(()))\n  }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.0.join("src/shop/pricing.bynk"),
            "context shop.pricing\n\nservice papi from http {\n  on GET(\"/price\") () -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"1\")\n  }\n}\n",
        )
        .unwrap();
        dir
    }

    fn built_with(
        dir: &Scratch,
        moves: bynk_project::worker_moves::MoveVariants,
    ) -> project::ProjectOutput {
        let options = try_project_options(&dir.0).expect("reads");
        project::compile_project(&options.target(project::BuildTarget::Workers).moves(moves))
            .unwrap_or_else(|f| {
                let msgs: Vec<&str> = f.errors.iter().map(|e| e.error.message.as_str()).collect();
                panic!("builds: {msgs:?}")
            })
    }

    fn doc(out: &project::ProjectOutput, path: &str) -> Option<String> {
        out.artefacts.docs.get(Path::new(path)).map(|d| d.text())
    }

    /// #3565 (agent-context moves, slice 2): `shop.orders` joining group `core` writes the
    /// group's receive variant beside its own files, which stay as they were.
    #[test]
    fn a_group_receiving_a_context_writes_its_receive_variant() {
        use bynk_project::worker_moves::{Incoming, MoveVariants};
        let dir = moving_project(
            "moves_receive_group",
            "\n[deploy.workers.core]\ncontexts = [\"shop.orders\", \"shop.pricing\"]\n",
        );
        let plain = built_with(&dir, MoveVariants::default());
        assert!(doc(&plain, "workers/core/wrangler.receive.toml").is_none());
        let moves = MoveVariants {
            receive: [(
                "core".to_string(),
                vec![Incoming {
                    context: "shop.orders".into(),
                    classes: vec!["Cart".into()],
                    from_script: "shop-orders".into(),
                }],
            )]
            .into(),
            ..MoveVariants::default()
        };
        let moved = built_with(&dir, moves);
        // The Worker's own files are unchanged.
        for file in ["workers/core/wrangler.toml", "workers/core/index.ts"] {
            assert_eq!(doc(&moved, file), doc(&plain, file), "{file}");
        }
        let config = doc(&moved, "workers/core/wrangler.receive.toml").unwrap();
        assert!(config.contains("main = \"index.receive.ts\""), "{config}");
        assert!(!config.contains("class_name = \"Cart\""), "{config}");
        assert!(
            config.contains("[exports.Cart]\ntype = \"durable-object\"\nstate = \"expecting-transfer\"\nstorage = \"sqlite\"\ntransfer_from = \"shop-orders\"\n"),
            "{config}"
        );
        assert!(
            config.contains("binding = \"BYNK_FORWARD_SHOP_ORDERS\"\nservice = \"shop-orders\""),
            "{config}"
        );
        // The cancel config (D8) forwards as the receive config does, and expects nothing.
        let cancel = doc(&moved, "workers/core/wrangler.cancel.toml").unwrap();
        assert!(cancel.contains("main = \"index.receive.ts\""), "{cancel}");
        assert!(
            cancel.contains("binding = \"BYNK_FORWARD_SHOP_ORDERS\"\nservice = \"shop-orders\""),
            "{cancel}"
        );
        assert!(!cancel.contains("[exports.Cart]"), "{cancel}");
        assert!(!cancel.contains("class_name = \"Cart\""), "{cancel}");
        assert!(doc(&plain, "workers/core/wrangler.cancel.toml").is_none());
        // The moving context's cron stays on the source until it gives it up.
        assert!(!config.contains("0 * * * *"), "{config}");
        assert!(
            doc(&plain, "workers/core/wrangler.toml")
                .unwrap()
                .contains("0 * * * *")
        );
        let entry = doc(&moved, "workers/core/index.receive.ts").unwrap();
        assert!(
            entry.contains("members shop.pricing (tried in this order)"),
            "{entry}"
        );
        assert!(
            entry.contains("export { Cart } from \"./shop-orders.index.js\";"),
            "{entry}"
        );
        assert!(
            entry.contains("(env as __Forwards)[\"BYNK_FORWARD_SHOP_ORDERS\"].fetch(request)"),
            "{entry}"
        );
        assert!(
            !entry.contains("scheduled"),
            "the cron stays on the source: {entry}"
        );
    }

    /// #3565: a context moving between two groups, the source group keeping a member: the
    /// receiver forwards to the source group's script, and the source's commit variant is its
    /// own build (without the moving context's cron) plus the tombstone.
    #[test]
    fn a_context_moving_between_groups_writes_both_groups_variants() {
        use bynk_project::worker_moves::{Incoming, MoveVariants, Outgoing};
        let dir = moving_project(
            "moves_between_groups",
            "\n[deploy.workers.core]\ncontexts = [\"shop.orders\", \"shop.pricing\"]\n\n[deploy.workers.back]\ncontexts = [\"shop.billing\"]\n",
        );
        fs::write(
            dir.0.join("src/shop/billing.bynk"),
            "context shop.billing\n\nservice bapi from http {\n  on GET(\"/bill\") () -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"2\")\n  }\n}\n",
        )
        .unwrap();
        let plain = built_with(&dir, MoveVariants::default());
        let moves = MoveVariants {
            receive: [(
                "core".to_string(),
                vec![Incoming {
                    context: "shop.orders".into(),
                    classes: vec!["Cart".into()],
                    from_script: "back".into(),
                }],
            )]
            .into(),
            commit: [(
                "back".to_string(),
                vec![Outgoing {
                    class: "Cart".into(),
                    to_script: "core".into(),
                }],
            )]
            .into(),
            ..MoveVariants::default()
        };
        let moved = built_with(&dir, moves);
        for file in [
            "workers/core/wrangler.toml",
            "workers/core/index.ts",
            "workers/back/wrangler.toml",
            "workers/back/index.ts",
        ] {
            assert_eq!(doc(&moved, file), doc(&plain, file), "{file}");
        }
        let receive = doc(&moved, "workers/core/wrangler.receive.toml").unwrap();
        assert!(
            receive.contains("binding = \"BYNK_FORWARD_SHOP_ORDERS\"\nservice = \"back\""),
            "{receive}"
        );
        assert!(receive.contains("transfer_from = \"back\""), "{receive}");
        let commit = doc(&moved, "workers/back/wrangler.commit.toml").unwrap();
        let own = doc(&plain, "workers/back/wrangler.toml").unwrap();
        assert!(
            commit.starts_with(own.trim_end()),
            "the commit variant is the source's own build plus the tombstone:\n{commit}\n---\n{own}"
        );
        assert!(
            commit.contains("[exports.Cart]\ntype = \"durable-object\"\nstate = \"transferred\"\ntransferred_to = \"core\"\n"),
            "{commit}"
        );
        assert!(!commit.contains("0 * * * *"), "{commit}");
    }

    /// #3565 (review of #4617): a publishing context moving to a Worker of its own. Its receive
    /// config still carries the publisher's routing table (#3898), so a moved publisher sends the
    /// same events; the receive entry re-exports everything the ordinary entry does; and its
    /// `replaces` tombstone, which names a namespace still on the source, stays out of the receive
    /// config.
    #[test]
    fn a_publishing_context_received_on_its_own_worker_exports_what_its_config_binds() {
        use bynk_project::worker_moves::{Incoming, MoveVariants};
        let dir = scratch_dir("moves_publishing");
        fs::write(dir.0.join("bynk.toml"), "[build]\ntarget = \"workers\"\n").unwrap();
        fs::create_dir_all(dir.0.join("src/shop")).unwrap();
        fs::write(
            dir.0.join("src/shop/orders.bynk"),
            "context shop.orders\n\nexports transparent { Paid }\nconsumes bynk { Events }\n\nevent Paid = {\n  id: String,\n}\n\nagent Cart replaces Trolley {\n  key id: String\n  store n: Cell[Int] = 0\n\n  on call bump() -> Effect[Int] { Effect.pure(1) }\n}\n\nservice pay {\n  on call(id: String) -> Effect[()] by Caller given Events {\n    Events.emit[Paid](Paid { id: id })\n  }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.0.join("src/shop/mail.bynk"),
            "context shop.mail\n\nconsumes shop.orders\nconsumes bynk { Logger }\n\nservice onPaid from Events(Paid) {\n  on event(e: Paid) -> Effect[()] given Logger {\n    Logger.info(e.id)\n  }\n}\n",
        )
        .unwrap();
        let plain = built_with(&dir, MoveVariants::default());
        let own = doc(&plain, "workers/shop-orders/wrangler.toml").unwrap();
        assert!(own.contains("__BYNK_EVENT_ROUTES"), "{own}");
        assert!(!own.contains("__EventsFanout"), "{own}");
        assert!(own.contains("renamed_to = \"Cart\""), "{own}");
        let moves = MoveVariants {
            receive: [(
                "shop-orders".to_string(),
                vec![Incoming {
                    context: "shop.orders".into(),
                    classes: vec!["Cart".into()],
                    from_script: "core".into(),
                }],
            )]
            .into(),
            ..MoveVariants::default()
        };
        let moved = built_with(&dir, moves);
        let config = doc(&moved, "workers/shop-orders/wrangler.receive.toml").unwrap();
        assert!(config.contains("__BYNK_EVENT_ROUTES"), "{config}");
        assert!(!config.contains("class_name = \"Cart\""), "{config}");
        assert!(!config.contains("Trolley"), "{config}");
        let entry = doc(&moved, "workers/shop-orders/index.receive.ts").unwrap();
        assert!(entry.contains("export * from \"./index.js\";"), "{entry}");
        let ordinary = doc(&moved, "workers/shop-orders/index.ts").unwrap();
        assert!(!ordinary.contains("__EventsFanout"), "{ordinary}");
    }

    /// #3565: a context leaving a group for a Worker of its own (the receiver is that Worker),
    /// the group it left giving up the class, and a dissolved source's stub.
    #[test]
    fn a_standalone_receiver_a_source_and_a_stub_write_their_variants() {
        use bynk_project::worker_moves::{Incoming, MoveVariants, Outgoing};
        let dir = moving_project("moves_standalone", "");
        let out = Outgoing {
            class: "Cart".into(),
            to_script: "shop-orders".into(),
        };
        let moves = MoveVariants {
            receive: [(
                "shop-orders".to_string(),
                vec![Incoming {
                    context: "shop.orders".into(),
                    classes: vec!["Cart".into()],
                    from_script: "core".into(),
                }],
            )]
            .into(),
            commit: [("shop-pricing".to_string(), vec![out.clone()])].into(),
            stubs: [("core".to_string(), ("core".to_string(), vec![out]))].into(),
        };
        let moved = built_with(&dir, moves);
        let entry = doc(&moved, "workers/shop-orders/index.receive.ts").unwrap();
        assert!(entry.contains("export * from \"./index.js\";"), "{entry}");
        assert!(
            entry.contains("env[\"BYNK_FORWARD_SHOP_ORDERS\"].fetch(request)"),
            "{entry}"
        );
        let commit = doc(&moved, "workers/shop-pricing/wrangler.commit.toml").unwrap();
        assert!(commit.contains("main = \"index.ts\""), "{commit}");
        assert!(
            commit.contains("[exports.Cart]\ntype = \"durable-object\"\nstate = \"transferred\"\ntransferred_to = \"shop-orders\"\n"),
            "{commit}"
        );
        let stub = doc(&moved, "workers/core/wrangler.commit.toml").unwrap();
        assert!(
            stub.contains("name = \"core\"\nmain = \"index.commit.ts\""),
            "{stub}"
        );
        assert!(
            doc(&moved, "workers/core/index.commit.ts")
                .unwrap()
                .contains("503")
        );
        // A stub has no `wrangler.toml`, so it is no Worker of the build.
        assert!(doc(&moved, "workers/core/wrangler.toml").is_none());
    }

    /// #4127: a worker group's table is laid over the project's, key by key.
    #[test]
    fn a_worker_group_overrides_observability_key_by_key() {
        let dir = workers_project(
            "observability_group",
            "[workers.observability]\nhead_sampling_rate = 0.5\nissues = true\n\n[deploy.workers.core]\ncontexts = [\"greet\"]\n\n[deploy.workers.core.observability]\nenabled = false\nissues = false\n",
        );
        let options = try_project_options(&dir.0).expect("reads");
        let out = project::compile_project(&options.target(project::BuildTarget::Workers))
            .unwrap_or_else(|f| {
                let msgs: Vec<&str> = f.errors.iter().map(|e| e.error.message.as_str()).collect();
                panic!("builds: {msgs:?}")
            });
        let text = out.artefacts.docs[Path::new("workers/core/wrangler.toml")].text();
        assert!(
            text.contains(
                "[observability]\nenabled = false\nhead_sampling_rate = 0.5\nissues = { enabled = false }\n"
            ),
            "the group sets `enabled` and `issues`, the project the rate: {text}"
        );
    }

    /// #4128: `cpu_ms` and `placement` reach `[limits]` and `[placement]`, are
    /// left out when unset, and a group's keys override the project's.
    #[test]
    fn manifest_cpu_limit_and_placement_reach_wrangler_toml() {
        let dir = workers_project("tuning_default", "[project]\nname = \"p\"\n");
        let (text, _) = greet_wrangler(try_project_options(&dir.0).expect("reads"));
        assert!(
            !text.contains("[limits]") && !text.contains("[placement]"),
            "{text}"
        );
        let dir = workers_project(
            "tuning_set",
            "[workers]\ncpu_ms = 50\nplacement = \"smart\"\n",
        );
        for options in [
            try_project_options(&dir.0).expect("reads"),
            project_options(&dir.0).expect("reads"),
        ] {
            let (text, _) = greet_wrangler(options);
            assert!(text.contains("[limits]\ncpu_ms = 50\n"), "{text}");
            assert!(text.contains("[placement]\nmode = \"smart\"\n"), "{text}");
        }
        let dir = workers_project(
            "tuning_group",
            "[workers]\ncpu_ms = 50\nplacement = \"smart\"\n\n[deploy.workers.core]\ncontexts = [\"greet\"]\ncpu_ms = 2000\nplacement = \"off\"\n",
        );
        let options = try_project_options(&dir.0).expect("reads");
        let out = project::compile_project(&options.target(project::BuildTarget::Workers))
            .unwrap_or_else(|f| {
                let msgs: Vec<&str> = f.errors.iter().map(|e| e.error.message.as_str()).collect();
                panic!("builds: {msgs:?}")
            });
        let text = out.artefacts.docs[Path::new("workers/core/wrangler.toml")].text();
        assert!(text.contains("[limits]\ncpu_ms = 2000\n"), "{text}");
        assert!(
            !text.contains("[placement]"),
            "the group turns placement off: {text}"
        );
        for bad in [
            "[workers]\ncpu_ms = 0\n",
            "[workers]\ncpu_ms = 300001\n",
            "[workers]\nplacement = \"nearby\"\n",
        ] {
            let dir = workers_project("tuning_bad", bad);
            assert!(
                matches!(
                    try_project_options(&dir.0),
                    Err(ProjectOptionsError::Paths(
                        ProjectPathsError::BadWorkers { .. }
                    ))
                ),
                "{bad}"
            );
        }
        // A bad group value takes the worker-group error path instead.
        for bad in [
            "[deploy.workers.core]\ncpu_ms = 0\n",
            "[deploy.workers.core]\nplacement = \"nearby\"\n",
        ] {
            let dir = workers_project("tuning_bad_group", bad);
            assert!(
                matches!(
                    try_project_options(&dir.0),
                    Err(ProjectOptionsError::Paths(
                        ProjectPathsError::BadWorkerGroup { .. }
                    ))
                ),
                "{bad}"
            );
        }
    }

    /// #1890: with no `[workers]` table, a Worker still gets the default flag.
    #[test]
    fn a_worker_gets_the_default_compatibility_flag_without_a_workers_table() {
        let dir = workers_project("compat_flags_default_1890", "[project]\nname = \"p\"\n");
        let (text, warnings) = greet_wrangler(try_project_options(&dir.0).expect("reads"));
        assert!(
            text.contains(
                "compatibility_flags = [\"global_fetch_strictly_public\", \"nodejs_als\"]\n"
            ),
            "{text}"
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// #1890: a non-string flag is refused on the CLIs' strict path.
    #[test]
    fn try_project_options_refuses_a_non_string_compatibility_flag() {
        let dir = workers_project(
            "compat_flags_bad_1890",
            "[workers]\ncompatibility_flags = [\"nodejs_compat\", 2]\n",
        );
        match try_project_options(&dir.0) {
            Err(ProjectOptionsError::Paths(ProjectPathsError::NotAStringList { .. })) => {}
            Err(e) => panic!("wrong error: {e:?}"),
            Ok(_) => panic!("a non-string flag must be refused"),
        }
    }
}

#[cfg(test)]
mod display_path_tests {
    use super::display_path;
    use std::path::Path;

    #[test]
    fn a_relative_root_is_joined_as_typed() {
        assert_eq!(
            display_path(Path::new("test/fixtures/x"), Path::new("src/a.bynk")),
            "test/fixtures/x/src/a.bynk"
        );
    }

    /// `bynk check` defaults its input to `.`; that adds no `./`.
    #[test]
    fn a_dot_root_adds_no_prefix() {
        assert_eq!(
            display_path(Path::new("."), Path::new("src/a.bynk")),
            "src/a.bynk"
        );
        assert_eq!(
            display_path(Path::new(""), Path::new("./src/a.bynk")),
            "src/a.bynk"
        );
    }

    /// `bynk dev` hands an absolute root; inside the cwd it shows relative.
    #[test]
    fn an_absolute_root_inside_the_cwd_is_shown_relative() {
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(
            display_path(&cwd.join("proj"), Path::new("src/a.bynk")),
            "proj/src/a.bynk"
        );
        // A canonicalised root (on Windows, a verbatim `\\?\` path) too.
        let canonical = cwd.canonicalize().unwrap();
        assert_eq!(
            display_path(&canonical.join("proj"), Path::new("src/a.bynk")),
            "proj/src/a.bynk"
        );
    }

    /// Outside the cwd, the path stays absolute, with `/` separators.
    #[test]
    fn an_absolute_root_outside_the_cwd_is_shown_absolute() {
        let cwd = std::env::current_dir().unwrap();
        let outside = cwd.parent().unwrap().join("bynk-display-path-elsewhere");
        let shown = display_path(&outside, Path::new("src/a.bynk"));
        assert!(
            shown.ends_with("bynk-display-path-elsewhere/src/a.bynk"),
            "{shown}"
        );
        assert!(
            !shown.contains('\\') && !shown.starts_with("//?/"),
            "{shown}"
        );
    }

    /// On Windows, a verbatim root outside the cwd loses its `\\?\` prefix.
    #[cfg(windows)]
    #[test]
    fn a_verbatim_root_outside_the_cwd_loses_its_prefix() {
        assert_eq!(
            display_path(Path::new(r"\\?\C:\elsewhere"), Path::new("src/a.bynk")),
            "C:/elsewhere/src/a.bynk"
        );
    }
}
