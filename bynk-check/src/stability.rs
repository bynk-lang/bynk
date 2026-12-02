//! Experimental standard-library items and the project's opt-in to them
//! (standard-library S3, #1963; track D2).
//!
//! A first-party item (a unit, an exported item, or a capability operation, by
//! dotted path) is stable or experimental. Using an experimental one needs an
//! entry covering it under `bynk.toml`'s `[unstable] allow`. One
//! [`StabilityPolicy`] per project carries that list and the experimental items,
//! and both the build and the editor build it the same way
//! ([`StabilityPolicy::for_project`]), so they never disagree about a file.

use crate::firstparty;
use bynk_syntax::CompileError;
use bynk_syntax::span::Span;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The manifest the `[unstable]` diagnostics are attributed to.
pub const MANIFEST: &str = "bynk.toml";
/// The diagnostic for using an experimental item without opting in.
pub const EXPERIMENTAL: &str = "bynk.stability.experimental";
/// The warning for an `[unstable] allow` entry that reaches nothing experimental.
pub const NOT_EXPERIMENTAL: &str = "bynk.project.unstable_not_experimental";
/// The error for an `[unstable] allow` entry that names no first-party item.
pub const UNKNOWN_ITEM: &str = "bynk.project.unstable_unknown_item";

/// The stability facts one unit's checks need: the project's policy, for the
/// paths a check computes itself (a capability operation), and the unit's
/// imports that are blocked, by name, decided where provenance is known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnitStability {
    pub policy: Arc<StabilityPolicy>,
    /// Imported name → item path, for each import [`StabilityPolicy::blocks`].
    pub blocked_imports: HashMap<String, String>,
}

/// #3806: whether the test corpus has switched the collection length refinements on. Always `false`
/// unless this crate was built with `corpus-collection-refinements`, which only `bynk-tests` enables;
/// in any other build the environment variable is not read at all.
fn corpus_collection_refinements() -> bool {
    #[cfg(feature = "corpus-collection-refinements")]
    {
        corpus_switch_value(std::env::var_os("BYNK_CORPUS_COLLECTION_REFINEMENTS").as_deref())
    }
    #[cfg(not(feature = "corpus-collection-refinements"))]
    {
        false
    }
}

/// What the corpus variable's value means: only `1` turns the collection refinements on.
#[cfg(any(test, feature = "corpus-collection-refinements"))]
fn corpus_switch_value(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

/// A project's stability policy: what is experimental, and what it allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StabilityPolicy {
    /// The `[unstable] allow` entries, in manifest order.
    pub allow: Vec<String>,
    /// The experimental item paths; an item under one is experimental too.
    /// [`firstparty::experimental_items`] unless a test supplies its own.
    pub experimental: Vec<String>,
    /// #3321: whether the project supplies a `schema.sql`, which switches on the
    /// check of each literal `Postgres` statement (`pg_sql`). Not a stability
    /// matter: the policy is the one project-wide value every unit's check
    /// already carries (and is hashed into), so this rides with it rather than
    /// through each of the ways a unit is checked.
    pub pg_sql: bool,
    /// #3806: whether a length refinement on a `List`, `Map` or `Set` is accepted. `false` in
    /// every policy a project or the editor builds: until the enforcement, the contract and
    /// the stored-state slices of the collection length refinements track have all landed,
    /// `bynk.types.collection_refinement_unavailable` refuses one, so that no bound is
    /// written that nothing enforces. Only a test turns it on, through
    /// [`StabilityPolicy::with_collection_refinements`]; no manifest key does, and the
    /// slice that lifts the gate deletes this field.
    pub(crate) collection_refinements: bool,
}

impl Default for StabilityPolicy {
    /// Blocks nothing. A check input built without
    /// [`crate::resolver::ResolvedCommons::with_stability`] (a suite case body,
    /// `resolve_recovering`) is under neither rule, so the default must fail
    /// open: a default that knew the experimental items but no `allow` would
    /// refuse them while ignoring the project's opt-in. The real policy is
    /// built only by [`StabilityPolicy::for_project`].
    fn default() -> Self {
        Self::permissive()
    }
}

