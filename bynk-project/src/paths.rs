use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::discovery::read_source;
use crate::json::json_string;

/// v0.17 [DECISION L] stub: a version range is *unpinned* — and rejected — when
/// it is empty, `*`/`x`/`latest`, or otherwise carries no concrete version
/// number. A pinned range names at least one digit (`^5`, `~1.2`, `1.2.3`,
/// `>=1.0 <2`). No allow-list or registry check yet.
pub fn is_unpinned_range(range: &str) -> bool {
    let r = range.trim();
    if r.is_empty() || r == "*" || r.eq_ignore_ascii_case("x") || r.eq_ignore_ascii_case("latest") {
        return true;
    }
    !r.chars().any(|c| c.is_ascii_digit())
}

/// Render the build output's minimal `package.json`: `"type": "module"`, and
/// the adapter-declared dependencies when there are any.
///
/// #2148: the emitted modules are ES modules, and the emitted tsconfig's
/// `module: NodeNext` takes each file's format from the nearest
/// `package.json`. Declaring `"type": "module"` beside the output makes `tsc`
/// check and build it as ES modules, under the same rules Node applies when it
/// runs them (`.js` specifiers on relative imports, no CommonJS idioms).
pub fn render_package_json(deps: &std::collections::BTreeMap<String, String>) -> String {
    let mut out = String::from("{\n  \"type\": \"module\"");
    if !deps.is_empty() {
        out.push_str(",\n  \"dependencies\": {\n");
        let entries: Vec<String> = deps
            .iter()
            .map(|(pkg, range)| format!("    {}: {}", json_string(pkg), json_string(range)))
            .collect();
        out.push_str(&entries.join(",\n"));
        out.push_str("\n  }");
    }
    out.push_str("\n}\n");
    out
}

/// Normalise a relative path by resolving `.` and `..` components, so a binding
/// clause like `./tokens.binding.ts` beside `src/tokens.bynk` yields the output
/// path `tokens.binding.ts`.
pub fn normalize_rel(p: &Path) -> PathBuf {
    let mut out: Vec<std::ffi::OsString> = Vec::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => out.push(s.to_os_string()),
            Component::RootDir | Component::Prefix(_) => {}
        }
    }
    out.iter().collect()
}

/// v0.113 (DECISION S): the project's source tree, read from `bynk.toml`'s
/// `[paths]` section. Test-ness is a property of the `suite` declaration, not of
/// a directory, so the layout is a flat **`include`** list of trees to compile
/// and an **`exclude`** list of subtrees to skip — not the role-named
/// `src`/`tests` split. Each `include` entry is a root walked for `.bynk` files;
/// a file's identity path is relative to the `include` root that contains it.
#[derive(Debug, Clone)]
pub struct ProjectPaths {
    /// Trees to compile, relative to the project root. Defaults to the
    /// conventional roots that exist (`src`, and `tests` when present), else the
    /// project root itself.
    pub include: Vec<PathBuf>,
    /// Subtrees to skip during discovery (monorepo, vendored, or generated
    /// `.bynk`), relative to the project root.
    pub exclude: Vec<PathBuf>,
}

impl ProjectPaths {
    /// The default layout when `bynk.toml` declares no `[paths] include`: the
    /// conventional `src`/`tests` roots that exist under `project_root`, or the
    /// project root itself when neither does. This keeps a conventional
    /// `src/`(+`tests/`) project working with no config, and lets a flat project
    /// (`.bynk` at the root, no `src/`) compile with no config either.
    pub fn conventional(project_root: &Path) -> Self {
        let mut include = Vec::new();
        for role in ["src", "tests"] {
            if project_root.join(role).is_dir() {
                include.push(PathBuf::from(role));
            }
        }
        if include.is_empty() {
            include.push(PathBuf::from("."));
        }
        ProjectPaths {
            include,
            exclude: Vec::new(),
        }
    }
}

/// Like [`try_read_project_paths`], but honours `overlay` for `bynk.toml`
/// itself — the in-memory test seam's (#57) one remaining disk read outside
/// `discovery::read_source`, now routed through the same helper so a test
/// can supply a virtual `bynk.toml` with no on-disk file at all. `#[cfg(test)]`
/// because that's its only consumer today; drop the gate if a non-test caller
/// needs it (`try_read_project_paths_with`, which this wraps, has none of that
/// restriction — production code already reaches it through the always-on
/// `try_read_project_paths`).
#[cfg(test)]
pub(crate) fn read_project_paths_with(
    project_root: &Path,
    overlay: &HashMap<PathBuf, String>,
) -> ProjectPaths {
    try_read_project_paths_with(project_root, overlay)
        .unwrap_or_else(|_| ProjectPaths::conventional(project_root))
}

