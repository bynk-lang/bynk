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
        }
    }

    /// A policy under which nothing is experimental: for a first-party unit's
    /// own bodies, whose dependencies are the library's business.
    pub fn permissive() -> Self {
        Self {
            allow: Vec::new(),
            experimental: Vec::new(),
            pg_sql: false,
        }
    }

    /// Whether `path` is experimental.
    pub fn is_experimental(&self, path: &str) -> bool {
        self.experimental
            .iter()
            .any(|item| firstparty::covers(item, path))
    }

    /// Whether using `path` here is refused: it is experimental and no `allow`
    /// entry covers it. An item behind several gates (a type that several
    /// experimental items use) is admitted by any one of them, and by one that
    /// is stable.
    pub fn blocks(&self, path: &str) -> bool {
        bynk_std::gates_of(path)
            .into_iter()
            .all(|gate| self.is_experimental(gate) && !firstparty::allows(&self.allow, gate))
    }

    /// The entries of `listed` (another package's `[unstable] allow`) that
    /// reach something experimental and that this project does not allow
    /// already: what depending on that package may need (#5632).
    pub fn unmet<'a>(&self, listed: &'a [String]) -> Vec<&'a str> {
        listed
            .iter()
            .map(String::as_str)
            .filter(|entry| {
                firstparty::allow_entry_is_live(&self.experimental, entry)
                    && !firstparty::allows(&self.allow, entry)
            })
            .collect()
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
                "to use it anyway, add {} to `[unstable] allow` in `bynk.toml`",
                firstparty::gate_choice(path)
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
        self.manifest_diagnostics_with(bynk_std::CLOSED_GATES)
    }

    /// [`Self::manifest_diagnostics`] over a given list of closed gates.
    fn manifest_diagnostics_with(&self, closed: &[bynk_std::ClosedGate]) -> Vec<CompileError> {
        let mut out = Vec::new();
        for entry in &self.allow {
            if firstparty::allow_entry_is_live(&self.experimental, entry) {
                continue;
            }
            // #5621: a gate that closed warns, whatever else still knows its name.
            if let Some(gate) = bynk_std::closed_gate(closed, entry) {
                let (what, note) = match gate.outcome {
                    bynk_std::GateOutcome::Stable => (
                        "has been stable since",
                        "it needs no opt-in now; remove it from `[unstable] allow`",
                    ),
                    bynk_std::GateOutcome::Removed => (
                        "was removed in",
                        "remove it from `[unstable] allow`; the Upgrading page of the reference says what replaces it",
                    ),
                };
                out.push(
                    CompileError::new(
                        NOT_EXPERIMENTAL,
                        Span::default(),
                        format!(
                            "`bynk.toml`'s `[unstable] allow` lists `{entry}`, which {what} Bynk {}",
                            gate.release
                        ),
                    )
                    .with_note(note),
                );
            } else if !firstparty::names_first_party_item(entry) {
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
            } else {
                // A type is admitted by the entry of the item that uses it, never by its own.
                let note = if self.is_behind_other_gates(entry) {
                    format!(
                        "a type is allowed with the item that uses it: list {} instead",
                        firstparty::gate_choice(entry)
                    )
                } else {
                    "it is stable now; remove it from `[unstable] allow`".to_string()
                };
                out.push(CompileError::new(
                        NOT_EXPERIMENTAL,
                        Span::default(),
                        format!(
                            "`bynk.toml`'s `[unstable] allow` lists `{entry}`, but nothing it covers is experimental"
                        ),
                    )
                    .with_note(note));
            }
        }
        out
    }

    /// Whether `path` is experimental only through the gates of other items.
    fn is_behind_other_gates(&self, path: &str) -> bool {
        bynk_std::gates_of(path)
            .into_iter()
            .all(|gate| gate != path && self.is_experimental(gate))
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

/// The item an [`EXPERIMENTAL`] error from [`StabilityPolicy::check`] refuses:
/// the path its message opens with.
pub fn refused_item(error: &CompileError) -> Option<&str> {
    error.message.strip_prefix('`')?.split('`').next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(allow: &[&str], experimental: &[&str]) -> StabilityPolicy {
        StabilityPolicy {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            experimental: experimental.iter().map(|s| s.to_string()).collect(),
            pg_sql: false,
        }
    }

    #[test]
    fn a_packages_unmet_entries_leave_out_the_allowed_and_the_stable() {
        let listed: Vec<String> = ["bynk.html.typed", "bynk.email", "bynk.gone"]
            .map(String::from)
            .to_vec();
        let open = ["bynk.html.typed", "bynk.email"];
        assert_eq!(
            policy(&[], &open).unmet(&listed),
            ["bynk.html.typed", "bynk.email"]
        );
        assert_eq!(policy(&["bynk.html"], &open).unmet(&listed), ["bynk.email"]);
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
        assert_eq!(refused_item(&err), Some("bynk.cloudflare.Kv.putTtl"));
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
                "bynk.url",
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
        assert!(found[0].1.contains("`bynk.url`"), "stale: {found:?}");
        assert!(found[1].1.contains("`bynk.cloudflare.Kvv`"));
        assert!(found[2].1.contains("`user.thing`"));
    }

    #[test]
    fn blocked_imports_are_first_party_experimental_and_unallowed() {
        let imported = HashMap::from([
            ("isScheme".to_string(), "bynk.url".to_string()),
            ("format".to_string(), "bynk.url".to_string()),
            ("Money".to_string(), "app.money".to_string()),
        ]);
        let p = policy(&[], &["bynk.url.isScheme", "app.money"]);
        assert_eq!(
            p.blocked_imports(&imported),
            HashMap::from([("isScheme".to_string(), "bynk.url.isScheme".to_string())]),
            "a user unit is never experimental, whatever the list says"
        );
        assert!(
            policy(&["bynk.url"], &["bynk.url.isScheme"])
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
            "context app.probe\n\nuses bynk.url\nuses bynk.locale.types\nconsumes bynk { Random }\nconsumes bynk.cloudflare { Kv }\n\nservice probe {\n\ton call(raw: String) -> Effect[Bool] by Caller given Kv {\n\t\tlet _ <- Kv.putTtl(\"k\", \"v\", 120)\n\t\tlet check: (String) -> Bool = isScheme\n\t\tEffect.pure(isScheme(raw))\n\t}\n}\n",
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
            "bynk.url.isScheme",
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
                ("bynk.url.isScheme".to_string(), "isScheme".to_string()),
                ("bynk.url.isScheme".to_string(), "isScheme".to_string()),
            ],
            "a consumes selection, a uses, a capability operation (flattened and qualified), and a function called and passed as a value in a handler; never in a suite case"
        );
        assert!(
            experimental_uses(policy(
                &[
                    "bynk.Clock",
                    "bynk.Random",
                    "bynk.locale",
                    "bynk.url",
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
                "bynk.cloudflare.Tcp",
                "bynk.cloudflare.Kv.getWith",
                "bynk.cloudflare.Kv.putWith",
                "bynk.cloudflare.Kv.getBytes",
                "bynk.cloudflare.Kv.putBytes",
                "bynk.cloudflare.Kv.listPage",
                "bynk.cloudflare.Kv.getValue",
                "bynk.cloudflare.Kv.putValue",
                "bynk.crypto",
                "bynk.html.rewriter",
                "bynk.RequestHeaders.entries",
                "bynk.String.normalise",
                "bynk.actor.ApiKey",
                "bynk.actor.envelope",
                "bynk.agent.timers",
                "bynk.email",
                "bynk.given.agents",
                "bynk.given.parameters",
                "bynk.html.typed",
                "bynk.http.ANY",
                "bynk.http.rest",
                "bynk.sql.typed",
                "bynk.tail"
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
        // #5488: four methods of a built-in type behind one name.
        for m in ["nfc", "nfd", "nfkc", "nfkd"] {
            assert!(p.blocks(&format!("bynk.String.{m}")), "{m}");
        }
        assert!(!p.blocks("bynk.String.trim"));
        let normalise = StabilityPolicy {
            allow: vec!["bynk.String.normalise".to_string()],
            ..p.clone()
        };
        assert!(!normalise.blocks("bynk.String.nfkc"));
        // #3300: the capability and its operation; its record is behind its gate (#5621).
        assert!(p.blocks("bynk.cloudflare.Version.current"));
        assert!(p.blocks("bynk.cloudflare.WorkerVersion"));
        // #3328: inbound email, its service header and its types behind one name; the outbound
        // `EmailAttachment` is not one of them.
        assert!(p.blocks("bynk.email.service"));
        assert!(p.blocks("bynk.cloudflare.InboundEmail"));
        assert!(p.blocks("bynk.cloudflare.SenderIdentity"));
        assert_eq!(
            bynk_std::gates_of("bynk.cloudflare.EmailAttachment"),
            ["bynk.cloudflare.Email"]
        );
        assert!(firstparty::names_first_party_item("bynk.email"));
        // #3301: the capability and its operation.
        assert!(p.blocks("bynk.cloudflare.StoredSecret.get"));
        // #3302: the capability and its operation.
        assert!(p.blocks("bynk.cloudflare.Email.send"));
        assert!(p.blocks("bynk.cloudflare.EmailMessage"));
        // Hyperdrive H1 (#3318): the capability, its operations and its records.
        assert!(p.blocks("bynk.cloudflare.Postgres.all"));
        assert!(p.blocks("bynk.cloudflare.PgValue"));
        // Hyperdrive H5 (#3322): `MySql` the same.
        assert!(p.blocks("bynk.cloudflare.MySql.all"));
        assert!(p.blocks("bynk.cloudflare.MySqlValue"));
        // K5a (#2586): new operations of stable capabilities, alone.
        assert!(p.blocks("bynk.Fetch.sendWith"));
        assert!(!p.blocks("bynk.Fetch.send"));
        assert!(p.blocks("bynk.FetchOptions"));
        // K5b (#2604): the byte-body operations, alone.
        assert!(p.blocks("bynk.Fetch.receiveBytes"));
        assert!(p.blocks("bynk.Fetch.sendBytes"));
        assert!(p.blocks("bynk.BytesResponse"));
        // K5c (#2627): the streamed-body operations, alone.
        assert!(p.blocks("bynk.Fetch.receiveStream"));
        assert!(p.blocks("bynk.Fetch.sendStream"));
        assert!(p.blocks("bynk.StreamResponse"));
        assert!(p.blocks("bynk.Logger.log"));
        assert!(!p.blocks("bynk.Logger.warn"));
        // P1 (#2590): the new operations of the stable `Kv`, alone.
        assert!(p.blocks("bynk.cloudflare.Kv.putWith"));
        assert!(p.blocks("bynk.cloudflare.Kv.listPage"));
        assert!(!p.blocks("bynk.cloudflare.Kv.put"));
        assert!(p.blocks("bynk.cloudflare.KvPut"));
        assert!(p.blocks("bynk.cloudflare.Service"));
        assert!(p.blocks("bynk.cloudflare.Service.send"));
        assert!(p.blocks("bynk.cloudflare.R2"));
        assert!(p.blocks("bynk.cloudflare.R2.putWith"));
        assert!(p.blocks("bynk.cloudflare.R2Put"));
        assert!(p.blocks("bynk.cloudflare.RateLimit.allow"));
        assert!(p.blocks("bynk.cloudflare.Queue.sendBatch"));
        assert!(p.blocks("bynk.cloudflare.QueueSend"));
        assert!(p.blocks("bynk.cloudflare.Analytics.write"));
        assert!(p.blocks("bynk.cloudflare.DataPoint"));
        assert!(p.blocks("bynk.cloudflare.EdgeCache.purge"));
        // P4d (#2652): D1 graduated, with its operations.
        assert!(!p.blocks("bynk.cloudflare.D1"));
        assert!(!p.blocks("bynk.cloudflare.D1.batch"));
        assert!(!p.blocks("bynk.cloudflare.SqlValue"));
        assert!(p.manifest_diagnostics().is_empty());
    }

    /// #5621: a type several experimental items use is admitted by any one of their gates, and by a
    /// gate that has become stable; the message offers every gate.
    #[test]
    fn a_shared_type_is_admitted_by_any_of_its_gates() {
        let put = "bynk.cloudflare.KvPut";
        let shipped = |allow: &[&str]| StabilityPolicy {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            ..StabilityPolicy::for_project(None, &HashMap::new())
        };
        let err = shipped(&[]).check(put, Span::default()).unwrap();
        for op in ["putWith", "putBytes", "putValue"] {
            let gate = format!("bynk.cloudflare.Kv.{op}");
            assert!(!shipped(&[gate.as_str()]).blocks(put), "{gate}");
            assert!(err.notes[0].contains(&format!("\"{gate}\"")), "{err:?}");
        }
        assert!(!shipped(&["bynk.cloudflare.Kv"]).blocks(put));
        assert!(shipped(&["bynk.cloudflare.Kv.getWith"]).blocks(put));
        assert!(
            shipped(&[put]).blocks(put),
            "a type has no entry of its own"
        );
        assert!(
            !policy(&[], &["bynk.cloudflare.Kv.putWith"]).blocks(put),
            "two of its three gates are stable"
        );
        let stale = shipped(&[put]).manifest_diagnostics();
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].category, NOT_EXPERIMENTAL);
        assert!(
            stale[0].notes[0].contains("bynk.cloudflare.Kv.putWith"),
            "{stale:?}"
        );
    }

    /// #5621: an entry for a gate that has closed warns, whether the feature was stabilised or
    /// removed. Without the list each would be an unknown name, an error, so closing a gate would
    /// break every project that lists it.
    #[test]
    fn a_closed_gate_warns_and_never_fails() {
        use bynk_std::{ClosedGate, GateOutcome};
        let closed = [
            ClosedGate {
                name: "bynk.cloudflare.Kept",
                outcome: GateOutcome::Stable,
                release: "1.4",
            },
            ClosedGate {
                name: "bynk.cloudflare.Gone",
                outcome: GateOutcome::Removed,
                release: "1.5",
            },
        ];
        let p = policy(&["bynk.cloudflare.Kept", "bynk.cloudflare.Gone.send"], &[]);
        let codes = |found: Vec<CompileError>| -> Vec<String> {
            found.iter().map(|e| e.category.to_string()).collect()
        };
        assert_eq!(
            codes(p.manifest_diagnostics_with(&[])),
            [UNKNOWN_ITEM, UNKNOWN_ITEM],
        );
        let found = p.manifest_diagnostics_with(&closed);
        assert!(found[0].message.contains("stable since Bynk 1.4"));
        assert!(found[1].message.contains("removed in Bynk 1.5"));
        assert!(found[1].notes[0].contains("Upgrading"));
        assert_eq!(codes(found), [NOT_EXPERIMENTAL, NOT_EXPERIMENTAL]);
    }

    /// Types an experimental item uses that no declared signature shows, each with the gates it is
    /// behind: the compiler lowers the operation that uses it.
    const LOWERED: &[(&str, &[&str])] = &[
        // The typed reads `select[T]` and `firstAs[T]`.
        ("bynk.cloudflare.PgReadError", &["bynk.cloudflare.Postgres"]),
        ("bynk.cloudflare.MySqlReadError", &["bynk.cloudflare.MySql"]),
        (
            "bynk.cloudflare.AnalyticsReadError",
            &["bynk.cloudflare.AnalyticsSql"],
        ),
        // `queryValue[M]` and `getByIdsValue[M]`.
        (
            "bynk.cloudflare.VectorMatchOf",
            &["bynk.cloudflare.Vectorize"],
        ),
        (
            "bynk.cloudflare.VectorReadOf",
            &["bynk.cloudflare.Vectorize"],
        ),
        // The connection of an instance declared `@tls(off)` or `@tls(starttls)`.
        ("bynk.cloudflare.TcpConn", &["bynk.cloudflare.Tcp"]),
    ];

    /// Types no capability's signature reaches, which the language or a stable operation uses. They
    /// are stable, and a new type must be put here or behind a gate.
    const STABLE_UNREACHED: &[&str] = &[
        "bynk.CallFailure",
        "bynk.CallOutcome",
        "bynk.CloseInfo",
        "bynk.ContentRange",
        "bynk.Cookie",
        "bynk.CronSchedule",
        "bynk.EventEnvelope",
        "bynk.File",
        "bynk.ParOptions",
        "bynk.Refusal",
        "bynk.SameSite",
        "bynk.SseEvent",
        "bynk.TimedOut",
        "bynk.cloudflare.BatchOutcome",
        "bynk.cloudflare.BatchResult",
        "bynk.cloudflare.Handle",
        "bynk.cloudflare.Queued",
        "bynk.cloudflare.QueueDelivery",
        "bynk.cloudflare.SqlReadError",
    ];

    /// #5621: [`bynk_std::BUILTIN_GATED`] agrees with the signatures. Each exported type of the two
    /// platform adapters is followed from the operations that use it, through the types those use:
    /// one that only experimental operations reach is behind exactly their gates, and one a stable
    /// operation reaches is behind none. So a new experimental operation cannot leak its types.
    #[test]
    fn the_types_of_an_experimental_item_are_behind_its_gate() {
        use bynk_syntax::ast::{CommonsItem, SourceUnit, TypeBody, TypeRef};
        use std::collections::{BTreeMap, BTreeSet};

        let words = |src: &str, t: &TypeRef| -> Vec<String> {
            let span = t.span();
            src[span.start..span.end]
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .map(str::to_string)
                .collect()
        };
        // Type path -> the names its fields and payloads mention; operation path -> the names its
        // signature mentions. Each with the unit it is in.
        let mut types: BTreeMap<String, (&str, Vec<String>)> = BTreeMap::new();
        let mut ops: BTreeMap<String, (&str, Vec<String>)> = BTreeMap::new();
        for name in ["bynk", bynk_std::CLOUDFLARE_UNIT] {
            let unit = firstparty::unit(name).unwrap();
            let src = unit.source;
            let tokens = bynk_syntax::lexer::tokenize(src).unwrap();
            let Ok(SourceUnit::Adapter(adapter)) = bynk_syntax::parser::parse_unit(&tokens, src)
            else {
                panic!("`{name}` is an adapter that parses");
            };
            for item in &adapter.items {
                match item {
                    CommonsItem::Type(t) => {
                        let used = match &t.body {
                            TypeBody::Record(r) => r
                                .fields
                                .iter()
                                .flat_map(|f| words(src, &f.type_ref))
                                .collect(),
                            TypeBody::Sum(s) => s
                                .variants
                                .iter()
                                .flat_map(|v| &v.payload)
                                .flat_map(|f| words(src, &f.type_ref))
                                .collect(),
                            _ => Vec::new(),
                        };
                        types.insert(format!("{name}.{}", t.name.name), (name, used));
                    }
                    CommonsItem::Capability(c) => {
                        for op in &c.ops {
                            let mut used = words(src, &op.return_type);
                            used.extend(op.params.iter().flat_map(|p| words(src, &p.type_ref)));
                            let path = format!("{name}.{}.{}", c.name.name, op.name.name);
                            ops.insert(path, (name, used));
                        }
                    }
                    _ => {}
                }
            }
        }
        // A name in `bynk.cloudflare` is its own type, or one of `bynk`'s.
        let resolve = |unit: &str, word: &str| {
            [format!("{unit}.{word}"), format!("bynk.{word}")]
                .into_iter()
                .find(|path| types.contains_key(path))
        };
        let experimental = firstparty::experimental_items();
        let mut reached: BTreeMap<String, BTreeSet<Option<String>>> = BTreeMap::new();
        for (op, (unit, used)) in &ops {
            // The operation's gate: the experimental item it is or lies under.
            let gate = experimental
                .iter()
                .find(|item| firstparty::covers(item, op))
                .cloned();
            let mut todo: Vec<String> = used.iter().filter_map(|w| resolve(unit, w)).collect();
            let mut seen = BTreeSet::new();
            while let Some(path) = todo.pop() {
                if seen.insert(path.clone()) {
                    let (unit, used) = &types[&path];
                    todo.extend(used.iter().filter_map(|w| resolve(unit, w)));
                    reached.entry(path).or_default().insert(gate.clone());
                }
            }
        }

        let mut wrong = Vec::new();
        for path in types.keys() {
            // An item with a gate of its own, or behind a language feature's, has no operation to
            // follow: `bynk.Upstream`'s types, `from email`'s, `from tail`'s.
            let gates: BTreeSet<&str> = bynk_std::gates_of(path).into_iter().collect();
            let own = experimental.iter().any(|item| item == path);
            let language = gates
                .iter()
                .any(|gate| bynk_std::BUILTIN_EXPERIMENTAL.contains(gate));
            if own || language {
                continue;
            }
            let lowered = LOWERED.iter().find(|(t, _)| t == path).map(|(_, g)| *g);
            let want: BTreeSet<&str> = match (lowered, reached.get(path)) {
                (Some(gates), _) => gates.iter().copied().collect(),
                (None, None) if STABLE_UNREACHED.contains(&path.as_str()) => BTreeSet::new(),
                (None, None) => {
                    wrong.push(format!("`{path}`: no operation uses it; list it here"));
                    continue;
                }
                (None, Some(by)) if by.contains(&None) => BTreeSet::new(),
                (None, Some(by)) => by.iter().flatten().map(String::as_str).collect(),
            };
            let have: BTreeSet<&str> = gates.into_iter().filter(|g| g != path).collect();
            if have != want {
                wrong.push(format!(
                    "`{path}`: behind {have:?}, should be behind {want:?}"
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "`bynk_std::BUILTIN_GATED` disagrees with the first-party signatures:\n{}",
            wrong.join("\n")
        );
    }
}