impl StabilityPolicy {
    /// The policy for the project at `project_root`, reading `[unstable]` from
    /// the overlay's `bynk.toml` or the one on disk. No project root (a
    /// single-file or in-memory build) allows nothing.
    pub fn for_project(project_root: Option<&Path>, overlay: &HashMap<PathBuf, String>) -> Self {
        let allow = project_root
            .map(|root| bynk_project::read_unstable_config(root, overlay).allow)
            .unwrap_or_default();
        let pg_sql = project_root.is_some_and(|root| {
            let schema = root.join(bynk_project::PG_SCHEMA_FILE);
            overlay.contains_key(&schema) || schema.is_file()
        });
        Self {
            allow,
            experimental: firstparty::experimental_items(),
            pg_sql,
            collection_refinements: corpus_collection_refinements(),
        }
    }

    /// This policy with the collection length refinements accepted (#3806): the internal switch
    /// the type-level tests use. It exists only in this crate's test build, so no code a user
    /// runs can call it, and no manifest key or flag reaches the field.
    #[cfg(test)]
    pub(crate) fn with_collection_refinements(mut self) -> Self {
        self.collection_refinements = true;
        self
    }

    /// A policy under which nothing is experimental: for a first-party unit's
    /// own bodies, whose dependencies are the library's business.
    pub fn permissive() -> Self {
        Self {
            allow: Vec::new(),
            experimental: Vec::new(),
            pg_sql: false,
            collection_refinements: false,
        }
    }

    /// Whether `path` is experimental.
    pub fn is_experimental(&self, path: &str) -> bool {
        self.experimental
            .iter()
            .any(|item| firstparty::covers(item, path))
    }

    /// Whether using `path` here is refused: it is experimental and no `allow`
    /// entry covers it.
    pub fn blocks(&self, path: &str) -> bool {
        let gate = bynk_std::gate_of(path);
        self.is_experimental(gate) && !firstparty::allows(&self.allow, gate)
    }

    /// The error for a use of `path` at `span`, when [`Self::blocks`] refuses it.
    pub fn check(&self, path: &str, span: Span) -> Option<CompileError> {
        self.blocks(path).then(|| {
            CompileError::new(
                EXPERIMENTAL,
                span,
                format!("`{path}` is experimental: it may change or disappear in any release"),
            )
            .with_note(format!(
                "to use it anyway, add \"{}\" to `[unstable] allow` in `bynk.toml`",
                bynk_std::gate_of(path)
            ))
        })
    }

    /// The diagnostics for the `[unstable] allow` entries themselves, which
    /// callers attribute to the project's `bynk.toml` ([`MANIFEST`]): an error
    /// for one that names no first-party
    /// item, and a warning for one that reaches nothing experimental (stable
    /// now, so it can go; never an error, so stabilising an item breaks no
    /// build).
    pub fn manifest_diagnostics(&self) -> Vec<CompileError> {
        let mut out = Vec::new();
        for entry in &self.allow {
            if !firstparty::names_first_party_item(entry) {
                out.push(CompileError::new(
                        UNKNOWN_ITEM,
                        Span::default(),
                        format!(
                            "`bynk.toml`'s `[unstable] allow` lists `{entry}`, which names no standard-library item"
                        ),
                    )
                    .with_note(
                        "an entry is a unit (`bynk.cloudflare`), an item it exports (`bynk.cloudflare.Kv`) or an operation (`bynk.cloudflare.Kv.list`)",
                    ));
            } else if !firstparty::allow_entry_is_live(&self.experimental, entry) {
                out.push(CompileError::new(
                        NOT_EXPERIMENTAL,
                        Span::default(),
                        format!(
                            "`bynk.toml`'s `[unstable] allow` lists `{entry}`, but nothing it covers is experimental"
                        ),
                    )
                    .with_note("it is stable now; remove it from `[unstable] allow`"));
            }
        }
        out
    }