/// A problem in `bynk.toml` that [`try_read_project_paths`] surfaces instead
/// of silently falling back to the conventional layout.
#[derive(Debug)]
pub enum ProjectPathsError {
    /// `bynk.toml` exists but does not parse as TOML (e.g. a trailing comma).
    Malformed,
    /// `[paths]` has a key other than `include`/`exclude` — most likely a typo
    /// (`inculde`) that was silently read as "no include list".
    UnknownKey(String),
    /// #1665: a top-level entry that isn't one of the manifest's tables
    /// ([`MANIFEST_TABLES`]): a typo (`[pahts]`), or a table for a planned
    /// feature (`[dependencies]`) that would otherwise read as working.
    UnknownTable(String),
    /// #1665: a key at the top level of `bynk.toml`, outside any table.
    TopLevelKey(String),
    /// #1665: a key in `[project]`, `[lsp]` or `[workers]` that the table
    /// doesn't have. (`[paths]` reports [`Self::UnknownKey`]; `[fmt]` is
    /// checked by its own reader, which owns its keys.)
    UnknownTableKey { table: &'static str, key: String },
    /// #1890: a key that must be a list of strings holds something else: a
    /// bare string, a number, or a list with a non-string entry
    /// (`[workers] compatibility_flags = ["a", 1]`).
    NotAStringList {
        table: &'static str,
        key: &'static str,
    },
    /// A key that must be a boolean holds something else
    /// (`[workers] workers_dev = "no"`).
    NotABool {
        table: &'static str,
        key: &'static str,
    },
    /// #3054: a `[build]` key whose value isn't one the key accepts.
    BadBuild { key: &'static str, reason: String },
    /// #3054: a `[profile.<name>]` table that isn't well formed.
    BadProfile { profile: String, reason: String },
    /// #3319: a `[deploy.hyperdrive.<Capability>]` or `[dev.hyperdrive.<Capability>]`
    /// entry that is not well formed. Never carries the value it was given: a
    /// connection string written there is a secret.
    BadHyperdrive {
        table: &'static str,
        capability: String,
        reason: String,
    },
    /// #3477: a `[deploy.containers.<Capability>]` entry that is not well formed.
    BadContainers {
        table: &'static str,
        capability: String,
        reason: String,
    },
    /// #3479: a `[deploy.vectorize.<Capability>]` entry that is not well formed.
    BadVectorize {
        table: &'static str,
        capability: String,
        reason: String,
    },
    /// #3883: a `[deploy.email."<address>"]` entry that is not well formed. An empty
    /// `address` names the table itself.
    BadEmailDeploy { address: String, reason: String },
    /// #3790: a `[deploy.environments.<env>]` entry that is not well formed. An empty
    /// `environment` names the table itself.
    BadDeployEnvironment { environment: String, reason: String },
    /// #3517: a `tail_consumers` list (in `[deploy]` or a worker group) that is not well formed.
    BadTailConsumers { reason: String },
    /// #3562: a `[deploy.workers.<key>]` group that is not well formed, or
    /// that breaks a rule across groups. The reason may lead with the
    /// `bynk.deploy.*` code it is.
    BadWorkerGroup { key: String, reason: String },
    /// #3941: a `[vars]` or `[env.<name>.vars]` table that is not well formed.
    BadVars { reason: String },
    /// #4127: a `[workers.observability]` table that is not well formed.
    BadObservability { reason: String },
    /// #4128: a `[workers]` `cpu_ms` or `placement` that is not well formed.
    BadWorkers { reason: String },
    /// #3478: a `[dev]` acknowledgement (`ai = "allow"`) holding anything but
    /// `"allow"`.
    BadDevAck { key: String, reason: String },
    /// #2138: a `[test.targets.<name>]` entry that is not well formed.
    BadTestTarget { target: String, reason: String },
    /// #3321: a `[test] postgres` value that is not one the key accepts.
    BadTestPostgres { reason: String },
    /// A `[faults] url` that isn't the address of a copy of Bynk Faults.
    BadFaults { reason: String },
    /// #2207 (`project_and_package`): both `[project]` and `[package]`, so the
    /// project would have two names.
    ProjectAndPackage,
    /// #2207: a `[package]` key whose value isn't well formed (decision D).
    BadPackage { key: &'static str, reason: String },
    /// #5565: `edition` in `[project]` or `[package]` that isn't an edition
    /// this toolchain knows ([`crate::manifest::EDITIONS`]).
    BadEdition { table: &'static str, reason: String },
    /// #2207: a `[dependencies]`/`[dev-dependencies]` entry that isn't well
    /// formed (decisions A and G).
    BadDependency {
        table: &'static str,
        alias: String,
        reason: String,
    },
    /// #2207: a key a map table's entry doesn't have.
    UnknownEntryKey {
        table: &'static str,
        entry: String,
        key: String,
    },
    /// #2207: a `[registries.<name>]` entry that isn't well formed (decision E).
    BadRegistry { name: String, reason: String },
    /// #2207 (decision E): a credential written into `[registries.<name>]`.
    RegistryCredential { name: String },
    /// #2207: a `[workspace]` that isn't well formed, or whose members can't
    /// be resolved (decision C).
    BadWorkspace { reason: String },
    /// #2207 (decision C): a table other than `[workspace]`/`[registries]` in
    /// a workspace root's manifest.
    WorkspaceRootTable(String),
    /// #2207 (decision C): a workspace root holding sources of its own.
    WorkspaceRootSources,
    /// #2207 (decision C): a project command run at a workspace root, which is
    /// not a project.
    WorkspaceRoot,
    /// #2207 (decision C): a workspace member declaring `[registries]`, which
    /// only the root may.
    MemberRegistries { workspace: PathBuf },
    /// #2207 (decision C): a workspace member that is itself a workspace.
    NestedWorkspace { workspace: PathBuf },
}

/// #1665: the tables `bynk.toml` may hold, each with the keys it accepts.
/// `[fmt]`'s keys are `bynk-fmt`'s to check (`FmtConfig`, `deny_unknown_fields`),
/// so its list here is empty and unchecked.
pub const MANIFEST_TABLES: &[(&str, &[&str])] = &[
    ("project", &["name", "version", "edition"]),
    (
        "package",
        &[
            "name",
            "version",
            "description",
            "license",
            "repository",
            "toolchain",
            "edition",
            "exports",
        ],
    ),
    ("paths", &["include", "exclude"]),
    ("fmt", &[]),
    ("lsp", &["diagnostics_mode", "diagnostics_debounce_ms"]),
    (
        "workers",
        &[
            "compatibility_flags",
            "workers_dev",
            "observability",
            "cpu_ms",
            "placement",
        ],
    ),
    (
        "deploy",
        &[
            "hyperdrive",
            "vectorize",
            "containers",
            "workers",
            "email",
            "environments",
            "tail_consumers",
        ],
    ),
    (
        "dev",
        &[
            "hyperdrive",
            "ai",
            "ai-search",
            "mtls",
            "analytics-sql",
            "vectorize",
            "vectorize-index",
        ],
    ),
    (
        "build",
        &[
            "out",
            "target",
            "platform",
            "emit",
            "package_manager",
            "client",
        ],
    ),
    ("check", &["d1_sql"]),
    ("profile", PROFILE_NAMES),
    ("unstable", &["allow"]),
    ("test", &["targets", "mutate", "postgres"]),
    ("faults", &["url"]),
    ("workspace", &["members", "exclude"]),
    // #3941: the build-time variables of `env(NAME)` constants. Their keys are
    // the user's own names, so the key lists are empty (unchecked here) and
    // `vars::vars_from` checks the shape.
    ("vars", &[]),
    ("env", &[]),
];

/// #3054: the named build profiles, each a `[profile.<name>]` table. The set is
/// fixed: `dev` builds with the function-contract call-site guard, `release`
/// without it.
pub const PROFILE_NAMES: &[&str] = &["dev", "release"];

/// The keys a `[profile.<name>]` table accepts.
const PROFILE_KEYS: &[&str] = &["contracts"];

/// #2207 (packaging slice 1): the **map tables**, each with the keys one of
/// its entries accepts. A map table's own keys are names the user chooses
/// (dependency aliases, registry names), checked against decision G's grammar;
/// each entry is a table of fixed keys, refused with did-you-mean like
/// [`MANIFEST_TABLES`]' keys are.
pub const MANIFEST_MAP_TABLES: &[(&str, &[&str])] = &[
    ("dependencies", crate::manifest::DEPENDENCY_KEYS),
    ("dev-dependencies", crate::manifest::DEPENDENCY_KEYS),
    ("registries", crate::manifest::REGISTRY_KEYS),
];

/// The tables a workspace root's `bynk.toml` may hold (decision C).
const WORKSPACE_ROOT_TABLES: &[&str] = &["workspace", "registries"];

/// Tables a user might write for a feature that is designed but not built,
/// with the issue that tracks it.
const PLANNED_TABLES: &[(&str, &str)] = &[];

/// Every table name `bynk.toml` accepts, fixed-key and map tables alike, in
/// documentation order.
fn all_tables() -> impl Iterator<Item = &'static str> {
    MANIFEST_TABLES
        .iter()
        .chain(MANIFEST_MAP_TABLES)
        .map(|(t, _)| *t)
}

/// The manifest's tables as
/// `` `[project]`, `[paths]`, `[fmt]`, `[lsp]` <conj> `[workers]` ``, from
/// [`MANIFEST_TABLES`], so a message can't fall behind it.
fn table_list(conj: &str) -> String {
    let names: Vec<String> = all_tables().map(|t| format!("`[{t}]`")).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} {conj} {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// The closest of `candidates` to `name`, if any is within two edits.
pub fn did_you_mean<'a>(
    name: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    candidates
        .into_iter()
        .map(|c| (edit_distance(name, c), c))
        .filter(|(d, _)| *d <= 2)
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

/// Levenshtein distance over chars.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

impl std::fmt::Display for ProjectPathsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProjectPathsError::Malformed => write!(f, "`bynk.toml` is not valid TOML"),
            ProjectPathsError::UnknownKey(k) => {
                write!(
                    f,
                    "`[paths]` has no key named `{k}` — did you mean `include` or `exclude`?"
                )
            }
            ProjectPathsError::UnknownTable(name) => {
                write!(f, "`bynk.toml` has no table named `[{name}]` — ")?;
                if let Some((_, issue)) = PLANNED_TABLES.iter().find(|(t, _)| *t == name) {
                    write!(f, "it is planned but not yet supported ({issue})")
                } else if let Some(t) = did_you_mean(name, all_tables()) {
                    write!(f, "did you mean `[{t}]`?")
                } else {
                    write!(f, "the tables are {}", table_list("and"))
                }
            }
            ProjectPathsError::TopLevelKey(key) => {
                // #1770 review: a table's own name written as a plain value
                // (`paths = "src"`).
                if all_tables().any(|t| t == key) {
                    return write!(
                        f,
                        "`{key}` in `bynk.toml` must be a table — write it as `[{key}]`"
                    );
                }
                write!(f, "`bynk.toml` has a key `{key}` outside any table — ")?;
                match MANIFEST_TABLES
                    .iter()
                    .find(|(_, keys)| keys.contains(&key.as_str()))
                {
                    Some((table, _)) => write!(f, "did you mean it under `[{table}]`?"),
                    None => write!(f, "keys belong in {}", table_list("or")),
                }
            }
            ProjectPathsError::UnknownTableKey { table, key } => {
                let keys = MANIFEST_TABLES
                    .iter()
                    .find(|(t, _)| t == table)
                    .map(|(_, k)| *k)
                    .unwrap_or_default();
                write!(f, "`[{table}]` has no key named `{key}` — ")?;
                match did_you_mean(key, keys.iter().copied()) {
                    Some(k) => write!(f, "did you mean `{k}`?"),
                    None => {
                        let list: Vec<String> = keys.iter().map(|k| format!("`{k}`")).collect();
                        write!(f, "its keys are {}", list.join(", "))
                    }
                }
            }
            ProjectPathsError::NotAStringList { table, key } => write!(
                f,
                "`[{table}]` `{key}` must be a list of strings, like `{key} = [\"nodejs_compat\"]`"
            ),
            ProjectPathsError::NotABool { table, key } => write!(
                f,
                "`[{table}]` `{key}` must be `true` or `false`, like `{key} = false`"
            ),
            ProjectPathsError::BadBuild { key, reason } => {
                write!(f, "`[build]` `{key}` {reason}")
            }
            ProjectPathsError::BadProfile { profile, reason } => {
                write!(f, "`[profile.{profile}]` {reason}")
            }
            ProjectPathsError::BadHyperdrive {
                table,
                capability,
                reason,
            } => {
                write!(f, "`[{table}.{capability}]` {reason}")
            }
            ProjectPathsError::BadContainers {
                table,
                capability,
                reason,
            } => {
                write!(f, "`[{table}.{capability}]` {reason}")
            }
            ProjectPathsError::BadVectorize {
                table,
                capability,
                reason,
            } => {
                write!(f, "`[{table}.{capability}]` {reason}")
            }
            ProjectPathsError::BadTailConsumers { reason } => write!(f, "`[deploy]` {reason}"),
            ProjectPathsError::BadEmailDeploy { address, reason } if address.is_empty() => {
                write!(f, "`[deploy.email]` {reason}")
            }
            ProjectPathsError::BadEmailDeploy { address, reason } => {
                write!(f, "`[deploy.email.\"{address}\"]` {reason}")
            }
            ProjectPathsError::BadDeployEnvironment {
                environment,
                reason,
            } if environment.is_empty() => {
                write!(f, "`[deploy.environments]` {reason}")
            }
            ProjectPathsError::BadDeployEnvironment {
                environment,
                reason,
            } => {
                write!(f, "`[deploy.environments.{environment}]` {reason}")
            }
            ProjectPathsError::BadWorkers { reason } => write!(f, "`[workers]` {reason}"),
            ProjectPathsError::BadVars { reason } => write!(f, "{reason}"),
            ProjectPathsError::BadObservability { reason } => {
                write!(f, "`[workers.observability]` {reason}")
            }
            ProjectPathsError::BadWorkerGroup { key, reason } if key.is_empty() => {
                write!(f, "`[deploy.workers]` {reason}")
            }
            ProjectPathsError::BadWorkerGroup { key, reason } => {
                write!(f, "`[deploy.workers.{key}]` {reason}")
            }
            ProjectPathsError::BadDevAck { key, reason } => {
                write!(f, "`[dev]` `{key}` {reason}")
            }
            ProjectPathsError::BadTestTarget { target, reason } => {
                write!(f, "`[test.targets.{target}]` {reason}")
            }
            ProjectPathsError::BadTestPostgres { reason } => {
                write!(f, "`[test]` `postgres` {reason}")
            }
            ProjectPathsError::BadFaults { reason } => write!(f, "`[faults]` `url` {reason}"),
            ProjectPathsError::ProjectAndPackage => write!(
                f,
                "`bynk.toml` has both `[project]` and `[package]` — a package is named by `[package] name`, so remove `[project]`"
            ),
            ProjectPathsError::BadPackage { key, reason } => {
                write!(f, "`[package]` `{key}` {reason}")
            }
            ProjectPathsError::BadEdition { table, reason } => {
                write!(f, "`[{table}]` `edition` {reason}")
            }
            ProjectPathsError::BadDependency {
                table,
                alias,
                reason,
            } => write!(f, "`[{table}]` `{alias}` {reason}"),
            ProjectPathsError::UnknownEntryKey { table, entry, key } => {
                let keys = MANIFEST_MAP_TABLES
                    .iter()
                    .find(|(t, _)| t == table)
                    .map(|(_, k)| *k)
                    .unwrap_or_default();
                let place = if *table == "registries" {
                    format!("`[registries.{entry}]`")
                } else {
                    format!("`[{table}]` `{entry}`")
                };
                write!(f, "{place} has no key named `{key}` — ")?;
                match did_you_mean(key, keys.iter().copied()) {
                    Some(k) => write!(f, "did you mean `{k}`?"),
                    None => {
                        let list: Vec<String> = keys.iter().map(|k| format!("`{k}`")).collect();
                        write!(f, "its keys are {}", list.join(", "))
                    }
                }
            }
            ProjectPathsError::BadRegistry { name, reason } => {
                write!(f, "`[registries.{name}]` {reason}")
            }
            ProjectPathsError::RegistryCredential { name } => write!(
                f,
                "`[registries.{name}]` has a `token` — credentials belong in `{}` or the user credentials file, never in `bynk.toml`",
                crate::manifest::registry_token_var(name)
            ),
            ProjectPathsError::BadWorkspace { reason } => write!(f, "`[workspace]` {reason}"),
            ProjectPathsError::WorkspaceRootTable(table) => write!(
                f,
                "a workspace root's `bynk.toml` holds only `[workspace]` and `[registries]` — `[{table}]` belongs in a member's `bynk.toml`"
            ),
            ProjectPathsError::WorkspaceRootSources => write!(
                f,
                "a workspace root holds no sources of its own — move them into a member"
            ),
            ProjectPathsError::WorkspaceRoot => write!(
                f,
                "this is a workspace root, not a project — run the command inside a member (`bynk check`, `fmt` and `test` run across every member from here)"
            ),
            ProjectPathsError::MemberRegistries { workspace } => write!(
                f,
                "`[registries]` belongs in the workspace root's `bynk.toml` (`{}`), not a member's",
                workspace.join("bynk.toml").display()
            ),
            ProjectPathsError::NestedWorkspace { workspace } => write!(
                f,
                "this project is a member of the workspace at `{}`, so it can't declare a `[workspace]` of its own",
                workspace.display()
            ),
        }
    }
}

/// #1665: check `bynk.toml`'s table set and the keys of `[project]` and
/// `[lsp]` ([`MANIFEST_TABLES`]). Every other reader takes only its own table
/// and ignores the rest, so an unknown table (`[dependencies]`, a typo'd
/// `[pahts]`) used to build cleanly with none of its intended behaviour.
///
/// Kept apart from [`try_read_project_paths_with`] on purpose: the CLIs call
/// both and refuse an unknown table, while the language server reads `[paths]`
/// alone and keeps serving, so an extra table can't cost an editor its
/// `include` layout. `Ok` when there is no `bynk.toml`. A manifest that doesn't
/// parse is [`ProjectPathsError::Malformed`].
pub fn check_manifest(
    project_root: &Path,
    overlay: &HashMap<PathBuf, String>,
) -> Result<(), ProjectPathsError> {
    let toml_path = project_root.join("bynk.toml");
    let Ok(content) = read_source(&toml_path, overlay) else {
        return Ok(());
    };
    check_manifest_str(&content)?;
    // #2207 (decision C): a workspace member may not declare `[registries]`
    // or a `[workspace]` of its own. Finding the workspace reads the disk, so
    // it happens only when one of those tables is there to refuse.
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| ProjectPathsError::Malformed)?;
    if (doc.contains_key("registries") || doc.contains_key("workspace"))
        && let Some(workspace) = crate::workspace::find_parent_workspace(project_root)
    {
        return Err(if doc.contains_key("workspace") {
            ProjectPathsError::NestedWorkspace { workspace }
        } else {
            ProjectPathsError::MemberRegistries { workspace }
        });
    }
    Ok(())
}

/// [`check_manifest`] over a manifest's text: every check that needs no
/// other file.
pub fn check_manifest_str(content: &str) -> Result<(), ProjectPathsError> {
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| ProjectPathsError::Malformed)?;
    let mut declared: Vec<&'static str> = Vec::new();
    for (name, value) in &doc {
        // #1770 review: a planned table names its issue whatever shape it is
        // written in (`[[deploy]]`, `deploy = [...]`).
        if PLANNED_TABLES.iter().any(|(t, _)| t == name) {
            return Err(ProjectPathsError::UnknownTable(name.clone()));
        }
        let known = MANIFEST_TABLES
            .iter()
            .map(|(t, keys)| (*t, *keys, false))
            .chain(
                MANIFEST_MAP_TABLES
                    .iter()
                    .map(|(t, keys)| (*t, *keys, true)),
            )
            .find(|(t, _, _)| t == name);
        let Some((table, keys, is_map)) = known else {
            return Err(if value.is_table() {
                ProjectPathsError::UnknownTable(name.clone())
            } else {
                ProjectPathsError::TopLevelKey(name.clone())
            });
        };
        // #1770 review: a known table's name holding a plain value
        // (`paths = "src"`, `dependencies = ["acme"]`) would otherwise read as
        // an absent table.
        let Some(entries) = value.as_table() else {
            return Err(ProjectPathsError::TopLevelKey(name.clone()));
        };
        declared.push(table);
        // #2207: a map table's keys are names the user chooses; its readers
        // check each name's grammar, then each entry's keys.
        if is_map {
            match table {
                "dependencies" | "dev-dependencies" => {
                    crate::manifest::dependencies_from(table, entries)?;
                }
                _ => {
                    crate::manifest::registries_from(entries)?;
                }
            }
            continue;
        }
        if keys.is_empty() {
            continue;
        }
        for key in entries.keys() {
            if !keys.contains(&key.as_str()) {
                return Err(match table {
                    "paths" => ProjectPathsError::UnknownKey(key.clone()),
                    _ => ProjectPathsError::UnknownTableKey {
                        table,
                        key: key.clone(),
                    },
                });
            }
        }
        match table {
            "workers" => drop(workers_config_from(entries)?),
            "build" => drop(build_config_from(entries)?),
            "profile" => drop(profiles_from(entries)?),
            "unstable" => drop(unstable_config_from(entries)?),
            "test" => {
                drop(test_targets_from(entries)?);
                test_postgres_from(entries)?;
            }
            "faults" => drop(crate::faults::faults_url_from(entries)?),
            "project" => crate::manifest::check_edition("project", entries)?,
            "package" => {
                drop(crate::manifest::package_config_from(entries)?);
                crate::manifest::check_edition("package", entries)?;
            }
            "workspace" => drop(crate::manifest::workspace_config_from(entries)?),
            "deploy" => {
                drop(crate::hyperdrive::deploy_hyperdrive_from(entries)?);
                drop(crate::vectorize::deploy_vectorize_from(entries)?);
                drop(crate::email_deploy::deploy_email_from(entries)?);
                drop(crate::tail_consumers::deploy_tail_consumers_from(entries)?);
                drop(crate::trace_sample::deploy_trace_sample_from(entries)?);
                drop(crate::containers::deploy_containers_from(entries)?);
                drop(crate::worker_groups::deploy_workers_from(entries)?);
            }
            "dev" => {
                drop(crate::hyperdrive::dev_hyperdrive_from(entries)?);
                drop(crate::dev_ack::dev_acks_from(entries)?);
                drop(crate::vectorize::dev_vectorize_index_from(entries)?);
            }
            _ => {}
        }
    }
    // #3941: `[vars]` and `[env.<name>.vars]` take user-chosen names, so their
    // shape is checked here, not by a key list.
    drop(crate::vars::vars_from(&doc)?);
    // #2207: the rules across tables.
    if declared.contains(&"project") && declared.contains(&"package") {
        return Err(ProjectPathsError::ProjectAndPackage);
    }
    if declared.contains(&"workspace")
        && let Some(other) = declared.iter().find(|t| !WORKSPACE_ROOT_TABLES.contains(t))
    {
        return Err(ProjectPathsError::WorkspaceRootTable((*other).to_string()));
    }
    Ok(())
}

/// Read `bynk.toml`'s `[paths]` section, surfacing a malformed manifest — a
/// parse failure or an unrecognised `[paths]` key — as an error instead of
/// silently falling back to the conventional layout (the previous
/// `read_project_paths` total form's behaviour, R3.8 — deleted in favour of
/// this at all 18 of its callers, #1113).
///
/// R3.9 (#1113): `[paths] include` is no longer capped at one or two trees —
/// [`crate::roots::Roots::trees`] walks every entry, so this no longer rejects
/// a longer list.
pub fn try_read_project_paths(project_root: &Path) -> Result<ProjectPaths, ProjectPathsError> {
    let toml_path = project_root.join("bynk.toml");
    let overlay = match fs::read_to_string(&toml_path) {
        Ok(text) => HashMap::from([(toml_path, text)]),
        Err(_) => HashMap::new(),
    };
    try_read_project_paths_with(project_root, &overlay)
}

/// Like [`try_read_project_paths`], but honours `overlay` for `bynk.toml`
/// itself, the same way `discovery::read_source` does for every other file.
pub fn try_read_project_paths_with(
    project_root: &Path,
    overlay: &HashMap<PathBuf, String>,
) -> Result<ProjectPaths, ProjectPathsError> {
    let toml_path = project_root.join("bynk.toml");
    let Ok(content) = read_source(&toml_path, overlay) else {
        return Ok(ProjectPaths::conventional(project_root));
    };
    let Ok(doc) = content.parse::<toml::Table>() else {
        return Err(ProjectPathsError::Malformed);
    };
    let paths = doc.get("paths").and_then(|v| v.as_table());
    if let Some(t) = paths {
        for k in t.keys() {
            if k != "include" && k != "exclude" {
                return Err(ProjectPathsError::UnknownKey(k.clone()));
            }
        }
    }
    let list = |key: &str| -> Vec<PathBuf> {
        match paths.and_then(|t| t.get(key)) {
            Some(toml::Value::Array(items)) => items
                .iter()
                .filter_map(|v| v.as_str())
                .map(PathBuf::from)
                .collect(),
            Some(toml::Value::String(s)) => vec![PathBuf::from(s)],
            _ => Vec::new(),
        }
    };
    let mut include = list("include");
    let exclude = list("exclude");
    if include.is_empty() {
        include = ProjectPaths::conventional(project_root).include;
    }
    Ok(ProjectPaths { include, exclude })
}

/// #1890: the project's `[workers]` table, settings for the Cloudflare
/// Workers a `workers`-target build emits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkersConfig {
    /// Extra Cloudflare compatibility flags, in manifest order, for every
    /// Worker's `wrangler.toml`, after the compiler's default set. The names
    /// pass through unvalidated, since Cloudflare adds flags faster than a
    /// list here could follow. Duplicates are kept here: the emitter drops
    /// them and warns.
    pub compatibility_flags: Vec<String>,
    /// `workers_dev` for every Worker's `wrangler.toml`: whether the Worker is
    /// served on its `*.workers.dev` URL. `None` leaves the key out, so
    /// Cloudflare's default (on) applies.
    pub workers_dev: Option<bool>,
    /// #4127: the project's Workers Logs settings, from
    /// `[workers.observability]`; on, keeping every invocation, when the table
    /// is absent.
    pub observability: crate::observability::Observability,
    /// #4128: the project's CPU limit and Smart Placement, from `[workers]`'s
    /// `cpu_ms` and `placement`; unset leaves Cloudflare's defaults.
    pub tuning: crate::worker_tuning::WorkerTuning,
}

/// Read `bynk.toml`'s `[workers]` table, honouring `overlay` for `bynk.toml`
/// the way [`try_read_project_paths_with`] does. No manifest, or no
/// `[workers]` table, is the empty [`WorkersConfig`]. A manifest that doesn't
/// parse is [`ProjectPathsError::Malformed`], and a `compatibility_flags`
/// that isn't a list of strings is [`ProjectPathsError::NotAStringList`]. The
/// shape is checked here as well as in [`check_manifest`], because some
/// callers (the e2e harness) read the table without the whole-manifest check.
pub fn try_read_workers_config_with(
    project_root: &Path,
    overlay: &HashMap<PathBuf, String>,
) -> Result<WorkersConfig, ProjectPathsError> {
    let toml_path = project_root.join("bynk.toml");
    let Ok(content) = read_source(&toml_path, overlay) else {
        return Ok(WorkersConfig::default());
    };
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| ProjectPathsError::Malformed)?;
    match doc.get("workers").and_then(|v| v.as_table()) {
        Some(t) => workers_config_from(t),
        None => Ok(WorkersConfig::default()),
    }
}

/// [`try_read_workers_config_with`], reading `bynk.toml` from disk.
pub fn try_read_workers_config(project_root: &Path) -> Result<WorkersConfig, ProjectPathsError> {
    let toml_path = project_root.join("bynk.toml");
    let overlay = match fs::read_to_string(&toml_path) {
        Ok(text) => HashMap::from([(toml_path, text)]),
        Err(_) => HashMap::new(),
    };
    try_read_workers_config_with(project_root, &overlay)
}

/// #3054: the project's `[build]` table, the defaults `bynk build` takes
/// when a flag is not given. Each key is `None` when unset; `bynk build`
/// applies the built-in default (`out`, `bundle`, `cloudflare`, `ts`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildConfig {
    /// Output directory, relative to the project root.
    pub out: Option<String>,
    /// `bundle` or `workers`.
    pub target: Option<String>,
    /// `cloudflare`, `node` or `browser`.
    pub platform: Option<String>,
    /// `ts` or `js`.
    pub emit: Option<String>,
    /// #3350: the package manager that installs the generated build
    /// directory's npm packages: `npm`, `pnpm`, `bun` or `yarn`.
    pub package_manager: Option<String>,
    /// #3508: `[build.client]`, where `bynk build` writes the typed TypeScript
    /// client (`bynk client`). Absent, `bynk build` writes none.
    pub client: Option<ClientConfig>,
    /// The `[profile.<name>]` tables present, by profile name.
    pub profiles: BTreeMap<String, ProfileConfig>,
}

/// #3508: the `[build.client]` table: where the typed TypeScript client for the
/// project's `from http` services is written, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientConfig {
    /// Where to write it, relative to the project root. A file with
    /// `layout = "file"`, a directory with `layout = "dir"`. It may leave the
    /// project: a front end often lives beside the Bynk project, not in it.
    pub out: String,
    /// `file` (one module) or `dir` (`index.ts`, `types.ts`, `codecs.ts`,
    /// `runtime.ts`).
    pub layout: ClientLayout,
    /// The `from http` services to include (`Name` or `unit.Name`); every one when
    /// empty.
    pub services: Vec<String>,
}

/// #3508: how `bynk client` lays the client out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClientLayout {
    /// One module: one thing to commit, review and diff.
    #[default]
    File,
    /// A directory of modules, which is package-shaped.
    Dir,
}

/// The `[build.client]` keys.
const CLIENT_KEYS: &[&str] = &["out", "layout", "service"];

/// #3054: one `[profile.<name>]` table. `None` leaves the profile's built-in
/// default (`dev` on, `release` off).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileConfig {
    /// Whether the build carries the function-contract call-site guard.
    pub contracts: Option<bool>,
}