    /// The names a unit imports that are experimental and not allowed, mapped
    /// to their item paths: `imported_from` is name → providing unit, so the
    /// path is `unit.name`. Decided once per unit, where provenance is known,
    /// and carried to every check built from it.
    pub fn blocked_imports(
        &self,
        imported_from: &HashMap<String, String>,
    ) -> HashMap<String, String> {
        imported_from
            .iter()
            .filter(|(_, unit)| firstparty::unit(unit).is_some())
            .map(|(name, unit)| (name.clone(), format!("{unit}.{name}")))
            .filter(|(_, path)| self.blocks(path))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(allow: &[&str], experimental: &[&str]) -> StabilityPolicy {
        StabilityPolicy {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            experimental: experimental.iter().map(|s| s.to_string()).collect(),
            pg_sql: false,
            collection_refinements: false,
        }
    }

    /// #3806: only the corpus enables `corpus-collection-refinements`, and no crate makes it a
    /// default feature, so a release build never has it and the environment variable means nothing.
    #[test]
    fn only_the_corpus_enables_the_collection_refinements_feature() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut enabling = Vec::new();
        for entry in std::fs::read_dir(&root).unwrap().flatten() {
            let manifest = entry.path().join("Cargo.toml");
            let Ok(text) = std::fs::read_to_string(&manifest) else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_string();
            if !text.contains("corpus-collection-refinements") {
                continue;
            }
            if name == "bynk-check" {
                // The crate that defines it: no `default` list may name it.
                assert!(
                    !text.lines().any(|l| l.trim_start().starts_with("default")
                        && l.contains("corpus-collection-refinements")),
                    "a default feature list names it"
                );
            } else {
                enabling.push(name);
            }
        }
        assert_eq!(enabling, ["bynk-tests"], "only the corpus may enable it");
        // And the workspace manifest does not turn it on for everyone.
        let workspace = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        assert!(!workspace.contains("corpus-collection-refinements"));
    }

    /// #3806: without the feature the variable is not read, so it cannot turn the refusal off, and it
    /// touches no other stability decision whatever it holds. Exists only in a build without the
    /// feature (`bynk-check` built alone); `xtask/tests/corpus_collection_refinements_feature.rs` runs it
    /// there, since the corpus enables the feature for a whole-workspace build.
    #[cfg(not(feature = "corpus-collection-refinements"))]
    #[test]
    fn the_corpus_variable_means_nothing_without_the_feature() {
        // SAFETY: a test-only process; no other thread reads this variable here.
        unsafe { std::env::set_var("BYNK_CORPUS_COLLECTION_REFINEMENTS", "1") };
        let policy = StabilityPolicy::for_project(None, &std::collections::HashMap::new());
        assert!(!policy.collection_refinements);
        // Nothing else changed: no item is allowed, and the experimental set is the shipped one.
        assert!(policy.allow.is_empty());
        assert_eq!(policy.experimental, firstparty::experimental_items());
        assert!(!policy.pg_sql);
        unsafe { std::env::remove_var("BYNK_CORPUS_COLLECTION_REFINEMENTS") };
    }

    /// What the variable's value means, apart from reading it: only `1` turns the refinements on.
    #[test]
    fn only_the_value_one_turns_the_corpus_switch_on() {
        use std::ffi::OsStr;
        assert!(super::corpus_switch_value(Some(OsStr::new("1"))));
        for other in ["", "0", "yes", "true", "11", " 1"] {
            assert!(
                !super::corpus_switch_value(Some(OsStr::new(other))),
                "{other:?}"
            );
        }
        assert!(!super::corpus_switch_value(None));
    }

    #[test]
    fn an_experimental_item_is_blocked_until_allowed() {
        let p = policy(&[], &["bynk.cloudflare.Kv.putTtl"]);
        assert!(p.blocks("bynk.cloudflare.Kv.putTtl"));
        assert!(!p.blocks("bynk.cloudflare.Kv.put"));
        assert!(
            !p.blocks("bynk.cloudflare.Kv"),
            "its capability stays stable"
        );
        let err = p
            .check("bynk.cloudflare.Kv.putTtl", Span::default())
            .unwrap();
        assert_eq!(err.category, "bynk.stability.experimental");
        assert!(err.notes[0].contains("\"bynk.cloudflare.Kv.putTtl\""));

        for allow in [
            "bynk.cloudflare.Kv.putTtl",
            "bynk.cloudflare.Kv",
            "bynk.cloudflare",
        ] {
            assert!(
                !policy(&[allow], &["bynk.cloudflare.Kv.putTtl"])
                    .blocks("bynk.cloudflare.Kv.putTtl"),
                "{allow}"
            );
        }
    }