/// Read `bynk.toml`'s `[build]` table, honouring `overlay` the way
/// [`try_read_workers_config_with`] does. No manifest, or no `[build]`, is the
/// empty [`BuildConfig`]; a bad value is [`ProjectPathsError::BadBuild`].
pub fn try_read_build_config_with(
    project_root: &Path,
    overlay: &HashMap<PathBuf, String>,
) -> Result<BuildConfig, ProjectPathsError> {
    let toml_path = project_root.join("bynk.toml");
    let Ok(content) = read_source(&toml_path, overlay) else {
        return Ok(BuildConfig::default());
    };
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| ProjectPathsError::Malformed)?;
    let mut config = match doc.get("build").and_then(|v| v.as_table()) {
        Some(t) => build_config_from(t)?,
        None => BuildConfig::default(),
    };
    if let Some(t) = doc.get("profile").and_then(|v| v.as_table()) {
        config.profiles = profiles_from(t)?;
    }
    Ok(config)
}

/// Read `bynk.toml`'s `[profile]` table alone (#3107), so `bynk test` and
/// `bynk deploy` consult the profiles without reading `[build]`. No manifest,
/// or no `[profile]`, is empty; a bad profile is [`ProjectPathsError::BadProfile`].
pub fn try_read_profiles(
    project_root: &Path,
) -> Result<BTreeMap<String, ProfileConfig>, ProjectPathsError> {
    let Ok(content) = fs::read_to_string(project_root.join("bynk.toml")) else {
        return Ok(BTreeMap::new());
    };
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| ProjectPathsError::Malformed)?;
    match doc.get("profile").and_then(|v| v.as_table()) {
        Some(t) => profiles_from(t),
        None => Ok(BTreeMap::new()),
    }
}

/// The `[profile]` table's typed content: only the names in [`PROFILE_NAMES`],
/// each a table whose only key is a boolean `contracts`.
fn profiles_from(
    table: &toml::Table,
) -> Result<BTreeMap<String, ProfileConfig>, ProjectPathsError> {
    let mut out = BTreeMap::new();
    for (name, value) in table {
        let bad = |reason: String| ProjectPathsError::BadProfile {
            profile: name.clone(),
            reason,
        };
        if !PROFILE_NAMES.contains(&name.as_str()) {
            return Err(ProjectPathsError::UnknownTableKey {
                table: "profile",
                key: name.clone(),
            });
        }
        let Some(entries) = value.as_table() else {
            return Err(bad(format!(
                "must be a table — write it as `[profile.{name}]`"
            )));
        };
        let mut config = ProfileConfig::default();
        for (key, v) in entries {
            if !PROFILE_KEYS.contains(&key.as_str()) {
                return Err(bad(format!(
                    "has no key named `{key}` — its key is `contracts`"
                )));
            }
            let Some(b) = v.as_bool() else {
                return Err(bad("`contracts` must be `true` or `false`".to_string()));
            };
            config.contracts = Some(b);
        }
        out.insert(name.clone(), config);
    }
    Ok(out)
}

/// [`try_read_build_config_with`], reading `bynk.toml` from disk.
pub fn try_read_build_config(project_root: &Path) -> Result<BuildConfig, ProjectPathsError> {
    let toml_path = project_root.join("bynk.toml");
    let overlay = match fs::read_to_string(&toml_path) {
        Ok(text) => HashMap::from([(toml_path, text)]),
        Err(_) => HashMap::new(),
    };
    try_read_build_config_with(project_root, &overlay)
}

/// The `[build]` table's typed content: each value a string, `target`,
/// `platform` and `emit` from their fixed sets, `out` a relative path that
/// stays inside the project. An unknown key is [`check_manifest_str`]'s.
fn build_config_from(table: &toml::Table) -> Result<BuildConfig, ProjectPathsError> {
    let get = |key: &'static str,
               allowed: Option<&[&str]>|
     -> Result<Option<String>, ProjectPathsError> {
        let Some(v) = table.get(key) else {
            return Ok(None);
        };
        let Some(s) = v.as_str() else {
            return Err(ProjectPathsError::BadBuild {
                key,
                reason: "must be a string".to_string(),
            });
        };
        if let Some(allowed) = allowed
            && !allowed.contains(&s)
        {
            let list: Vec<String> = allowed.iter().map(|a| format!("\"{a}\"")).collect();
            return Err(ProjectPathsError::BadBuild {
                key,
                reason: format!("must be one of {}, not \"{s}\"", list.join(", ")),
            });
        }
        Ok(Some(s.to_string()))
    };
    let out = get("out", None)?;
    if let Some(out) = &out {
        let path = Path::new(out);
        let escapes = path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir));
        let empty = path
            .components()
            .all(|c| matches!(c, std::path::Component::CurDir));
        if escapes || empty {
            return Err(ProjectPathsError::BadBuild {
                key: "out",
                reason: format!(
                    "must be a directory inside the project (relative, no `..`, not the root), not \"{out}\""
                ),
            });
        }
    }
    Ok(BuildConfig {
        out,
        client: client_config_from(table.get("client"))?,
        target: get("target", Some(&["bundle", "workers"]))?,
        platform: get("platform", Some(&["cloudflare", "node", "browser"]))?,
        emit: get("emit", Some(&["ts", "js"]))?,
        package_manager: get("package_manager", Some(&["npm", "pnpm", "bun", "yarn"]))?,
        profiles: BTreeMap::new(),
    })
}

/// #3508: the `[build.client]` table's typed content. `out` is required, a
/// relative path that is not the project root; `layout` is `"file"` or `"dir"`;
/// `service` is a list of service names.
fn client_config_from(
    value: Option<&toml::Value>,
) -> Result<Option<ClientConfig>, ProjectPathsError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let bad = |key: &'static str, reason: &str| ProjectPathsError::BadBuild {
        key,
        reason: reason.to_string(),
    };
    let Some(table) = value.as_table() else {
        return Err(bad("client", "must be a table, written `[build.client]`"));
    };
    if let Some(key) = table.keys().find(|k| !CLIENT_KEYS.contains(&k.as_str())) {
        return Err(ProjectPathsError::UnknownTableKey {
            table: "build.client",
            key: key.clone(),
        });
    }
    let Some(out) = table.get("out").and_then(|v| v.as_str()) else {
        return Err(bad(
            "client.out",
            "is required, a path such as \"web/src/lib/api.ts\"",
        ));
    };
    let path = Path::new(out);
    let nothing = path
        .components()
        .all(|c| matches!(c, std::path::Component::CurDir));
    // A root or a drive makes a path absolute (`/abs`, `C:\\abs`), and on Windows `/abs`
    // has no drive, so `is_absolute` alone would let it by.
    let rooted = path.components().any(|c| {
        matches!(
            c,
            std::path::Component::RootDir | std::path::Component::Prefix(_)
        )
    });
    if path.is_absolute() || rooted || nothing {
        return Err(bad(
            "client.out",
            "must be a path relative to the project root, not the root itself",
        ));
    }
    let layout = match table.get("layout").map(|v| v.as_str()) {
        None => ClientLayout::File,
        Some(Some("file")) => ClientLayout::File,
        Some(Some("dir")) => ClientLayout::Dir,
        Some(_) => return Err(bad("client.layout", "must be \"file\" or \"dir\"")),
    };
    let services = match table.get("service") {
        None => Vec::new(),
        Some(toml::Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                let Some(name) = item.as_str() else {
                    return Err(bad("client.service", "must be a list of service names"));
                };
                out.push(name.to_string());
            }
            out
        }
        Some(_) => return Err(bad("client.service", "must be a list of service names")),
    };
    Ok(Some(ClientConfig {
        out: out.to_string(),
        layout,
        services,
    }))
}

/// #2138 (end-to-end testing track §3.8): a deployment `bynk test --against
/// <name>` may run the `system` suites against, from `[test.targets.<name>]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TestTarget {
    /// Each Worker's base URL, keyed by worker-directory name
    /// (`url.shop-orders = "https://…"`).
    pub urls: BTreeMap<String, String>,
    /// The secrets the deployed Workers verify with, by name. Their values
    /// come only from the runner's environment, never from `bynk.toml`.
    pub secrets: Vec<String>,
    /// `production = true` marks a deployment `--against` refuses.
    pub production: bool,
    /// The non-secret values the target was deployed with
    /// (`vars = { PAYMENTS_PROCESSOR = "fake" }`).
    pub vars: BTreeMap<String, String>,
}

/// #2138: read `bynk.toml`'s `[test.targets]`, by name. No manifest, or no
/// `[test]` table, is empty. A malformed entry is
/// [`ProjectPathsError::BadTestTarget`].
pub fn try_read_test_targets(
    project_root: &Path,
) -> Result<BTreeMap<String, TestTarget>, ProjectPathsError> {
    let Ok(content) = fs::read_to_string(project_root.join("bynk.toml")) else {
        return Ok(BTreeMap::new());
    };
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| ProjectPathsError::Malformed)?;
    match doc.get("test").and_then(|v| v.as_table()) {
        Some(t) => test_targets_from(t),
        None => Ok(BTreeMap::new()),
    }
}

/// #3321: what a test's `Postgres` instance is, `[test] postgres` in `bynk.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TestPostgres {
    /// The default: a test never reaches a database, so each operation faults
    /// until the case stubs it.
    #[default]
    Stub,
    /// PGlite, Postgres compiled to WASM, runs the statements for real on a
    /// fresh in-memory database per case.
    Pglite,
}

/// The file a project's Postgres schema is kept in, at the project root. Bynk
/// does not own it (ADR 0799 G): when it is there, `bynk check` checks each
/// literal `Postgres` statement's syntax and placeholder count, and the PGlite
/// double applies it to each case's fresh database.
pub const PG_SCHEMA_FILE: &str = "schema.sql";

/// The `[test]` table's `postgres`: `"stub"` (the default) or `"pglite"`.
fn test_postgres_from(table: &toml::Table) -> Result<TestPostgres, ProjectPathsError> {
    match table.get("postgres") {
        None => Ok(TestPostgres::Stub),
        Some(toml::Value::String(s)) if s == "stub" => Ok(TestPostgres::Stub),
        Some(toml::Value::String(s)) if s == "pglite" => Ok(TestPostgres::Pglite),
        Some(_) => Err(ProjectPathsError::BadTestPostgres {
            reason: "must be `\"stub\"` (the default) or `\"pglite\"`".to_string(),
        }),
    }
}

/// #3321: `[test] postgres` of an already-parsed manifest. A value that is not
/// well formed reads as the default (the manifest check reports it).
pub fn test_postgres_of(doc: &toml::Table) -> TestPostgres {
    doc.get("test")
        .and_then(|v| v.as_table())
        .and_then(|t| test_postgres_from(t).ok())
        .unwrap_or_default()
}

/// #3321: `[test] postgres` of the project at `project_root`; the default when
/// there is no manifest.
pub fn read_test_postgres(project_root: &Path) -> TestPostgres {
    fs::read_to_string(project_root.join("bynk.toml"))
        .ok()
        .and_then(|c| c.parse::<toml::Table>().ok())
        .map(|doc| test_postgres_of(&doc))
        .unwrap_or_default()
}