    #[test]
    fn manifest_entries_are_checked_for_existence_and_staleness() {
        let p = policy(
            &[
                "bynk.cloudflare.Kv.putTtl",
                "bynk.cloudflare",
                "bynk.list",
                "bynk.cloudflare.Kvv",
                "user.thing",
            ],
            &["bynk.cloudflare.Kv.putTtl"],
        );
        let found: Vec<(String, String)> = p
            .manifest_diagnostics()
            .into_iter()
            .map(|e| (e.category.to_string(), e.message.clone()))
            .collect();
        let codes: Vec<&str> = found.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(codes, [NOT_EXPERIMENTAL, UNKNOWN_ITEM, UNKNOWN_ITEM]);
        assert!(found[0].1.contains("`bynk.list`"), "stale: {found:?}");
        assert!(found[1].1.contains("`bynk.cloudflare.Kvv`"));
        assert!(found[2].1.contains("`user.thing`"));
    }

    #[test]
    fn blocked_imports_are_first_party_experimental_and_unallowed() {
        let imported = HashMap::from([
            ("join".to_string(), "bynk.string".to_string()),
            ("reverse".to_string(), "bynk.list".to_string()),
            ("Money".to_string(), "app.money".to_string()),
        ]);
        let p = policy(&[], &["bynk.string.join", "app.money"]);
        assert_eq!(
            p.blocked_imports(&imported),
            HashMap::from([("join".to_string(), "bynk.string.join".to_string())]),
            "a user unit is never experimental, whatever the list says"
        );
        assert!(
            policy(&["bynk.string"], &["bynk.string.join"])
                .blocked_imports(&imported)
                .is_empty()
        );
    }

    /// The project the end-to-end tests analyse: one reference of each kind to
    /// a shipped first-party item, the function call inside a handler body
    /// (where `imported_from` is not available, so the per-unit blocked imports
    /// must have been carried there).
    const PROJECT: &[(&str, &str)] = &[
        (
            "app/probe.test.bynk",
            "suite app.probe\n\ncase \"a case calls an operation\" {\n\tlet _ <- Kv.putTtl(\"k\", \"v\", 120)\n\texpect Kv.putTtl called once\n}\n",
        ),
        (
            "app/qual.bynk",
            "context app.qual\n\nconsumes bynk\n\nservice ping {\n\ton call() -> Effect[Int] by Caller given bynk.Clock {\n\t\tlet _ <- bynk.Clock.now()\n\t\tEffect.pure(1)\n\t}\n}\n",
        ),
        (
            "app/probe.bynk",
            "context app.probe\n\nuses bynk.string\nuses bynk.locale.types\nconsumes bynk { Random }\nconsumes bynk.cloudflare { Kv }\n\nservice probe {\n\ton call(xs: List[String]) -> Effect[String] by Caller given Kv {\n\t\tlet _ <- Kv.putTtl(\"k\", \"v\", 120)\n\t\tlet joiner: (List[String], String) -> String = join\n\t\tEffect.pure(join(xs, \",\"))\n\t}\n}\n",
        ),
    ];

    /// Every `bynk.stability.experimental` the analysis reports, as
    /// `(item path, reported text)`.
    fn experimental_uses(policy: StabilityPolicy) -> Vec<(String, String)> {
        let analysed = crate::testkit::analyse_with(PROJECT, Some(policy));
        let mut out: Vec<(String, String)> = analysed
            .analysis
            .errors
            .iter()
            .filter(|a| a.error.category == "bynk.stability.experimental")
            .map(|a| {
                let path = a.error.message.split('`').nth(1).unwrap_or("").to_string();
                let (start, end) = (a.error.span.start, a.error.span.end);
                let file = a.source_path.as_deref().expect("a use is in a file");
                let (_, text) = PROJECT
                    .iter()
                    .find(|(rel, _)| file.ends_with(rel))
                    .expect("a project file");
                (path, text[start..end].to_string())
            })
            .collect();
        out.sort();
        out
    }