/// The `[test]` table's `targets`, each checked for shape: `url` a table of
/// strings (at least one), `secrets` a list of strings, `production` a
/// boolean, `vars` a table of strings, and nothing else. A `vars` name may not
/// start with [`crate::env_protocol::DATASET_PREFIX`] (#3513 B): `bynk` writes
/// those for `Analytics.dataset()`.
fn test_targets_from(
    table: &toml::Table,
) -> Result<BTreeMap<String, TestTarget>, ProjectPathsError> {
    let mut out = BTreeMap::new();
    let Some(targets) = table.get("targets") else {
        return Ok(out);
    };
    let Some(targets) = targets.as_table() else {
        return Err(ProjectPathsError::BadTestTarget {
            target: "…".to_string(),
            reason: "must be a table of named targets, like `[test.targets.preview]`".to_string(),
        });
    };
    for (name, entry) in targets {
        let bad = |reason: &str| ProjectPathsError::BadTestTarget {
            target: name.clone(),
            reason: reason.to_string(),
        };
        let Some(entry) = entry.as_table() else {
            return Err(bad("must be a table"));
        };
        let strings =
            |v: &toml::Value, what: &str| -> Result<BTreeMap<String, String>, ProjectPathsError> {
                v.as_table()
                    .ok_or_else(|| bad(&format!("`{what}` must be a table of strings")))?
                    .iter()
                    .map(|(k, v)| {
                        v.as_str()
                            .map(|s| (k.clone(), s.to_string()))
                            .ok_or_else(|| bad(&format!("`{what}.{k}` must be a string")))
                    })
                    .collect()
            };
        let mut target = TestTarget::default();
        for (key, value) in entry {
            match key.as_str() {
                "url" => target.urls = strings(value, "url")?,
                "vars" => {
                    target.vars = strings(value, "vars")?;
                    // #3513 B: `BYNK_DATASET_<BINDING>` is the variable that carries an
                    // `Analytics` dataset's environment-qualified name to its Worker, so a
                    // target may not set one and point `dataset()` at another table.
                    if let Some(reserved) = target
                        .vars
                        .keys()
                        .find(|k| k.starts_with(crate::env_protocol::DATASET_PREFIX))
                    {
                        return Err(bad(&format!(
                            "`vars.{reserved}` is reserved: `{}…` names are set by `bynk` to carry each `Analytics` dataset's name",
                            crate::env_protocol::DATASET_PREFIX
                        )));
                    }
                }
                "secrets" => {
                    target.secrets = value
                        .as_array()
                        .and_then(|a| a.iter().map(|v| v.as_str().map(str::to_string)).collect())
                        .ok_or_else(|| bad("`secrets` must be a list of names"))?;
                }
                "production" => {
                    target.production = value
                        .as_bool()
                        .ok_or_else(|| bad("`production` must be `true` or `false`"))?;
                }
                other => {
                    return Err(bad(&format!(
                        "has no key named `{other}` — its keys are `url`, `secrets`, `vars` and `production`"
                    )));
                }
            }
        }
        if target.urls.is_empty() {
            return Err(bad(
                "names no Worker URL — add `url.<worker> = \"https://…\"`",
            ));
        }
        out.insert(name.clone(), target);
    }
    Ok(out)
}

/// #3069: read `bynk.toml`'s `[test.mutate] exclude`, the path globs and
/// `unit.decl` names `bynk test --mutate` leaves unmutated. No manifest, no
/// `[test]` table or no `mutate` table is empty; anything but a list of strings
/// is an error naming the problem.
pub fn try_read_mutate_exclude(project_root: &Path) -> Result<Vec<String>, String> {
    let Ok(content) = fs::read_to_string(project_root.join("bynk.toml")) else {
        return Ok(Vec::new());
    };
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| "`bynk.toml` is not valid TOML".to_string())?;
    let Some(mutate) = doc
        .get("test")
        .and_then(|v| v.as_table())
        .and_then(|t| t.get("mutate"))
    else {
        return Ok(Vec::new());
    };
    let table = mutate
        .as_table()
        .ok_or_else(|| "`[test.mutate]` must be a table".to_string())?;
    let mut exclude = Vec::new();
    for (key, value) in table {
        match key.as_str() {
            "exclude" => {
                let list = value
                    .as_array()
                    .and_then(|a| a.iter().map(|v| v.as_str().map(str::to_string)).collect())
                    .ok_or_else(|| {
                        "`[test.mutate] exclude` must be a list of strings".to_string()
                    })?;
                exclude = list;
            }
            other => {
                return Err(format!(
                    "`[test.mutate]` has no key named `{other}` — its only key is `exclude`"
                ));
            }
        }
    }
    Ok(exclude)
}

/// #1890: the `bynk.project.duplicate_compatibility_flag` warning for one
/// flag `[workers] compatibility_flags` repeats, against `manifest` (the
/// project's `bynk.toml`). `default` says the repeat is of a flag every
/// Worker already has, rather than of an earlier entry in the list. Built
/// here, with the manifest's other diagnostics, rather than in `bynk-emit`,
/// which only finds the duplicate while merging the list (R3.5 keeps
/// diagnostics out of emission).
pub fn duplicate_compatibility_flag_warning(
    flag: &str,
    default: bool,
    manifest: PathBuf,
) -> crate::AttributedError {
    let message = if default {
        format!(
            "`bynk.toml`'s `[workers] compatibility_flags` lists `{flag}`, which every Bynk Worker already has"
        )
    } else {
        format!("`bynk.toml`'s `[workers] compatibility_flags` lists `{flag}` more than once")
    };
    let mut error = bynk_syntax::CompileError::new(
        "bynk.project.duplicate_compatibility_flag",
        bynk_syntax::span::Span::default(),
        message,
    );
    error
        .notes
        .push("the duplicate is dropped; remove it from `bynk.toml`".to_string());
    crate::AttributedError::new(Some(manifest), error)
}

/// The `[workers]` table's typed content. Only the value shapes are checked
/// here; an unknown key is [`check_manifest_str`]'s to refuse.
fn workers_config_from(table: &toml::Table) -> Result<WorkersConfig, ProjectPathsError> {
    let not_a_list = || ProjectPathsError::NotAStringList {
        table: "workers",
        key: "compatibility_flags",
    };
    let compatibility_flags = match table.get("compatibility_flags") {
        None => Vec::new(),
        Some(toml::Value::Array(items)) => items
            .iter()
            .map(|v| v.as_str().map(str::to_owned).ok_or_else(not_a_list))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(not_a_list()),
    };
    let workers_dev = match table.get("workers_dev") {
        None => None,
        Some(toml::Value::Boolean(b)) => Some(*b),
        Some(_) => {
            return Err(ProjectPathsError::NotABool {
                table: "workers",
                key: "workers_dev",
            });
        }
    };
    let observability = match table.get("observability") {
        None => crate::observability::Observability::default(),
        Some(toml::Value::Table(t)) => crate::observability::from_table(t)
            .map_err(|reason| ProjectPathsError::BadObservability { reason })?
            .over(crate::observability::Observability::default()),
        Some(_) => {
            return Err(ProjectPathsError::BadObservability {
                reason: "must be a table, like `[workers.observability]`".to_string(),
            });
        }
    };
    let tuning = crate::worker_tuning::from_table(table)
        .map_err(|reason| ProjectPathsError::BadWorkers { reason })?
        .over(crate::worker_tuning::WorkerTuning::default());
    Ok(WorkersConfig {
        compatibility_flags,
        workers_dev,
        observability,
        tuning,
    })
}

/// The project's `[unstable]` table (standard-library S3, #1963): the
/// experimental first-party items it opts into using.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnstableConfig {
    /// Item paths (`bynk.cloudflare.R2`, `bynk.cloudflare.Kv.list`), in
    /// manifest order. An entry covers itself and everything under it. Whether
    /// each one names something experimental is the checker's to say, since it
    /// holds the standard library's registry.
    pub allow: Vec<String>,
}

/// Read `bynk.toml`'s `[unstable]` table, honouring `overlay` the way
/// [`try_read_workers_config_with`] does. No manifest, or no `[unstable]`
/// table, is the empty [`UnstableConfig`]; an `allow` that isn't a list of
/// strings is [`ProjectPathsError::NotAStringList`].
pub fn try_read_unstable_config_with(
    project_root: &Path,
    overlay: &HashMap<PathBuf, String>,
) -> Result<UnstableConfig, ProjectPathsError> {
    let toml_path = project_root.join("bynk.toml");
    let Ok(content) = read_source(&toml_path, overlay) else {
        return Ok(UnstableConfig::default());
    };
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| ProjectPathsError::Malformed)?;
    match doc.get("unstable").and_then(|v| v.as_table()) {
        Some(t) => unstable_config_from(t),
        None => Ok(UnstableConfig::default()),
    }
}

/// [`try_read_unstable_config_with`], reading `bynk.toml` from disk.
pub fn try_read_unstable_config(project_root: &Path) -> Result<UnstableConfig, ProjectPathsError> {
    let toml_path = project_root.join("bynk.toml");
    let overlay = match fs::read_to_string(&toml_path) {
        Ok(text) => HashMap::from([(toml_path, text)]),
        Err(_) => HashMap::new(),
    };
    try_read_unstable_config_with(project_root, &overlay)
}

/// The project's `[unstable]` table as both the build and the editor see it
/// (#1963 Decision E): the overlay's `bynk.toml` when it holds one (the LSP puts
/// the open buffer there), otherwise the one on disk (a CLI build's overlay holds
/// only `.bynk` sources). A missing or malformed manifest reads as empty; its
/// shape errors are `check_manifest`'s to report.
pub fn read_unstable_config(
    project_root: &Path,
    overlay: &HashMap<PathBuf, String>,
) -> UnstableConfig {
    let manifest = project_root.join("bynk.toml");
    let read = if overlay.contains_key(&manifest) {
        try_read_unstable_config_with(project_root, overlay)
    } else {
        try_read_unstable_config(project_root)
    };
    read.unwrap_or_default()
}

/// The `[unstable]` table's typed content. Only the value shape is checked
/// here; an unknown key is [`check_manifest_str`]'s to refuse.
fn unstable_config_from(table: &toml::Table) -> Result<UnstableConfig, ProjectPathsError> {
    let not_a_list = || ProjectPathsError::NotAStringList {
        table: "unstable",
        key: "allow",
    };
    let allow = match table.get("allow") {
        None => Vec::new(),
        Some(toml::Value::Array(items)) => items
            .iter()
            .map(|v| v.as_str().map(str::to_owned).ok_or_else(not_a_list))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(not_a_list()),
    };
    Ok(UnstableConfig { allow })
}

/// The project's `[check]` table (#3070): switches for checks that need more
/// than the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckConfig {
    /// Whether each literal `D1` statement is prepared against the schema its
    /// binding's migrations build. Default `true`.
    pub d1_sql: bool,
}

impl Default for CheckConfig {
    fn default() -> Self {
        Self { d1_sql: true }
    }
}

/// The `[check]` table as both the build and the editor see it, read the way
/// [`read_unstable_config`] reads `[unstable]`: the overlay's `bynk.toml` when
/// it holds one, else the one on disk. A missing or malformed manifest, or a
/// non-boolean value, reads as the default.
pub fn read_check_config(project_root: &Path, overlay: &HashMap<PathBuf, String>) -> CheckConfig {
    let manifest = project_root.join("bynk.toml");
    let content = match overlay.get(&manifest) {
        Some(text) => Some(text.clone()),
        None => fs::read_to_string(&manifest).ok(),
    };
    let d1_sql = content
        .and_then(|c| c.parse::<toml::Table>().ok())
        .and_then(|doc| doc.get("check")?.as_table()?.get("d1_sql")?.as_bool())
        .unwrap_or(true);
    CheckConfig { d1_sql }
}

/// The path a unit's name maps to, relative to a source or output root:
/// `a.b` is `a/b`. A dependency's canonical unit name (#2223,
/// [`crate::packages::PackageId::encoded`]) maps under
/// `deps/<org>/<package>/`, so every name-to-path site lays a dependency's
/// units out there without knowing about packages.
pub fn commons_dir_for(name: &str) -> PathBuf {
    let mut p = PathBuf::new();
    let mut parts = name.split('.');
    let first = parts.next().unwrap_or_default();
    match crate::packages::PackageId::decode(first) {
        Some(id) => p.push(id.out_dir()),
        None => p.push(first),
    }
    for part in parts {
        p.push(part);
    }
    p
}

pub fn ts_output_path(source: &Path) -> PathBuf {
    let mut out = source.to_path_buf();
    out.set_extension("ts");
    out
}