    /// End to end, through the analysis the editor runs: each kind of
    /// reference to an experimental item is refused at its own span, and an
    /// `allow` entry covering it lifts the refusal.
    #[test]
    fn every_reference_point_refuses_an_experimental_item() {
        let experimental = &[
            "bynk.Clock.now",
            "bynk.Random",
            "bynk.locale.types",
            "bynk.string.join",
            "bynk.cloudflare.Kv.putTtl",
        ];
        assert_eq!(
            experimental_uses(policy(&[], experimental)),
            [
                ("bynk.Clock.now".to_string(), "now".to_string()),
                ("bynk.Random".to_string(), "Random".to_string()),
                (
                    "bynk.cloudflare.Kv.putTtl".to_string(),
                    "putTtl".to_string()
                ),
                (
                    "bynk.locale.types".to_string(),
                    "bynk.locale.types".to_string()
                ),
                ("bynk.string.join".to_string(), "join".to_string()),
                ("bynk.string.join".to_string(), "join".to_string()),
            ],
            "a consumes selection, a uses, a capability operation (flattened and qualified), and a function called and passed as a value in a handler; never in a suite case"
        );
        assert!(
            experimental_uses(policy(
                &[
                    "bynk.Clock",
                    "bynk.Random",
                    "bynk.locale",
                    "bynk.string",
                    "bynk.cloudflare.Kv"
                ],
                experimental
            ))
            .is_empty(),
            "allow entries cover their path and everything under it"
        );
        assert!(
            experimental_uses(StabilityPolicy::default()).is_empty(),
            "the default fails open"
        );
    }