/// v0.8: directory name of a Worker for a given context, with dots replaced
/// by dashes (`commerce.payment` → `commerce-payment`).
pub fn worker_dir_name(context: &str) -> String {
    context.replace('.', "-")
}

/// The context a Worker directory built for, the inverse of [`worker_dir_name`]: a context name
/// has no `-` of its own, so the dots it became turn back.
pub fn context_of_worker_dir(dir: &str) -> String {
    dir.replace('-', ".")
}

/// v0.8: project-relative synthetic source path of the workers-mode
/// handlers file for a given context. Used so the emitter's relative-import
/// machinery resolves correctly against the workers layout.
pub fn worker_handlers_source_path(context: &str) -> PathBuf {
    PathBuf::from(format!(
        "workers/{}/handlers.bynk",
        worker_dir_name(context)
    ))
}

/// v0.8: project-relative output path of the workers-mode handlers file.
pub fn worker_handlers_output_path(context: &str) -> PathBuf {
    PathBuf::from(format!("workers/{}/handlers.ts", worker_dir_name(context)))
}

/// #1820: project-relative synthetic source path of one file's module in a
/// context split across files, on Workers. Each file is its own module under
/// `workers/<dir>/handlers/`, and `handlers.ts` re-exports them all, so the
/// Worker's entry point and composition root, and every consumer, still
/// import the context from `handlers.ts`. A file keeps its stem
/// (`shop/orders/place.bynk` → `handlers/place.bynk`). Distinct files map to
/// distinct modules because every file of a split unit sits directly in its
/// `<name>/` directory: a `<name>.bynk` beside it is rejected
/// (`bynk.project.file_and_directory`), as is a file in any other directory
/// (`bynk.project.inconsistent_commons_name`). The emitted module is
/// [`ts_output_path`] of this path.
pub fn worker_file_source_path(context: &str, source: &Path) -> PathBuf {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    PathBuf::from(format!(
        "workers/{}/handlers/{stem}.bynk",
        worker_dir_name(context)
    ))
}

/// The src-stripped stem components of a path (`learner/uln.bynk` → `["learner",
/// "uln"]`), dropping the extension and any non-`Normal` components.
fn stem_parts(rel_path: &Path) -> Vec<String> {
    rel_path
        .with_extension("")
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_string()),
            _ => None,
        })
        .collect()
}

/// v0.9.1: shared between source-unit and test-unit path validation. The
/// caller decides which root to strip from the file path before calling.
///
/// A file belongs to `qualified_name` when it is either the single file
/// `<name>.bynk` (`single_file_match`: stem parts == name parts) or one file of
/// the directory layout `<name>/*.bynk` (`multi_file_match`: parent-dir parts ==
/// name parts). These two branches are the single source of truth the v0.132
/// barrel trigger reads via [`is_multi_file_layout`].
pub fn unit_path_matches(rel_path: &Path, qualified_name: &str) -> bool {
    // #2223: a dependency unit's canonical name maps under `deps/…`, the
    // path its file is given once its package is known.
    let dir = commons_dir_for(qualified_name);
    let owned: Vec<String> = dir
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let name_parts: Vec<&str> = owned.iter().map(String::as_str).collect();
    let stem_parts = stem_parts(rel_path);
    let single_file_match = stem_parts.len() == name_parts.len()
        && stem_parts
            .iter()
            .zip(name_parts.iter())
            .all(|(a, b)| a == b);
    single_file_match || is_multi_file_parts(&stem_parts, &name_parts)
}

/// True when `stem_parts` is one file of the `<name>/*.bynk` directory layout —
/// the file's parent-directory parts equal the name parts.
fn is_multi_file_parts(stem_parts: &[String], name_parts: &[&str]) -> bool {
    if stem_parts.is_empty() {
        return false;
    }
    let parent_parts = &stem_parts[..stem_parts.len() - 1];
    parent_parts.len() == name_parts.len()
        && parent_parts
            .iter()
            .zip(name_parts.iter())
            .all(|(a, b)| a == b)
}

/// v0.132: does `rel_path` (src-stripped) place `qualified_name` under a
/// directory of that name — the `multi_file_match` branch of
/// [`unit_path_matches`]?
///
/// This is the layout where production emits `out/<name>/*.ts` per file and no
/// aggregate `out/<name>.ts`, so the test path's `import * as ns from
/// "./<name>.js"` dangles and needs an aggregating barrel. A single-file commons
/// (`<name>.bynk`) already owns `out/<name>.ts` and returns false, so a barrel
/// keyed on this predicate can never collide with it.
pub fn is_multi_file_layout(rel_path: &Path, qualified_name: &str) -> bool {
    let name_parts: Vec<&str> = qualified_name.split('.').collect();
    is_multi_file_parts(&stem_parts(rel_path), &name_parts)
}

/// #302: the qualified name a file moved from `old_rel` to `new_rel` should now
/// declare, preserving whichever [`unit_path_matches`] arrangement `old_rel`
/// used to satisfy against `old_name` — the dotted stem for a single-file
/// unit, or the dotted parent-directory for one file of a multi-file unit.
/// Returns `None` if `old_rel`/`old_name` don't actually satisfy either
/// arrangement (a pre-existing inconsistency the caller should not guess at).
///
/// `old_name` is matched as a **suffix** of `old_rel`'s stem/parent, not the
/// whole thing: the LSP's caller passes project-relative paths, which (unlike
/// the `source_path` `unit_path_matches` itself is checked against) still
/// carry a leading `include`-root segment (e.g. `src/`) that the qualified
/// name never mentions. Whatever prefix length that suffix match implies for
/// `old_rel` is applied unchanged to `new_rel` — correct as long as the file
/// stays under the same `include` root, which a rename/move normally does.
pub fn renamed_unit_name(old_rel: &Path, old_name: &str, new_rel: &Path) -> Option<String> {
    let name_parts: Vec<&str> = old_name.split('.').collect();
    let old_stem = stem_parts(old_rel);
    let new_stem = stem_parts(new_rel);

    let suffix_matches = |haystack: &[String]| {
        haystack.len() >= name_parts.len() && {
            let prefix_len = haystack.len() - name_parts.len();
            haystack[prefix_len..]
                .iter()
                .zip(name_parts.iter())
                .all(|(a, b)| a == b)
        }
    };

    if suffix_matches(&old_stem) {
        let prefix_len = old_stem.len() - name_parts.len();
        return (new_stem.len() >= prefix_len).then(|| new_stem[prefix_len..].join("."));
    }
    if !old_stem.is_empty() {
        let old_parent = &old_stem[..old_stem.len() - 1];
        if suffix_matches(old_parent) {
            let prefix_len = old_parent.len() - name_parts.len();
            if new_stem.is_empty() {
                return None;
            }
            let new_parent = &new_stem[..new_stem.len() - 1];
            return (new_parent.len() >= prefix_len).then(|| new_parent[prefix_len..].join("."));
        }
    }
    None
}