    /// The codes a one-file project's analysis reports.
    fn codes(source: &str) -> Vec<&'static str> {
        crate::testkit::analyse(&[("app/probe.bynk", source)])
            .analysis
            .errors
            .iter()
            .map(|a| a.error.category)
            .collect()
    }

    const FETCH_MATCH: &str = "context app.probe\n\nconsumes bynk { Fetch, Request, Method, FetchError }\n\nservice probe {\n\ton call(url: String) -> Effect[String] by Caller given Fetch {\n\t\tlet res <- Fetch.send(Request { method: Get, url: url, contentType: None, authorization: None, headers: Map.empty(), body: None })\n\t\tmatch res {\n\t\t\tOk(r) => Effect.pure(\"ok\")\n\t\t\tErr(Network) => Effect.pure(\"network\")\n\t\t\tErr(Timeout) => Effect.pure(\"timeout\")\n\t\t\tErr(InvalidHeader) => Effect.pure(\"header\")\n\t\t\tErr(InvalidBody) => Effect.pure(\"body\")\nWILDCARD\t\t}\n\t}\n}\n";

    /// An extensible enum (S3, #1963): listing every variant it has today is
    /// not enough; a wildcard is, and it is then not reported unreachable (the
    /// future variant is still uncovered when it is reached).
    #[test]
    fn an_extensible_enum_needs_a_wildcard_which_is_then_reachable() {
        assert_eq!(
            codes(&FETCH_MATCH.replace("WILDCARD", "")),
            ["bynk.types.extensible_match_needs_wildcard"]
        );
        assert_eq!(
            codes(&FETCH_MATCH.replace("WILDCARD", "\t\t\tErr(_) => Effect.pure(\"later\")\n")),
            Vec::<&str>::new(),
            "a wildcard satisfies it, and is not `bynk.types.unreachable_arm`"
        );
        assert_eq!(
            codes(&FETCH_MATCH.replace("WILDCARD", "\t\t\tother => Effect.pure(\"later\")\n")),
            Vec::<&str>::new(),
            "so does a binding"
        );
    }

    /// A user's own enum of an extensible enum's name is not extensible: the
    /// rule follows the first-party unit's enum, not the name.
    #[test]
    fn a_users_own_enum_of_the_same_name_is_not_extensible() {
        assert_eq!(
            codes(
                "context app.probe\n\ntype FetchError = enum { Network, Timeout, InvalidHeader }\n\nfn label(e: FetchError) -> String {\n\tmatch e {\n\t\tNetwork => \"n\"\n\t\tTimeout => \"t\"\n\t\tInvalidHeader => \"h\"\n\t}\n}\n\nservice probe {\n\ton call() -> Effect[String] by Caller {\n\t\tEffect.pure(label(Network))\n\t}\n}\n"
            ),
            Vec::<&str>::new()
        );
    }

    /// An input built without `with_stability` (a suite case body,
    /// `resolve_recovering`) must fail open: the default is the permissive
    /// policy, not the shipped experimental list with an empty `allow`.
    #[test]
    fn the_default_policy_fails_open() {
        assert_eq!(StabilityPolicy::default(), StabilityPolicy::permissive());
        assert_eq!(
            UnitStability::default().policy.experimental,
            Vec::<String>::new()
        );
    }

    /// The shipped policy blocks only the experimental items: today
    /// `bynk.cloudflare`'s `Service` (interop I5, #1972) and `R2` (P5,
    /// #2323), and their operations with them, and the whole of `bynk.crypto`
    /// (K4).
    #[test]
    fn the_shipped_policy_blocks_only_the_experimental_items() {
        let p = StabilityPolicy::for_project(None, &HashMap::new());
        // `bynk.testing` (#3458) exists only with `bynk-std`'s `test-support` feature.
        let mut shipped = p.experimental.clone();
        shipped.retain(|i| i != bynk_std::TESTING_UNIT);
        assert_eq!(
            shipped,
            [
                "bynk.Fetch.sendWith",
                "bynk.Fetch.receiveBytes",
                "bynk.Fetch.sendBytes",
                "bynk.Fetch.receiveStream",
                "bynk.Fetch.sendStream",
                "bynk.Logger.log",
                "bynk.Upstream",
                "bynk.InboundRequest",
                "bynk.Forwarded",
                "bynk.PassThrough",
                "bynk.UpstreamError",
                "bynk.UpstreamRequest",
                "bynk.cloudflare.Service",
                "bynk.cloudflare.R2",
                "bynk.cloudflare.RateLimit",
                "bynk.cloudflare.EdgeCache",
                "bynk.cloudflare.Queue",
                "bynk.cloudflare.Analytics",
                "bynk.cloudflare.Version",
                "bynk.cloudflare.Ai",
                "bynk.cloudflare.Images",
                "bynk.cloudflare.StoredSecret",
                "bynk.cloudflare.Email",
                "bynk.cloudflare.Postgres",
                "bynk.cloudflare.MySql",
                "bynk.cloudflare.Vectorize",
                "bynk.cloudflare.Container",
                "bynk.cloudflare.AiSearch",
                "bynk.cloudflare.MtlsCertificate",
                "bynk.cloudflare.AnalyticsSql",
                "bynk.cloudflare.RequestCf",
                "bynk.cloudflare.Kv.getWith",
                "bynk.cloudflare.Kv.putWith",
                "bynk.cloudflare.Kv.getBytes",
                "bynk.cloudflare.Kv.putBytes",
                "bynk.cloudflare.Kv.listPage",
                "bynk.cloudflare.Kv.getValue",
                "bynk.cloudflare.Kv.putValue",
                "bynk.crypto",
                "bynk.RequestHeaders.entries",
                "bynk.actor.ApiKey",
                "bynk.given.parameters",
                "bynk.html.typed",
                "bynk.http.ANY",
                "bynk.http.rest",
                // The temporary `on batch` gate (#3882), removed by the emitter slice.
                "bynk.queue.batch"
            ]
        );
        // #3959: capability parameters are one built-in experimental entry.
        assert!(p.blocks("bynk.given.parameters"));
        assert!(firstparty::names_first_party_item("bynk.given.parameters"));
        // #3927: typed HTML's gate, which also admits `Html` and the `template` declaration.
        assert!(p.blocks("bynk.html.typed.template"));
        assert!(p.blocks("bynk.html.Html"));
        assert!(!p.blocks("bynk.html.escapeText"));
        assert!(firstparty::names_first_party_item("bynk.html.typed"));
        assert!(!p.blocks("bynk.cloudflare.Kv.list"));
        // #3939 (track §17): the `ApiKey` scheme, its types and its members, behind one name.
        assert!(p.blocks("bynk.actor.ApiKey"));
        for t in [
            "ApiKeyId",
            "ApiKeyInfo",
            "ApiKeyLabel",
            "ApiKeyPepper",
            "ApiKeySecret",
            "ApiKeySweep",
            "ApiKeyValue",
            "TooManyKeys",
        ] {
            assert!(p.blocks(&format!("bynk.{t}")), "{t}");
        }
        let allowed = StabilityPolicy {
            allow: vec!["bynk.actor.ApiKey".to_string()],
            ..p.clone()
        };
        assert!(!allowed.blocks("bynk.actor.ApiKey"));
        assert!(
            !allowed.blocks("bynk.ApiKeySecret"),
            "the one name admits the types too"
        );
        assert!(firstparty::names_first_party_item("bynk.actor.ApiKey"));
        // #3752 (D12): a method of a built-in type, alone; its other methods
        // are stable, and an allow entry naming it is a first-party item.
        assert!(p.blocks("bynk.RequestHeaders.entries"));
        assert!(!p.blocks("bynk.RequestHeaders.get"));
        assert!(firstparty::names_first_party_item(
            "bynk.RequestHeaders.entries"
        ));
        assert!(firstparty::names_first_party_item("bynk.RequestHeaders"));
        assert!(!firstparty::names_first_party_item(
            "bynk.RequestHeaders.nope"
        ));
        // #3300: the capability and its operation; its record is stable.
        assert!(p.blocks("bynk.cloudflare.Version.current"));
        assert!(!p.blocks("bynk.cloudflare.WorkerVersion"));
        // #3301: the capability and its operation.
        assert!(p.blocks("bynk.cloudflare.StoredSecret.get"));
        // #3302: the capability and its operation; its records are stable.
        assert!(p.blocks("bynk.cloudflare.Email.send"));
        assert!(!p.blocks("bynk.cloudflare.Message"));
        // Hyperdrive H1 (#3318): the capability and its operations; its records
        // are stable.
        assert!(p.blocks("bynk.cloudflare.Postgres.all"));
        assert!(!p.blocks("bynk.cloudflare.PgValue"));
        // Hyperdrive H5 (#3322): `MySql` the same.
        assert!(p.blocks("bynk.cloudflare.MySql.all"));
        assert!(!p.blocks("bynk.cloudflare.MySqlValue"));
        // K5a (#2586): new operations of stable capabilities, alone.
        assert!(p.blocks("bynk.Fetch.sendWith"));
        assert!(!p.blocks("bynk.Fetch.send"));
        assert!(!p.blocks("bynk.FetchOptions"));
        // K5b (#2604): the byte-body operations, alone.
        assert!(p.blocks("bynk.Fetch.receiveBytes"));
        assert!(p.blocks("bynk.Fetch.sendBytes"));
        assert!(!p.blocks("bynk.BytesResponse"));
        // K5c (#2627): the streamed-body operations, alone.
        assert!(p.blocks("bynk.Fetch.receiveStream"));
        assert!(p.blocks("bynk.Fetch.sendStream"));
        assert!(!p.blocks("bynk.StreamResponse"));
        assert!(p.blocks("bynk.Logger.log"));
        assert!(!p.blocks("bynk.Logger.warn"));
        // P1 (#2590): the new operations of the stable `Kv`, alone.
        assert!(p.blocks("bynk.cloudflare.Kv.putWith"));
        assert!(p.blocks("bynk.cloudflare.Kv.listPage"));
        assert!(!p.blocks("bynk.cloudflare.Kv.put"));
        assert!(!p.blocks("bynk.cloudflare.KvPut"));
        assert!(p.blocks("bynk.cloudflare.Service"));
        assert!(p.blocks("bynk.cloudflare.Service.send"));
        assert!(p.blocks("bynk.cloudflare.R2"));
        assert!(p.blocks("bynk.cloudflare.R2.putWith"));
        assert!(!p.blocks("bynk.cloudflare.R2Put"));
        assert!(p.blocks("bynk.cloudflare.RateLimit.allow"));
        assert!(p.blocks("bynk.cloudflare.Queue.sendBatch"));
        assert!(!p.blocks("bynk.cloudflare.QueueSend"));
        assert!(p.blocks("bynk.cloudflare.Analytics.write"));
        assert!(!p.blocks("bynk.cloudflare.DataPoint"));
        assert!(p.blocks("bynk.cloudflare.EdgeCache.purge"));
        // P4d (#2652): D1 graduated, with its operations.
        assert!(!p.blocks("bynk.cloudflare.D1"));
        assert!(!p.blocks("bynk.cloudflare.D1.batch"));
        assert!(!p.blocks("bynk.cloudflare.SqlValue"));
        assert!(p.manifest_diagnostics().is_empty());
    }
}