/// The leading `include`-root components of a project-relative path (`src` for
/// `src/ops/admin.bynk` declaring `ops.admin`), found the way [`renamed_unit_name`]
/// finds them: `name` as a suffix of the path's stem (single file) or of its parent
/// directory (one file of a multi-file unit). `None` when the path fits neither.
pub fn include_prefix_of_unit(rel_path: &Path, name: &str) -> Option<PathBuf> {
    let name_parts: Vec<&str> = name.split('.').collect();
    let stem = stem_parts(rel_path);
    let ends_with_name = |parts: &[String]| {
        parts.len() >= name_parts.len()
            && parts[parts.len() - name_parts.len()..]
                .iter()
                .zip(name_parts.iter())
                .all(|(a, b)| a == b)
    };
    let prefix_len = if ends_with_name(&stem) {
        stem.len() - name_parts.len()
    } else if !stem.is_empty() && ends_with_name(&stem[..stem.len() - 1]) {
        stem.len() - 1 - name_parts.len()
    } else {
        return None;
    };
    Some(stem[..prefix_len].iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn include_prefix_of_unit_finds_the_include_root() {
        let p = |s: &str, n: &str| include_prefix_of_unit(Path::new(s), n);
        assert_eq!(p("src/ops/admin.bynk", "ops.admin"), Some("src".into()));
        assert_eq!(p("src/ops/admin/a.bynk", "ops.admin"), Some("src".into()));
        assert_eq!(p("ops/admin.bynk", "ops.admin"), Some(PathBuf::new()));
        assert_eq!(p("src/other.bynk", "ops.admin"), None);
    }

    // -- is_unpinned_range ----------------------------------------------------
    #[test]
    fn is_unpinned_range_true_for_wildcards_and_digitless() {
        assert!(is_unpinned_range(""));
        assert!(is_unpinned_range("*"));
        assert!(is_unpinned_range("x"));
        assert!(is_unpinned_range("X"));
        assert!(is_unpinned_range("latest"));
        assert!(is_unpinned_range("LATEST"));
        assert!(is_unpinned_range("  *  ")); // trimmed before the checks
        assert!(is_unpinned_range("workspace:*")); // no ascii digit
        assert!(is_unpinned_range("beta"));
    }

    #[test]
    fn is_unpinned_range_false_when_a_digit_is_present() {
        assert!(!is_unpinned_range("1.0.0"));
        assert!(!is_unpinned_range("^1.2"));
        assert!(!is_unpinned_range("~0.1"));
        assert!(!is_unpinned_range(">=2"));
        assert!(!is_unpinned_range("18"));
    }

    // -- read_project_paths_with (#57, in-memory test seam) -------------------
    #[test]
    fn read_project_paths_with_honours_a_virtual_bynk_toml() {
        let root = PathBuf::from("/nonexistent-bynk-test-root-57");
        let mut overlay = HashMap::new();
        overlay.insert(
            root.join("bynk.toml"),
            "[paths]\ninclude = [\"app\"]\nexclude = [\"vendor\"]\n".to_string(),
        );
        let paths = read_project_paths_with(&root, &overlay);
        assert_eq!(paths.include, vec![PathBuf::from("app")]);
        assert_eq!(paths.exclude, vec![PathBuf::from("vendor")]);
    }

    #[test]
    fn read_project_paths_with_falls_back_to_conventional_with_no_overlay_entry() {
        // No overlay entry and no real file at this (nonexistent) root — same
        // fallback a missing on-disk `bynk.toml` gives.
        let root = PathBuf::from("/nonexistent-bynk-test-root-57-empty");
        let paths = read_project_paths_with(&root, &HashMap::new());
        let conventional = ProjectPaths::conventional(&root);
        assert_eq!(paths.include, conventional.include);
        assert_eq!(paths.exclude, conventional.exclude);
    }

    /// R3.9 (#1113): three or more `[paths] include` entries all round-trip —
    /// `try_read_project_paths_with` no longer caps the list at two.
    #[test]
    fn read_project_paths_with_honours_three_or_more_include_entries() {
        let root = PathBuf::from("/nonexistent-bynk-test-root-1113-many-includes");
        let mut overlay = HashMap::new();
        overlay.insert(
            root.join("bynk.toml"),
            "[paths]\ninclude = [\"src\", \"tests\", \"examples\"]\n".to_string(),
        );
        let paths = try_read_project_paths_with(&root, &overlay).expect("must parse");
        assert_eq!(
            paths.include,
            vec![
                PathBuf::from("src"),
                PathBuf::from("tests"),
                PathBuf::from("examples"),
            ]
        );
    }

    // -- render_package_json --------------------------------------------------
    #[test]
    fn render_package_json_declares_es_modules() {
        // #2148: with no dependencies the file is just the module-format marker.
        let bare = render_package_json(&std::collections::BTreeMap::new());
        assert_eq!(bare, "{\n  \"type\": \"module\"\n}\n");
        let mut deps = std::collections::BTreeMap::new();
        deps.insert("jose".to_string(), "^5.0.0".to_string());
        let with_deps = render_package_json(&deps);
        assert_eq!(
            with_deps,
            "{\n  \"type\": \"module\",\n  \"dependencies\": {\n    \"jose\": \"^5.0.0\"\n  }\n}\n"
        );
    }

    #[test]
    fn render_package_json_renders_sorted_dependencies() {
        let mut deps = std::collections::BTreeMap::new();
        deps.insert("zod".to_string(), "^3.22.4".to_string());
        deps.insert("hono".to_string(), "^4.0.0".to_string());
        let out = render_package_json(&deps);
        // BTreeMap ordering keeps the file byte-stable across builds.
        assert!(
            out.find("\"hono\"").unwrap() < out.find("\"zod\"").unwrap(),
            "dependencies render in sorted order:\n{out}"
        );
        assert!(out.contains("\"hono\": \"^4.0.0\""), "{out}");
    }

    /// A package name and version range reach here from adapter declarations in
    /// Bynk source, so they are arbitrary text. This module used to escape only
    /// `"` and `\`, which let a control character through as a literal — and a
    /// literal control character inside a JSON string is a parse error, so the
    /// emitted `package.json` was invalid rather than merely odd.
    #[test]
    fn render_package_json_escapes_the_control_range() {
        let mut deps = std::collections::BTreeMap::new();
        deps.insert("pkg\nname".to_string(), "^1.0\u{1}0".to_string());
        let out = render_package_json(&deps);
        assert!(out.contains("\"pkg\\nname\""), "{out}");
        assert!(out.contains("\"^1.0\\u00010\""), "{out}");
        // No raw control character survives into the rendered document (the
        // pretty-printer's own newlines are all that remain).
        assert!(
            !out.lines().any(|l| l.chars().any(|c| (c as u32) < 0x20)),
            "a raw control character reached the output:\n{out:?}"
        );
    }

    #[test]
    fn render_package_json_escapes_structural_characters() {
        let mut deps = std::collections::BTreeMap::new();
        deps.insert("a\"b".to_string(), "c\\d".to_string());
        let out = render_package_json(&deps);
        assert!(out.contains(r#""a\"b": "c\\d""#), "{out}");
    }

    // -- normalize_rel --------------------------------------------------------
    #[test]
    fn normalize_rel_resolves_dot_and_parent() {
        assert_eq!(
            normalize_rel(Path::new("./tokens.binding.ts")),
            PathBuf::from("tokens.binding.ts")
        );
        assert_eq!(normalize_rel(Path::new("a/./b")), PathBuf::from("a/b"));
        assert_eq!(normalize_rel(Path::new("a/../b")), PathBuf::from("b"));
        assert_eq!(normalize_rel(Path::new("a/b/../../c")), PathBuf::from("c"));
        assert_eq!(normalize_rel(Path::new("a/b")), PathBuf::from("a/b"));
    }

    #[test]
    fn normalize_rel_drops_root_and_pops_through_empty() {
        // RootDir / Prefix components are dropped.
        assert_eq!(normalize_rel(Path::new("/a/b")), PathBuf::from("a/b"));
        // A leading `..` pops an empty stack (a no-op), so it vanishes.
        assert_eq!(normalize_rel(Path::new("../a")), PathBuf::from("a"));
    }

    // -- commons_dir_for / ts_output_path -------------------------------------
    #[test]
    fn commons_dir_for_splits_dotted_name_into_dirs() {
        assert_eq!(commons_dir_for("a.b.c"), PathBuf::from("a/b/c"));
        assert_eq!(commons_dir_for("foo"), PathBuf::from("foo"));
    }

    #[test]
    fn ts_output_path_sets_ts_extension() {
        assert_eq!(
            ts_output_path(Path::new("foo.bynk")),
            PathBuf::from("foo.ts")
        );
        assert_eq!(
            ts_output_path(Path::new("a/b.bynk")),
            PathBuf::from("a/b.ts")
        );
        assert_eq!(ts_output_path(Path::new("foo")), PathBuf::from("foo.ts"));
    }

    // -- worker path helpers --------------------------------------------------
    #[test]
    fn worker_paths_dasherise_and_root_under_workers() {
        assert_eq!(worker_dir_name("commerce.payment"), "commerce-payment");
        assert_eq!(worker_dir_name("plain"), "plain");
        assert_eq!(
            worker_handlers_source_path("commerce.payment"),
            PathBuf::from("workers/commerce-payment/handlers.bynk")
        );
        assert_eq!(
            worker_handlers_output_path("commerce.payment"),
            PathBuf::from("workers/commerce-payment/handlers.ts")
        );
    }

    #[test]
    fn a_split_context_file_has_its_own_module_under_handlers() {
        assert_eq!(
            worker_file_source_path("shop.orders", Path::new("shop/orders/place.bynk")),
            PathBuf::from("workers/shop-orders/handlers/place.bynk")
        );
    }

    // -- unit_path_matches ----------------------------------------------------
    #[test]
    fn unit_path_matches_single_file_layout() {
        assert!(unit_path_matches(Path::new("a/b/c.bynk"), "a.b.c"));
        assert!(unit_path_matches(Path::new("foo.bynk"), "foo"));
    }

    #[test]
    fn unit_path_matches_multi_file_layout() {
        // `a/b/c/<any>.bynk` declaring `a.b.c` (the directory is the unit).
        assert!(unit_path_matches(Path::new("a/b/c/handlers.bynk"), "a.b.c"));
        assert!(unit_path_matches(Path::new("a/b/c/anything.bynk"), "a.b.c"));
    }

    #[test]
    fn unit_path_matches_rejects_misalignment() {
        assert!(!unit_path_matches(Path::new("a/b.bynk"), "a.b.c"));
        assert!(!unit_path_matches(Path::new("x/y/z.bynk"), "a.b.c"));
    }

    // -- is_multi_file_layout (v0.132 barrel trigger) -------------------------
    #[test]
    fn is_multi_file_layout_true_only_for_directory_layout() {
        // Directory layout: `<name>/*.bynk` — the branch with no `out/<name>.ts`.
        assert!(is_multi_file_layout(Path::new("thing/a.bynk"), "thing"));
        assert!(is_multi_file_layout(Path::new("thing/b.bynk"), "thing"));
        // Dotted commons split across `src/a/b/*.bynk`.
        assert!(is_multi_file_layout(Path::new("a/b/one.bynk"), "a.b"));
    }

    #[test]
    fn is_multi_file_layout_false_for_single_file_and_misalignment() {
        // Single file `<name>.bynk` already owns `out/<name>.ts` — no barrel.
        assert!(!is_multi_file_layout(Path::new("thing.bynk"), "thing"));
        // Dotted single file `a/b.bynk` for `a.b` — the file *is* `out/a/b.ts`.
        assert!(!is_multi_file_layout(Path::new("a/b.bynk"), "a.b"));
        // Wrong directory — not this unit's file.
        assert!(!is_multi_file_layout(Path::new("other/a.bynk"), "thing"));
    }

    // -- renamed_unit_name (#302) ----------------------------------------------
    #[test]
    fn renamed_unit_name_single_file() {
        assert_eq!(
            renamed_unit_name(
                Path::new("a/b/c.bynk"),
                "a.b.c",
                Path::new("a/b/renamed.bynk")
            ),
            Some("a.b.renamed".to_string())
        );
        assert_eq!(
            renamed_unit_name(Path::new("foo.bynk"), "foo", Path::new("bar.bynk")),
            Some("bar".to_string())
        );
    }

    #[test]
    fn renamed_unit_name_multi_file_member_rename_is_a_no_op() {
        // Renaming one member file within the same directory doesn't change
        // the unit's name — the qualified name is the directory, not the
        // filename.
        assert_eq!(
            renamed_unit_name(
                Path::new("a/b/c/old.bynk"),
                "a.b.c",
                Path::new("a/b/c/new.bynk")
            ),
            Some("a.b.c".to_string())
        );
    }

    #[test]
    fn renamed_unit_name_multi_file_directory_move() {
        assert_eq!(
            renamed_unit_name(
                Path::new("a/b/c/handlers.bynk"),
                "a.b.c",
                Path::new("a/b/renamed/handlers.bynk")
            ),
            Some("a.b.renamed".to_string())
        );
    }

    #[test]
    fn renamed_unit_name_none_on_preexisting_misalignment() {
        assert_eq!(
            renamed_unit_name(Path::new("x/y/z.bynk"), "a.b.c", Path::new("x/y/w.bynk")),
            None
        );
    }

    #[test]
    fn renamed_unit_name_tolerates_a_shared_include_root_prefix() {
        // The LSP passes project-relative paths (ADR 0198), which still carry
        // a split project's `src`/`tests` root segment — `unit_path_matches`
        // itself is only ever checked against the root-stripped `source_path`.
        // `old_name` must match as a *suffix*, and the same leading-segment
        // count is preserved onto `new_rel`.
        assert_eq!(
            renamed_unit_name(
                Path::new("src/billing/charge.bynk"),
                "billing.charge",
                Path::new("src/billing/pay.bynk")
            ),
            Some("billing.pay".to_string())
        );
        // Multi-file arrangement under the same prefix.
        assert_eq!(
            renamed_unit_name(
                Path::new("src/a/b/c/handlers.bynk"),
                "a.b.c",
                Path::new("src/a/b/renamed/handlers.bynk")
            ),
            Some("a.b.renamed".to_string())
        );
    }
}

#[cfg(test)]
mod manifest_tests {
    use super::*;

    fn err(manifest: &str) -> String {
        check_manifest_str(manifest)
            .expect_err("the manifest is refused")
            .to_string()
    }

    /// #1665: every table the docs describe, with every key, is accepted.
    #[test]
    fn the_documented_tables_are_accepted() {
        check_manifest_str(
            "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\nexclude = []\n\n\
             [fmt]\nindent = \"tab\"\nmax_line_width = 100\n\n[lsp]\ndiagnostics_mode = \"live\"\n\
             diagnostics_debounce_ms = 300\n\n[workers]\ncompatibility_flags = [\"nodejs_compat\"]\n",
        )
        .expect("accepted");
        check_manifest_str("").expect("an empty manifest is accepted");
    }

    /// #3508: `[build.client]` is read, its defaults are the file layout and every
    /// service, and the path may leave the project.
    #[test]
    fn the_build_client_table_is_read() {
        let read = |client: &str| {
            let manifest = format!(
                "[project]\nname = \"p\"\n\n[build]\nout = \"out\"\n\n[build.client]\n{client}"
            );
            check_manifest_str(&manifest)?;
            let overlay = HashMap::from([(PathBuf::from("/p/bynk.toml"), manifest)]);
            try_read_build_config_with(Path::new("/p"), &overlay).map(|c| c.client)
        };
        assert_eq!(
            read("out = \"web/api.ts\"").unwrap(),
            Some(ClientConfig {
                out: "web/api.ts".to_string(),
                layout: ClientLayout::File,
                services: Vec::new(),
            })
        );
        assert_eq!(
            read("out = \"../web/api\"\nlayout = \"dir\"\nservice = [\"a\", \"u.B\"]").unwrap(),
            Some(ClientConfig {
                out: "../web/api".to_string(),
                layout: ClientLayout::Dir,
                services: vec!["a".to_string(), "u.B".to_string()],
            })
        );
        for (table, needle) in [
            ("layout = \"dir\"", "client.out"),
            ("out = \"\"", "client.out"),
            ("out = \".\"", "client.out"),
            ("out = \"a.ts\"\nlayout = \"zip\"", "client.layout"),
            ("out = \"a.ts\"\nservice = [1]", "client.service"),
            ("out = \"a.ts\"\nbogus = 1", "bogus"),
        ] {
            let e = read(table).expect_err(table).to_string();
            assert!(e.contains(needle), "{table}: {e}");
        }
        // No table, no client.
        let overlay = HashMap::from([(
            PathBuf::from("/p/bynk.toml"),
            "[build]\nout = \"out\"\n".to_string(),
        )]);
        assert_eq!(
            try_read_build_config_with(Path::new("/p"), &overlay)
                .unwrap()
                .client,
            None
        );
    }

    #[test]
    fn the_deploy_and_dev_tables_take_hyperdrive_entries_only() {
        check_manifest_str(
            "[deploy.hyperdrive.Main]\nconnection_env = \"MAIN_DATABASE_URL\"\n\n\
             [dev.hyperdrive.Main]\nconnection_env = \"LOCAL_URL\"\n",
        )
        .expect("accepted");
        assert!(err("[deploy]\ngroups = []\n").contains("`groups`"));
        assert!(err("[dev]\nport = 1\n").contains("`port`"));
        assert!(
            err("[deploy.hyperdrive.Main]\nconnection_env = \"postgres://u:p@h/d\"\n")
                .contains("not the string itself")
        );
    }

    #[test]
    fn a_typod_table_suggests_the_nearest() {
        assert!(err("[pahts]\n").contains("did you mean `[paths]`?"));
        assert!(err("[fnt]\n").contains("did you mean `[fmt]`?"));
        assert!(err("[zzzzzz]\n").contains("the tables are"));
    }

    #[test]
    fn an_unknown_key_in_project_or_lsp_suggests_the_nearest() {
        assert!(err("[project]\nnmae = \"p\"\n").contains("did you mean `name`?"));
        assert!(
            err("[lsp]\ndiagnostics_mod = \"live\"\n").contains("did you mean `diagnostics_mode`?")
        );
        assert!(
            err("[project]\nlicense = \"MIT\"\n")
                .contains("its keys are `name`, `version`, `edition`")
        );
    }

    #[test]
    fn a_paths_key_keeps_its_own_error() {
        assert!(matches!(
            check_manifest_str("[paths]\nout = \"out\"\n"),
            Err(ProjectPathsError::UnknownKey(k)) if k == "out"
        ));
    }

    #[test]
    fn a_top_level_key_points_at_its_table() {
        assert!(err("name = \"p\"\n").contains("did you mean it under `[project]`?"));
    }

    /// #1770 review: a known table's name holding a plain value is refused,
    /// not read as an absent table.
    #[test]
    fn a_table_name_with_a_plain_value_must_be_a_table() {
        assert!(err("paths = \"src\"\n").contains("must be a table — write it as `[paths]`"));
        assert!(err("lsp = 3\n").contains("`[lsp]`"));
        assert!(err("fmt = true\n").contains("`[fmt]`"));
        // An inline table is a table.
        check_manifest_str("paths = { include = [\"src\"] }\n").expect("accepted");
    }

    /// #1770 review: a table written as an array of tables, or as a plain
    /// array, is refused, not read as an absent table.
    #[test]
    fn a_table_in_another_shape_is_refused() {
        assert!(err("[[deploy]]\nname = \"acme\"\n").contains("`deploy`"));
        assert!(err("deploy = [\"acme\"]\n").contains("`deploy`"));
    }

    /// #2207: a map table written in another shape is told to be a table.
    #[test]
    fn a_map_table_in_another_shape_must_be_a_table() {
        assert_eq!(
            err("[[dependencies]]\nname = \"acme\"\n"),
            "`dependencies` in `bynk.toml` must be a table — write it as `[dependencies]`"
        );
        assert_eq!(
            err("registries = [\"acme\"]\n"),
            "`registries` in `bynk.toml` must be a table — write it as `[registries]`"
        );
        assert_eq!(
            err("[dependencis]\n"),
            "`bynk.toml` has no table named `[dependencis]` — did you mean `[dependencies]`?"
        );
    }

    /// `[fmt]` keys are `bynk-fmt`'s to check, not this one's.
    #[test]
    fn fmt_keys_are_left_to_the_formatter() {
        check_manifest_str("[fmt]\nanything = 1\n").expect("not this check's concern");
    }

    /// #1890: `[workers] compatibility_flags` must be a list of strings; the
    /// names themselves pass through.
    #[test]
    fn workers_compatibility_flags_must_be_a_list_of_strings() {
        let msg = "`[workers]` `compatibility_flags` must be a list of strings";
        assert!(err("[workers]\ncompatibility_flags = \"nodejs_compat\"\n").contains(msg));
        assert!(err("[workers]\ncompatibility_flags = [\"a\", 1]\n").contains(msg));
        assert!(err("[workers]\ncompatibility_flags = [[\"a\"]]\n").contains(msg));
        assert!(
            err("[workers]\ncompatibility_flag = []\n")
                .contains("did you mean `compatibility_flags`?")
        );
        check_manifest_str("[workers]\ncompatibility_flags = [\"no_such_flag_yet\"]\n")
            .expect("flag names are not validated");
        check_manifest_str("[workers]\n").expect("an empty `[workers]` is accepted");
    }

    /// #1963: `[unstable] allow` must be a list of strings; whether each names
    /// something experimental is the checker's to say.
    #[test]
    fn unstable_allow_must_be_a_list_of_strings() {
        let msg = "`[unstable]` `allow` must be a list of strings";
        assert!(err("[unstable]\nallow = \"bynk.cloudflare.R2\"\n").contains(msg));
        assert!(err("[unstable]\nallow = [\"a\", 1]\n").contains(msg));
        assert!(err("[unstable]\nallows = []\n").contains("did you mean `allow`?"));
        check_manifest_str("[unstable]\nallow = [\"bynk.anything\"]\n")
            .expect("item paths are the checker's to validate");
        check_manifest_str("[unstable]\n").expect("an empty `[unstable]` is accepted");
    }

    #[test]
    fn unstable_config_reads_the_entries_in_order() {
        let root = PathBuf::from("/nonexistent-bynk-test-root-1963");
        let read = |manifest: &str| {
            let overlay = HashMap::from([(root.join("bynk.toml"), manifest.to_string())]);
            try_read_unstable_config_with(&root, &overlay)
        };
        assert_eq!(
            read("[unstable]\nallow = [\"b.x\", \"a.y\"]\n")
                .unwrap()
                .allow,
            vec!["b.x", "a.y"]
        );
        assert_eq!(
            read("[project]\nname = \"p\"\n").unwrap(),
            UnstableConfig::default()
        );
        assert!(matches!(
            read("[unstable]\nallow = 3\n"),
            Err(ProjectPathsError::NotAStringList {
                table: "unstable",
                key: "allow"
            })
        ));
    }

    #[test]
    fn workers_config_reads_the_flags_in_order() {
        let root = PathBuf::from("/nonexistent-bynk-test-root-1890");
        let read = |manifest: &str| {
            let overlay = HashMap::from([(root.join("bynk.toml"), manifest.to_string())]);
            try_read_workers_config_with(&root, &overlay)
        };
        assert_eq!(
            read("[workers]\ncompatibility_flags = [\"b\", \"a\", \"b\"]\n")
                .unwrap()
                .compatibility_flags,
            vec!["b", "a", "b"],
            "order and duplicates are kept; deduplication is the emitter's"
        );
        assert_eq!(
            read("[project]\nname = \"p\"\n").unwrap(),
            WorkersConfig::default()
        );
        assert_eq!(
            try_read_workers_config_with(&root, &HashMap::new()).unwrap(),
            WorkersConfig::default(),
            "no manifest at all"
        );
        assert!(matches!(
            read("[workers]\ncompatibility_flags = [true]\n"),
            Err(ProjectPathsError::NotAStringList { .. })
        ));
        assert!(matches!(
            read("[workers\n"),
            Err(ProjectPathsError::Malformed)
        ));
    }

    #[test]
    fn a_malformed_manifest_is_malformed() {
        assert!(matches!(
            check_manifest_str("[project\n"),
            Err(ProjectPathsError::Malformed)
        ));
    }

    /// #2096: the shapes `bynk.toml`'s JSON Schema accepts for the hand-read
    /// tables are the shapes their readers accept, and the shapes it flags for
    /// `compatibility_flags`/`allow` are refused. The schema is written apart
    /// from these readers (`manifest_schema`), so this pins the two together.
    #[test]
    fn the_readers_accept_the_shapes_the_manifest_schema_offers() {
        let root = PathBuf::from("/nonexistent-bynk-test-root-2096");
        let overlay =
            |manifest: &str| HashMap::from([(root.join("bynk.toml"), manifest.to_string())]);

        // `[paths] include`: a bare string and a list both read as the one root.
        for manifest in [
            "[paths]\ninclude = \"src\"\n",
            "[paths]\ninclude = [\"src\"]\n",
        ] {
            check_manifest_str(manifest).expect("the manifest check accepts it");
            let paths = try_read_project_paths_with(&root, &overlay(manifest))
                .unwrap_or_else(|e| panic!("{manifest:?}: {e}"));
            assert_eq!(paths.include, vec![PathBuf::from("src")], "{manifest:?}");
        }

        // `[workers] compatibility_flags` and `[unstable] allow`: lists of strings.
        let manifest = "[workers]\ncompatibility_flags = [\"x\"]\n";
        check_manifest_str(manifest).expect("the manifest check accepts it");
        assert_eq!(
            try_read_workers_config_with(&root, &overlay(manifest))
                .unwrap()
                .compatibility_flags,
            vec!["x"]
        );
        let manifest = "[unstable]\nallow = [\"x\"]\n";
        check_manifest_str(manifest).expect("the manifest check accepts it");
        assert_eq!(
            try_read_unstable_config_with(&root, &overlay(manifest))
                .unwrap()
                .allow,
            vec!["x"]
        );

        // A bare string is a list only for `[paths]`: the schema flags it for
        // these two, and so do the readers.
        let manifest = "[workers]\ncompatibility_flags = \"x\"\n";
        assert!(matches!(
            try_read_workers_config_with(&root, &overlay(manifest)),
            Err(ProjectPathsError::NotAStringList { .. })
        ));
        assert!(check_manifest_str(manifest).is_err());
        let manifest = "[unstable]\nallow = \"x\"\n";
        assert!(matches!(
            try_read_unstable_config_with(&root, &overlay(manifest)),
            Err(ProjectPathsError::NotAStringList { .. })
        ));
        assert!(check_manifest_str(manifest).is_err());

        // #2138: `[test.targets.<name>]`.
        let manifest = "[test.targets.preview]\nurl.shop-orders = \"https://x\"\nsecrets = [\"S\"]\nvars = { P = \"fake\" }\nproduction = false\n";
        check_manifest_str(manifest).expect("a well-formed target is accepted");
        let targets = test_targets_from(
            manifest.parse::<toml::Table>().unwrap()["test"]
                .as_table()
                .unwrap(),
        )
        .unwrap();
        let preview = &targets["preview"];
        assert_eq!(preview.urls["shop-orders"], "https://x");
        assert_eq!(preview.secrets, ["S"]);
        assert_eq!(preview.vars["P"], "fake");
        assert!(!preview.production);
        for (manifest, needle) in [
            ("[test.targets.p]\nsecrets = []\n", "names no Worker URL"),
            (
                "[test.targets.p]\nurl.a = \"x\"\nsecret = \"S\"\n",
                "no key named `secret`",
            ),
            (
                "[test.targets.p]\nurl.a = \"x\"\nproduction = \"yes\"\n",
                "`production` must be",
            ),
            ("[test.targets.p]\nurl.a = 1\n", "`url.a` must be a string"),
            (
                "[test.targets.p]\nurl.a = \"x\"\nvars = { BYNK_DATASET_ANALYTICS_SIGNUPS = \"x\" }\n",
                "`vars.BYNK_DATASET_ANALYTICS_SIGNUPS` is reserved",
            ),
            ("[test]\ntarget = 1\n", "no key named `target`"),
        ] {
            let err = check_manifest_str(manifest)
                .expect_err(manifest)
                .to_string();
            assert!(err.contains(needle), "{manifest:?}: {err}");
        }
    }
}
