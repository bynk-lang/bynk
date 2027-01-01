//! The Bynk standard library's first-party sources, as data.
//!
//! The `bynk` conformance surface, the Bynk-written commons (`bynk.url`,
//! `bynk.ordering`, `bynk.locale`, `bynk.locale.types`, …) and the
//! `bynk.cloudflare` platform adapter ship with the compiler rather than being
//! authored by the user. This crate holds their `.bynk` sources, their
//! per-platform TypeScript bindings and the metadata the toolchain reads about
//! them, embedded with `include_str!`. It holds no logic: `bynk-check` parses and
//! injects these sources when a project `uses` or `consumes` them, and provides
//! each binding for the selected [`Platform`]. The `bynk` root namespace is
//! reserved (`bynk.namespace.reserved`) so user code can never collide with it.
//!
//! The sources live under `lib/`: the portable layers in `lib/core/` (with the
//! `bynk` surface's bindings in `lib/core/bindings/`) and the platform adapter in
//! `lib/cloudflare/`. Nothing in `lib/core/` depends on `lib/cloudflare/`, so the
//! platform layer can be split out later without renaming a unit.

// The README's `rust` examples are compiled (and, unless marked `no_run`, run)
// as doctests, so they cannot rot (#1645). `cfg(doctest)` keeps this item out of
// every build and out of the docs.rs front page, which the `//!` docs above own.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

/// The deploy platform — a selection axis distinct from the `--target
/// {bundle,workers}` emit mode (§6.2). It chooses which `bynk-<platform>.ts`
/// binding is linked for the `bynk` surface. v0.17 shipped `cloudflare`;
/// v0.18 adds `node`, making the axis observable (and giving v0.19's
/// platform-lock enforcement a second platform to fire against).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Platform {
    #[default]
    Cloudflare,
    Node,
    /// The browser (in-browser track, slice 1 — the REPL/playground host). A
    /// Tier-3 binding exposing the `bynk` surface over Web APIs, composed with
    /// `BuildTarget::Bundle` only (a browser cannot do the Workers wire model).
    Browser,
}

impl Platform {
    /// The output filename of this platform's `bynk` binding module.
    pub fn bynk_binding_filename(self) -> &'static str {
        match self {
            Platform::Cloudflare => "bynk-cloudflare.ts",
            Platform::Node => "bynk-node.ts",
            Platform::Browser => "bynk-browser.ts",
        }
    }

    /// The TypeScript source of this platform's `bynk` binding.
    pub fn bynk_binding_source(self) -> &'static str {
        match self {
            Platform::Cloudflare => BYNK_CLOUDFLARE_BINDING,
            Platform::Node => BYNK_NODE_BINDING,
            Platform::Browser => BYNK_BROWSER_BINDING,
        }
    }

    /// The platform's stable name (for the `--platform` flag and diagnostics).
    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Cloudflare => "cloudflare",
            Platform::Node => "node",
            Platform::Browser => "browser",
        }
    }
}

/// The unit name of the reserved first-party surface adapter.
pub const BYNK_UNIT: &str = "bynk";

/// The capabilities the env-free `bynk` surface exports (its `exports
/// capability { … }` line in `bynk.bynk`). First-party symbols live on
/// synthetic files and are excluded from the binding index, so the
/// unknown-name quick-fix (#852) offering `consumes bynk { … }` needs this
/// explicit list. Kept in sync with the adapter source by
/// `bynk_surface_capabilities_match_the_adapter`.
pub const BYNK_SURFACE_CAPABILITIES: &[&str] = &[
    "Clock",
    "Random",
    "Logger",
    "Fetch",
    "Secrets",
    "Locale",
    "Idempotency",
    "Events",
    "Upstream",
];

/// What reaches a first-party npm dependency (see [`FirstPartyNpm::reached_by`]),
/// by the construct that needs it, never by text in a source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// A context declares a service whose protocol is this one (`from email(…)`
    /// is `"email"`).
    ServiceProtocol(&'static str),
    /// A context declares an instance of this `bynk.cloudflare` capability
    /// (`capability Main = Postgres`, #3318), named by its base capability.
    CapabilityInstance(&'static str),
    /// The project's `bynk.toml` opts in to a test double that runs on it
    /// (`[test] postgres = "pglite"`, #3321). Decided on the manifest, not on
    /// any source: nothing in a program names a test double.
    TestPostgresDouble,
    /// A source unit `uses` this first-party unit (`uses bynk.html.rewriter`,
    /// #3519), named by its dotted name. Decided on the parsed `uses` clauses,
    /// so a comment or a string that spells the name reaches nothing.
    UsesUnit(&'static str),
}

/// A first-party npm dependency (ADR 0799 C, #3328): an npm package the
/// toolchain itself emits into `out/package.json` for a built-in binding.
///
/// It is **pinned to an exact version** (no range), so a toolchain release, not
/// an `npm install`, changes what runs. It needs no approval (ADR 0575
/// approves fetched code; this ships inside the toolchain the user already
/// trusts) and is never `approved` in `bynk.lock`, but it still appears in
/// `out/package.json` and as a `first-party` `[[npm]]` row, so it is visible.
/// An adapter in any other package that requires the same package stays under
/// ADR 0575 and must agree on the version (`bynk.requires.conflicting_range`).
///
/// A package enters a build when a runtime module that imports it is emitted
/// (`runtime_module`), not when a unit is consumed: an unrelated project never
/// carries it. Each binding added here is held to R-12 (`tsc --strict` over the
/// binding on its own) and R-16 (a security review) from the retired
/// standard-library track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstPartyNpm {
    pub package: &'static str,
    /// An exact version: `MAJOR.MINOR.PATCH`, no range operator.
    pub version: &'static str,
    /// The `@bynk/runtime` module (`__bynk_runtime/<name>.ts`) importing it.
    pub runtime_module: &'static str,
    /// What, in a project's own checked model, brings the package into a build.
    /// `bynk.lock`'s first-party row is written only for a project that reaches
    /// it, so a lock records what the project *could* bring into its build and not
    /// every pin the toolchain has. Data, so Hyperdrive H1 adds `postgres` with the
    /// variant for the capability that needs it.
    pub reached_by: Reach,
}

/// Every first-party npm dependency. Hyperdrive H1 (#3318) adds `postgres`
/// here. `bynk-emit`'s `first_party_pins_match_the_runtime` test holds each
/// pin to the version `@bynk/runtime`'s own `package.json` tests against.
pub const FIRST_PARTY_NPM: &[FirstPartyNpm] = &[
    // Inbound email (#3328): `email.ts` parses the raw message with it.
    FirstPartyNpm {
        package: "postal-mime",
        version: "4.3.0",
        runtime_module: "email",
        reached_by: Reach::ServiceProtocol("email"),
    },
    // Hyperdrive H1 (#3318): `postgres.ts` is the driver seam of `Postgres`,
    // handed to the binding by a Worker's compose, so only a Worker with a
    // `Postgres` instance carries the package. 4.1.1 (#3549) was the release that
    // fixed the Hyperdrive hang 4.1.0 introduced; the pin has followed the
    // runtime's package.json since (now 4.3.0). #3529 moved it from 3.4.5
    // (the version ADR 0799 A measured) to 4.0.0.
    FirstPartyNpm {
        package: "postgres",
        version: "4.3.0",
        runtime_module: "postgres",
        reached_by: Reach::CapabilityInstance("Postgres"),
    },
    // Hyperdrive H5 (#3322): `mysql.ts` is the driver seam of `MySql`, handed to
    // the binding by a Worker's compose, so only a Worker with a `MySql`
    // instance carries the package. Cloudflare's mysql2 guide needs 3.13.0 or
    // later (with `disableEval: true`); this is the newest release that was
    // more than a month old when H5 was cut.
    FirstPartyNpm {
        package: "mysql2",
        version: "3.27.0",
        runtime_module: "mysql",
        reached_by: Reach::CapabilityInstance("MySql"),
    },
    // HTMLRewriter (#3519, slice 1b, ADR 0808): `testing/htmlrewriter.ts` is the
    // engine a `bynk test` run rewrites with, since Node has no `HTMLRewriter`.
    // It is lol-html, the parser workerd runs, compiled to WASM. A Worker uses
    // workerd's own global, so only a test build emits the module, and only a
    // project that `uses bynk.html.rewriter` carries the package. The package is
    // old (2022) and has one maintainer; it is pinned exactly and never takes a
    // Dependabot update, and `html_rewriter_corpus.json`, run through this engine
    // and through workerd, is what keeps the two in agreement (ADR 0808 and the
    // slice 0 decision's probe).
    FirstPartyNpm {
        package: "html-rewriter-wasm",
        version: "0.4.1",
        runtime_module: "testing/htmlrewriter",
        reached_by: Reach::UsesUnit("bynk.html.rewriter"),
    },
    // Hyperdrive H4 (#3321): `pglite.ts` is the opt-in `Postgres` test double
    // (`[test] postgres = "pglite"`), so only a project that opts in carries
    // the package, and only into a test build: the harness is the one place
    // that references the module. ADR 0816's measurements ran against 0.5.16;
    // #4765 moved the pin to 0.6.0 (PostgreSQL 19), #4767 to 0.6.1 and #5415 to
    // 0.6.3, then 0.6.4 (the same server).
    FirstPartyNpm {
        package: "@electric-sql/pglite",
        version: "0.6.4",
        runtime_module: "testing/pglite",
        reached_by: Reach::TestPostgresDouble,
    },
];

/// The first-party npm dependencies a set of emitted runtime modules brings.
pub fn first_party_npm_for<'a>(
    modules: impl IntoIterator<Item = &'a str>,
) -> Vec<&'static FirstPartyNpm> {
    let modules: Vec<&str> = modules.into_iter().collect();
    FIRST_PARTY_NPM
        .iter()
        .filter(|d| modules.contains(&d.runtime_module))
        .collect()
}

/// Whether `version` is an exact `MAJOR.MINOR.PATCH` (with an optional
/// pre-release or build suffix), which is all a first-party pin may be.
pub fn is_exact_version(version: &str) -> bool {
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The unit name of the first-party Cloudflare platform adapter (v0.19,
/// decision 0026): inside the reserved `bynk.*` prefix, so no separate
/// reservation rule is needed. The surface unit `bynk` stays the portability
/// marker; `bynk.<platform>` units are the platform-locked ones.
pub const CLOUDFLARE_UNIT: &str = "bynk.cloudflare";

/// The fixed Worker binding name for the Kv namespace (decision C1, v0.19):
/// one namespace, one `[[kv_namespaces]]` stanza, one `env.KV` field.
pub const KV_BINDING_NAME: &str = "KV";

/// v0.18 decision 0021 / v0.19 decision 0025: which first-party provider
/// classes take the Worker `env` as a constructor argument, keyed by
/// (unit, provider class). `SecretsProvider` accepts an optional env with a
/// `globalThis` probe fallback; `WorkersKv` *requires* env on use — KV
/// namespaces exist only on the Worker `env`, never on `globalThis`.
///
/// A view over [`UNITS`]: each entry's [`Unit::env_providers`].
pub fn provider_takes_env(unit: &str, provider: &str) -> bool {
    self::unit(unit).is_some_and(|u| u.env_providers.contains(&provider))
}

/// v0.19 decision 0024: which first-party units are **platform-native** —
/// consuming one locks its deployment unit to the returned platform. This is
/// the metadata that drives effective-platform computation, `env` resource
/// typing, and `wrangler.toml` stanza derivation; no user-facing marker
/// syntax exists (additive later, when third-party platform adapters become
/// a goal).
///
/// A view over [`UNITS`]: each entry's [`Unit::platform`].
pub fn platform_of(unit: &str) -> Option<Platform> {
    self::unit(unit).and_then(|u| u.platform)
}

/// First-party commons that existed and were removed, each with what replaced it.
/// Read only to say so when a `uses` names one, so the compiler itself never names a
/// removed unit. A removed unit's `id_block` is never reused: [`REMOVED_ID_BLOCKS`] records them,
/// and a test holds the live units off them.
pub const REMOVED_UNITS: &[(&str, &str)] = &[
    (
        "bynk.list",
        "the `List` methods, such as `xs.map(f)`, `xs.filter(p)` and `xs.reverse()`",
    ),
    (
        "bynk.map",
        "the `Map` methods, such as `m.getOrElse(k, d)`, `m.contains(k)` and `m.values()`",
    ),
    (
        "bynk.set",
        "the `Set` methods, such as `a.union(b)`, `a.filter(p)` and `a.map(f)`",
    ),
    ("bynk.string", "`List[String]`'s `parts.join(sep)`"),
];

/// The `id_block`s of the removed units (`bynk.map` 2, `bynk.list` 3, `bynk.string` 4, `bynk.set` 9).
/// Emitted output and the parse cache depend on a block, so a new unit never takes one.
pub const REMOVED_ID_BLOCKS: &[u32] = &[2, 3, 4, 9];

/// A note for a `uses` of a removed first-party commons: what replaced it, and the fix that
/// rewrote its call sites on the last release that still had it.
pub fn removed_unit_note(name: &str) -> Option<String> {
    let (_, replacement) = REMOVED_UNITS.iter().find(|(n, _)| *n == name)?;
    Some(format!(
        "`{name}` is not part of the language; use {replacement}"
    ))
}

/// Inside the reserved `bynk.*` prefix; injected when `uses`-imported.
pub const URL_UNIT: &str = "bynk.url";

/// `bynk.url` (standard-library K2, #2594) — a `Url` record with RFC 3986
/// `parse`/`format` and query-string helpers, written in Bynk over the
/// `String` kernel. Only percent-encoding is kernel (`percentEncode`,
/// `percentDecode`): it needs a string's UTF-8 bytes. `Url` is a record here,
/// not a base type, because a base type's name is a lexer token, and `Url`
/// as a keyword would break every user `type Url`.
pub const BYNK_URL_SRC: &str = include_str!("../lib/core/bynk.url.bynk");

/// Inside the reserved `bynk.*` prefix; injected when `uses`-imported by
/// application code (a message-bundle commons, ADR 0272) — never directly by
/// the `bynk` adapter itself any more (see [`LOCALE_TYPES_UNIT`]).
pub const LOCALE_UNIT: &str = "bynk.locale";

/// `bynk.locale` — the bundle-free `render`/`renderArg` helpers and the
/// `message`/`withText`/`withWhole`/`withNum`/`withMoment` builder API
/// (slice 1: `render` formats `code` plus a deterministic sorted-by-key
/// rendering of `params`; no lookup, no locale-dependent behaviour). `uses
/// bynk.locale.types` for the types its own signatures name.
pub const BYNK_LOCALE_SRC: &str = include_str!("../lib/core/bynk.locale.bynk");

/// Inside the reserved `bynk.*` prefix; injected when `uses`-imported. Also
/// `uses`-imported by the `bynk` adapter itself, to give `capability Locale`'s
/// `current() -> Effect[LocaleTag]` a type to name (an adapter may `uses` a
/// commons; a commons cannot in turn reference an adapter). Split out of
/// `bynk.locale` (locale-negotiation-slice-2 follow-up, #886) specifically so
/// a context can reach `LocaleTag` without also pulling in `bynk.locale`'s
/// own `render` — which previously collided with a message-bundle commons's
/// own synthesised `render` (ADR 0272) the moment a context needed both.
pub const LOCALE_TYPES_UNIT: &str = "bynk.locale.types";

/// `bynk.locale.types` — `LocaleTag`, `MessageArg`, `Message`: a
/// dependency-free leaf (no `uses` of its own) so any consumer, including
/// the `bynk` adapter itself, can reach these types without also reaching
/// `bynk.locale`'s value-level API.
pub const BYNK_LOCALE_TYPES_SRC: &str = include_str!("../lib/core/bynk.locale.types.bynk");

/// Inside the reserved `bynk.*` prefix; reached implicitly by any unit that
/// mentions `compare`, `sortWith` or `Ordering` (#3955), as if it wrote
/// `uses bynk.ordering`.
pub const ORDERING_UNIT: &str = "bynk.ordering";

/// `bynk.validation` — the `ValidationRule` sum a `ValidationError` names the
/// failed rule with (`e.rule`), and the `Bound` its numeric arguments are (#3952).
/// Reached implicitly by a unit that names either type or reads `.rule`.
pub const VALIDATION_UNIT: &str = "bynk.validation";

/// `bynk.decode` — the `DecodeErrorKind` sum a `DecodeError` names why a decode failed
/// with (`e.kind`, #3976). Reached implicitly by a unit that names the type or reads `.kind`.
pub const DECODE_UNIT: &str = "bynk.decode";

/// #4231: a type every unit may name with no `uses`, and the first-party unit
/// that declares it. A unit reaches `unit` as if it wrote `uses <unit>` when its
/// source mentions the type's name or one of `triggers` (a method the type
/// comes from, written with its leading `.`), unless the unit declares a type of
/// that name itself. The one registration point: resolution, rebranding and the
/// bare-variant rule read this table, so a new compiler-known sum is one row
/// here and its unit.
///
/// A row must be a plain sum with no invariant and no brand: every context
/// constructs it directly, because a prelude type is exempt from the per-context
/// rebrand that would otherwise hide its constructors.
pub struct PreludeType {
    /// The type's name, as a unit writes it.
    pub name: &'static str,
    /// The first-party commons that declares it.
    pub unit: &'static str,
    /// Spellings other than the name whose presence also makes the unit reachable.
    pub triggers: &'static [&'static str],
}

/// Every prelude type. `Ordering` is what `compare` and `sortWith` answer (#3955).
pub const PRELUDE_TYPES: &[PreludeType] = &[
    PreludeType {
        name: "Ordering",
        unit: ORDERING_UNIT,
        triggers: &[".compare", ".sortWith"],
    },
    // #3952: what a `ValidationError` says failed. `e.rule` yields one.
    PreludeType {
        name: "ValidationRule",
        unit: VALIDATION_UNIT,
        triggers: &[".rule"],
    },
    PreludeType {
        name: "Bound",
        unit: VALIDATION_UNIT,
        triggers: &[],
    },
    // #3976: why a decode failed. `e.kind` on a `DecodeError` yields one.
    PreludeType {
        name: "DecodeErrorKind",
        unit: DECODE_UNIT,
        triggers: &[".kind"],
    },
];

/// `bynk.ordering` — the `Ordering` enum (`Less`, `Equal`, `Greater`) that
/// `compare` and `sortWith` use, with `then` and `reverse`.
pub const BYNK_ORDERING_SRC: &str = include_str!("../lib/core/bynk.ordering.bynk");

/// Inside the reserved `bynk.*` prefix; injected when `uses`-imported.
pub const HTML_UNIT: &str = "bynk.html";

/// `bynk.html` (#3924) — `escapeText` and `escapeAttr`, the two HTML escapes by context, pure and
/// available on every target, written in Bynk over `String.replace`.
pub const BYNK_HTML_SRC: &str = include_str!("../lib/core/bynk.html.bynk");

/// Inside the reserved `bynk.*` prefix; injected when `uses`-imported.
pub const HTML_REWRITER_UNIT: &str = "bynk.html.rewriter";

/// `bynk.html.rewriter` (#3519) — the rewriter's model: `Edit`, `Rule` and `HtmlRewriter`, plain
/// data a service builds to rewrite markup it did not make. Its own unit, so only a project that
/// uses it emits it. Experimental.
pub const BYNK_HTML_REWRITER_SRC: &str = include_str!("../lib/core/bynk.html.rewriter.bynk");

/// Inside the reserved `bynk.*` prefix; injected when `uses`-imported.
pub const RANGE_UNIT: &str = "bynk.range";

/// `bynk.range` (#4466) — `ifRangeHolds`, whether a `Range` request may be answered with the part
/// given its `If-Range` header, pure and available on every target, written in Bynk.
pub const BYNK_RANGE_SRC: &str = include_str!("../lib/core/bynk.range.bynk");

/// `bynk.validation` — `ValidationRule` and `Bound`.
pub const BYNK_VALIDATION_SRC: &str = include_str!("../lib/core/bynk.validation.bynk");

/// `bynk.decode` — `DecodeErrorKind`.
pub const BYNK_DECODE_SRC: &str = include_str!("../lib/core/bynk.decode.bynk");

/// The reserved `bynk` conformance-surface adapter (env-free core). It has no
/// `binding` clause — the toolchain supplies one per platform (see
/// [`Platform::bynk_binding_source`]).
pub const BYNK_ADAPTER_SRC: &str = include_str!("../lib/core/bynk.bynk");

/// The Cloudflare binding for the `bynk` surface. Implements the canonical
/// provider symbols against the platform host API. The refined `Uuid` is built
/// through its emitted validating `.of` constructor (§4.4), treating the
/// unreachable `Err` as a bug rather than trusting the value away.
const BYNK_CLOUDFLARE_BINDING: &str = include_str!("../lib/core/bindings/bynk-cloudflare.ts");

/// The Node (≥ the toolchain's `NODE_MAJOR_FLOOR`, in `bynk-emit`) binding for
/// the `bynk` surface (v0.18). Deliberately
/// near-identical to the cloudflare binding: `Date.now`, the global
/// `crypto`/`fetch`, and `console` are the same host API on both runtimes —
/// which is exactly the ambient-surface portability claim (spec §4.2). The
/// `SecretsProvider` reads `process.env` through the same `globalThis` probe
/// (never bare `process`, which would demand @types/node at the tsc gate).
const BYNK_NODE_BINDING: &str = include_str!("../lib/core/bindings/bynk-node.ts");

/// The Browser binding for the `bynk` surface (in-browser track, slice 1). Tier-3:
/// the same capability surface over Web APIs. `Clock`/`Random`/`Logger` are
/// byte-identical to the Node binding (`Date.now`, Web Crypto `crypto.randomUUID`,
/// `console` — all Web standards); the two substitutions are the playground safety
/// boundary — `Fetch` is **withheld** (throws; no outbound egress from the
/// playground origin) and `Secrets` is **unavailable** (throws; a browser has no
/// secret store), both failing loudly rather than silently degrading.
const BYNK_BROWSER_BINDING: &str = include_str!("../lib/core/bindings/bynk-browser.ts");

/// The first-party Cloudflare platform adapter (v0.19): the platform's real
/// infrastructure capabilities, as they are — no portable intersection
/// (decision 0016). The v0.19 surface was the minimal, collection-free `Kv`
/// (decision 0023); v0.23 adds the `list` drain and `putTtl` (0050/0051);
/// structured values are v0.22-codec composition, and `Queue` remains its
/// own future increment. Like the `bynk` surface it has no `binding`
/// clause — the toolchain supplies the binding.
pub const CLOUDFLARE_ADAPTER_SRC: &str = include_str!("../lib/cloudflare/bynk.cloudflare.bynk");

/// Every first-party `.bynk` source, paired with its unit name — the single
/// list every consumer iterates: hover (`describe_firstparty_symbol`),
/// completion (`EMBEDDED_UNITS`), and the parse guard
/// (`every_first_party_source_parses`). Before this list each consumer kept its
/// own hand-maintained copy, and `bynk.locale`/`bynk.locale.types` were added to
/// none of them — so the whole locale surface hovered as nothing and was absent
/// from completion (#901).
///
/// A view over [`UNITS`], in its order, which is observable: hover takes the
/// first source declaring a name, and completion lists units in this order. The
/// `firstparty_sources_cover_every_src_const` drift guard
/// (`bynk-tests/tests/firstparty_sources.rs`) fails if a `*_SRC` const is left out of
/// [`UNITS`].
pub const FIRSTPARTY_SOURCES: &[(&str, &str)] = &SOURCES;

/// [`FIRSTPARTY_SOURCES`]' backing array, built from [`UNITS`] at compile time.
const SOURCES: [(&str, &str); UNITS.len()] = {
    let mut out = [("", ""); UNITS.len()];
    let mut i = 0;
    while i < UNITS.len() {
        out[i] = (UNITS[i].name, UNITS[i].source);
        i += 1;
    }
    out
};

/// The output path of the Cloudflare platform adapter's binding module,
/// beside the adapter's emitted `bynk/cloudflare.ts` (distinct from the
/// `bynk` *surface*'s per-platform `bynk-cloudflare.ts`).
pub const CLOUDFLARE_BINDING_FILENAME: &str = "bynk/cloudflare.binding.ts";

/// The Cloudflare platform adapter's binding. `WorkersKv` reads the Worker
/// `env` explicitly (decision 0025): KV namespaces exist only on `env` —
/// there is no `globalThis` path — so a missing binding is a clear runtime
/// error rather than a silent fallback.
const CLOUDFLARE_BINDING: &str = include_str!("../lib/cloudflare/cloudflare.binding.ts");

/// The toolchain-supplied binding for the Cloudflare platform adapter.
pub fn cloudflare_binding_source() -> &'static str {
    CLOUDFLARE_BINDING
}

/// The unit name of the first-party cryptography adapter (standard-library K4,
/// D5/D6): a flat sibling of `bynk`, platform-free, with a binding per platform.
pub const CRYPTO_UNIT: &str = "bynk.crypto";

/// `bynk.crypto` — digests, HMAC, constant-time comparison, and signing and
/// verification with imported keys, as `Effect`s over Web Crypto.
pub const BYNK_CRYPTO_SRC: &str = include_str!("../lib/crypto/bynk.crypto.bynk");

/// The Cloudflare Workers binding for `bynk.crypto`. The three differ only where
/// the platforms do: the constant-time comparison primitive.
const CRYPTO_CLOUDFLARE_BINDING: &str = include_str!("../lib/crypto/crypto-cloudflare.binding.ts");

/// The Node binding for `bynk.crypto`.
const CRYPTO_NODE_BINDING: &str = include_str!("../lib/crypto/crypto-node.binding.ts");

/// The browser binding for `bynk.crypto`. Web Crypto exists only in a secure
/// context (R14.5): outside one it throws, loudly, rather than degrade.
const CRYPTO_BROWSER_BINDING: &str = include_str!("../lib/crypto/crypto-browser.binding.ts");

/// The unit name of the toolchain's test-support adapter (#3458): an in-memory
/// store whose reads are typed, which exercises the call-site decode of a
/// first-party capability reply. Experimental and not part of the language.
pub const TESTING_UNIT: &str = "bynk.testing";

/// `bynk.testing`, the typed-read test support. Compiled in only with the
/// `test-support` feature, which the toolchain's own test corpus enables: a
/// released toolchain does not contain the unit.
#[cfg(feature = "test-support")]
pub const BYNK_TESTING_SRC: &str = include_str!("../lib/testing/bynk.testing.bynk");

/// The output path of `bynk.testing`'s binding, beside its emitted `bynk/testing.ts`.
pub const TESTING_BINDING_FILENAME: &str = "bynk/testing.binding.ts";

/// The binding for `bynk.testing`: platform-free, an in-memory map.
#[cfg(feature = "test-support")]
const TESTING_BINDING: &str = include_str!("../lib/testing/testing.binding.ts");

/// The opaque key types `bynk.crypto` exports. A value of one holds a
/// non-extractable platform key, so it is never stored, persisted, logged or
/// sent (`bynk.types.key_at_boundary`), as a `Stream` is not. The checker finds
/// them by the unit's reserved span file, so a user type of the same name is not
/// mistaken for one.
pub const CRYPTO_KEY_TYPES: &[&str] = &["CipherKey", "SigningKey", "VerifyKey"];

/// What a first-party unit is, and so how a project brings it in: an adapter is
/// injected when a unit `consumes` it, a commons when a unit `uses` it. Local to
/// this crate, which has no dependencies; `bynk-check` maps it onto its own
/// unit kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitKind {
    Adapter,
    Commons,
}

/// The TypeScript binding the toolchain supplies for a first-party unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    /// A commons: Bynk-written, so nothing to bind.
    None,
    /// One binding per [`Platform`] ([`Platform::bynk_binding_filename`] and
    /// [`Platform::bynk_binding_source`]): the portable `bynk` surface.
    PerPlatform,
    /// A single binding, for a platform-native adapter that runs only on its own
    /// platform (the platform lock rejects every other `--platform`).
    Fixed {
        filename: &'static str,
        source: &'static str,
    },
    /// One binding file per [`Platform`], each with its own name and source, for a
    /// platform-free unit whose binding differs where the platforms do
    /// (`bynk.crypto`). [`Binding::PerPlatform`] stays the `bynk` surface's.
    PerPlatformFiles {
        cloudflare: (&'static str, &'static str),
        node: (&'static str, &'static str),
        browser: (&'static str, &'static str),
    },
}

/// One first-party unit, as data (standard-library track, S1 #1945). Adding a
/// unit to the standard library is an entry in [`UNITS`] plus its files; the
/// checker's injection reads this table and needs no change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unit {
    /// The unit's dotted name, inside the reserved `bynk.*` prefix.
    pub name: &'static str,
    /// Whether a project `consumes` it (an adapter) or `uses` it (a commons).
    pub kind: UnitKind,
    /// The synthetic path the injected unit is parsed under. Diagnostics and
    /// emission name the unit by it, so it never changes.
    pub identity_path: &'static str,
    /// The unit's `.bynk` source.
    pub source: &'static str,
    /// The binding the toolchain supplies for it.
    pub binding: Binding,
    /// Its permanent `ExprId` block: the checker parses it at
    /// `FIRSTPARTY_ID_BASE + id_block * FIRSTPARTY_ID_BLOCK`, and injects units
    /// in ascending `id_block` order. A block is never reused or moved, so ids
    /// and injection order stay stable as units are added; a new unit takes the
    /// next free block.
    pub id_block: u32,
    /// The platform that consuming it locks a deployment unit to (decision
    /// 0024), if it is platform-native.
    pub platform: Option<Platform>,
    /// The provider classes whose constructor takes the Worker `env` (decisions
    /// 0021/0025).
    pub env_providers: &'static [&'static str],
    /// The unit's stability (track D2, S3 #1963): a stable item is under the
    /// 1.0 promise, an experimental one carries none and needs an explicit
    /// `[unstable] allow` to use. Required, so no entry is added without a
    /// choice.
    pub stability: Stability,
    /// Items inside a stable unit that are experimental, as paths relative to
    /// the unit: an exported item (`"Kv"`) or a capability operation
    /// (`"Kv.list"`). An experimental item makes its operations experimental.
    pub experimental: &'static [&'static str],
    /// The exported enums that may gain variants in a minor release, so a
    /// `match` covering one needs a wildcard (track §11 Q5).
    pub extensible: &'static [&'static str],
    /// The capabilities a context may declare named instances of with
    /// `capability Sessions = Kv` (S4a, #1966): each its own platform resource.
    /// A capability not listed (Workers AI's single `[ai]` binding, say) has no
    /// instances.
    pub instantiable: &'static [Instantiable],
    /// The capabilities bound once per Worker (#3300, track D3 rule 2): used
    /// bare (`given Version`), never derived (`capability V = Version` is
    /// `bynk.capability.base_not_instantiable`, as for any capability not in
    /// [`Unit::instantiable`]), and bound only in a Worker whose closure
    /// reaches one.
    pub singletons: &'static [Singleton],
}

/// A platform capability with exactly one binding per Worker (#3300): Version
/// metadata's `[version_metadata]` and Workers AI's `[ai]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Singleton {
    /// The capability's name in its unit (`Version`).
    pub capability: &'static str,
    /// Its fixed Worker binding name, the one `env` field its provider reads.
    pub binding: &'static str,
    /// The `wrangler.toml` table that declares it (`version_metadata`), a
    /// plain table holding only `binding`.
    pub wrangler_table: &'static str,
}

/// A capability a context may declare instances of (S4a, #1966, track D3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instantiable {
    /// The capability's name in its unit (`Kv`).
    pub capability: &'static str,
    /// The prefix of each instance's Worker binding name: `KV` makes
    /// `capability Sessions = Kv` bind as `KV_SESSIONS`.
    pub binding_prefix: &'static str,
    /// The creation options (`@name(…)`) an instance may carry, each with the
    /// one literal its value is (standard-library P3, #2342: `@worker("…")`
    /// takes a string, `@limit(100)` an `Int`, `@period(60.seconds)` a
    /// `Duration`); any other is refused. Empty when the kind takes none yet.
    pub options: &'static [(&'static str, OptionKind)],
    /// The options every instance must carry (interop I5, #1972): a
    /// `Service` names the Worker it reaches, so it has no default. A subset
    /// of [`Instantiable::options`].
    pub required: &'static [&'static str],
    /// Whether the base capability is usable bare, through `given Kv`, as
    /// well as through instances. `false` for a kind whose every use needs an
    /// option: a bare `Service` would name no Worker.
    pub bare: bool,
    /// Whether the resource behind an instance belongs to the account, not to
    /// the build (#3301, track D3): `bynk deploy` *links* to it (finds it,
    /// records what it found, and fails when it is missing) and never creates
    /// it. `StoredSecret` is the first such kind; a foreign `Service` Worker
    /// behaves the same by its own code until it moves onto this flag.
    pub linked: bool,
}

impl Instantiable {
    /// The kind of literal option `name` takes, or `None` when it is not one
    /// of this kind's options.
    pub fn option_kind(&self, name: &str) -> Option<OptionKind> {
        self.options
            .iter()
            .find(|(o, _)| *o == name)
            .map(|(_, k)| *k)
    }

    /// The names of this kind's options, in declaration order.
    pub fn option_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.options.iter().map(|(o, _)| *o)
    }
}

/// The literal an instance option takes (standard-library P3, #2342).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    /// A string literal: `@worker("legacy-billing")`.
    Str,
    /// A positive `Int` literal: `@limit(100)`.
    PositiveInt,
    /// A `Duration` literal: `@period(60.seconds)`.
    Duration,
    /// A list literal of string literals: `@allowedSenders(["a@b.example"])`
    /// (#3302).
    StrList,
    /// A type's name, written `by: Name`: `@instances(by: TenantId)` (#4112).
    Type,
    /// A `Bool` literal: `@forwardedFor(false)` (#3752).
    Bool,
    /// One of a few bare words: `@tls(on)`, `@tls(starttls)`, `@tls(off)` (#3518). The words an
    /// option takes are [`TCP_TLS_MODES`].
    Word,
}

/// The Worker binding prefix of a `Service` instance (interop I5, #1972):
/// `capability Billing = Service @worker("legacy-billing")` binds as
/// `SERVICE_BILLING`, a `[[services]]` entry naming `legacy-billing`.
pub const SERVICE_BINDING_PREFIX: &str = "SERVICE";

/// The option of a `Service` instance that names the Worker it reaches.
/// `worker`, not D4's `service`: `service` is a keyword, so `@service(…)`
/// does not parse, and widening the annotation grammar is language work
/// (ADR 0023).
pub const SERVICE_WORKER_OPTION: &str = "worker";

/// The Worker binding prefix of an `R2` instance (standard-library P5,
/// #2323): `capability Archives = R2` binds as `R2_ARCHIVES`, an
/// `[[r2_buckets]]` entry.
pub const R2_BINDING_PREFIX: &str = "R2";

/// The one creation option of an `R2` instance: the bucket's jurisdiction.
pub const JURISDICTION_OPTION: &str = "jurisdiction";

/// The jurisdictions a resource may be pinned to, as `@jurisdiction(…)` takes them: an `R2`
/// bucket (`wrangler r2 bucket create --jurisdiction`), a `D1` database and an agent's Durable
/// Object namespace (`namespace.jurisdiction(…)`) all take the same three (#3819, #3820).
/// Cloudflare lists `eu`, `fedramp` and `us` for each of the three.
pub const JURISDICTIONS: &[&str] = &["eu", "fedramp", "us"];

/// Whether `text` names a jurisdiction (the shared check of `R2`, `D1` and `agent`).
pub fn is_jurisdiction(text: &str) -> bool {
    JURISDICTIONS.contains(&text)
}

/// The note every invalid `@jurisdiction` carries: `the jurisdictions are "eu", "fedramp" and "us"`.
pub fn jurisdictions_note() -> String {
    let quoted: Vec<String> = JURISDICTIONS.iter().map(|j| format!("`\"{j}\"`")).collect();
    match quoted.split_last() {
        Some((last, rest)) if !rest.is_empty() => {
            format!("the jurisdictions are {} and {last}", rest.join(", "))
        }
        _ => format!("the jurisdictions are {}", quoted.join(" and ")),
    }
}

/// The Worker binding prefix of a `RateLimit` instance (standard-library P3,
/// #2342): `capability LoginLimit = RateLimit @limit(100) @period(60.seconds)`
/// binds as `RATELIMIT_LOGIN_LIMIT`, a `[[ratelimits]]` entry.
pub const RATELIMIT_BINDING_PREFIX: &str = "RATELIMIT";

/// A `RateLimit` instance's count: the calls per key allowed in one period.
pub const RATELIMIT_LIMIT_OPTION: &str = "limit";

/// A `RateLimit` instance's window.
pub const RATELIMIT_PERIOD_OPTION: &str = "period";

/// The windows the Workers Rate Limiting binding offers, in seconds.
pub const RATELIMIT_PERIODS: &[i64] = &[10, 60];

/// The Worker binding prefix of a `Queue` instance (standard-library P2,
/// #2578): `capability OrderEvents = Queue @name("order-events")` binds as
/// `QUEUE_ORDER_EVENTS`, a `[[queues.producers]]` entry.
pub const QUEUE_BINDING_PREFIX: &str = "QUEUE";

/// The option of a `Queue` instance that names the queue it sends to.
/// `name`, not the track's `queue`: `queue` is a keyword, so `@queue(…)` does
/// not parse (as `Service`'s `@worker`, ADR 0023).
pub const QUEUE_NAME_OPTION: &str = "name";

/// The Worker binding prefix of an `Analytics` instance (standard-library
/// P3b, #2582): `capability Signups = Analytics` binds as
/// `ANALYTICS_SIGNUPS`, an `[[analytics_engine_datasets]]` entry. It takes no
/// options: `bynk deploy` derives the dataset's name (track A12).
pub const ANALYTICS_BINDING_PREFIX: &str = "ANALYTICS";

/// The Worker binding prefix of a `D1` instance (standard-library P4a,
/// #2602): `capability Orders = D1` binds as `D1_ORDERS`, a
/// `[[d1_databases]]` entry whose `database_id` `bynk deploy` mints.
pub const D1_BINDING_PREFIX: &str = "D1";

/// The Worker binding prefix of a `StoredSecret` instance (#3301):
/// `capability StripeKey = StoredSecret @store("payments") @secret("stripe-live")`
/// binds as `SECRET_STRIPE_KEY`, a `[[secrets_store_secrets]]` entry.
pub const STORED_SECRET_BINDING_PREFIX: &str = "SECRET";

/// The option of a `StoredSecret` instance that names its Secrets Store, by
/// the name the account gives it; `bynk deploy` resolves the id (#3301
/// Decision C), so an id never appears in source.
pub const STORED_SECRET_STORE_OPTION: &str = "store";

/// The option of a `StoredSecret` instance that names the secret in its store.
pub const STORED_SECRET_SECRET_OPTION: &str = "secret";

/// The Worker binding prefix of an `AiSearch` instance (#3480):
/// `capability Kb = AiSearch @instance("support-docs")` binds as
/// `AI_SEARCH_KB`, an `[[ai_search]]` entry.
pub const AI_SEARCH_BINDING_PREFIX: &str = "AI_SEARCH";

/// The option of an `AiSearch` instance that names the instance, by the name
/// the account gives it. It is used as written in every environment, and
/// `bynk deploy` links to it and never creates it (#3480 Decisions A and B).
pub const AI_SEARCH_INSTANCE_OPTION: &str = "instance";

/// The Worker binding prefix of an `MtlsCertificate` instance (#3513 A):
/// `capability Backend = MtlsCertificate @certificate("acme-client")` binds as
/// `MTLS_BACKEND`, an `[[mtls_certificates]]` entry.
pub const MTLS_BINDING_PREFIX: &str = "MTLS";

/// The option of an `MtlsCertificate` instance that names the account's client
/// certificate, by the name it was uploaded under. It is used as written in every
/// environment, and `bynk deploy` links to it and never uploads it: a certificate's
/// private key never passes through Bynk (#3513 A Decisions A1 and A2).
pub const MTLS_CERTIFICATE_OPTION: &str = "certificate";

/// The Worker binding prefix of an `Email` instance (#3302):
/// `capability Mail = Email @allowedSenders(["orders@shop.example"])` binds as
/// `EMAIL_MAIL`, a `[[send_email]]` entry (keyed by `name`).
pub const EMAIL_BINDING_PREFIX: &str = "EMAIL";

/// The Worker binding prefix of a `Postgres` instance (Hyperdrive H1, #3318,
/// ADR 0799 D): `capability Main = Postgres` binds as `HYPERDRIVE_MAIN`, a
/// `[[hyperdrive]]` entry whose `id` `bynk deploy` makes or adopts (#3319).
pub const POSTGRES_BINDING_PREFIX: &str = "HYPERDRIVE";

/// The Worker binding prefix of a `MySql` instance (Hyperdrive H5, #3322, ADR
/// 0799 D): the same as `Postgres`'s, since both are a `[[hyperdrive]]` entry
/// and the deploy path is one. `capability Legacy = MySql` binds as
/// `HYPERDRIVE_LEGACY`.
pub const MYSQL_BINDING_PREFIX: &str = POSTGRES_BINDING_PREFIX;

/// The one option of a `MySql` instance: the TLS mode of the connection from
/// Hyperdrive to the database (#3322, DECISION B).
pub const MYSQL_TLS_OPTION: &str = "tls";

/// The TLS modes `@tls("…")` takes, each with the `sslmode` Cloudflare's
/// Hyperdrive API spells it as. `required` is the default and needs no CA
/// certificate; the two `verify` modes check the server's certificate against a
/// CA certificate the account holds.
pub const MYSQL_TLS_MODES: &[(&str, &str)] = &[
    ("required", "REQUIRED"),
    ("verify-ca", "VERIFY_CA"),
    ("verify-identity", "VERIFY_IDENTITY"),
];

/// The option of an `Email` instance that pins every message to one recipient
/// (`destination_address`).
pub const EMAIL_TO_OPTION: &str = "to";

/// The option of an `Email` instance that lists the recipients it may send to
/// (`allowed_destination_addresses`).
pub const EMAIL_ALLOWED_RECIPIENTS_OPTION: &str = "allowedRecipients";

/// The option of an `Email` instance that lists the senders it may send as
/// (`allowed_sender_addresses`); `bynk deploy` checks each address's domain is
/// verified for sending on the account (#3302 Decision D).
pub const EMAIL_ALLOWED_SENDERS_OPTION: &str = "allowedSenders";

/// The Worker binding prefix of a `Vectorize` instance (#3479): `capability
/// Docs = Vectorize @dimensions(768) @metric("cosine")` binds as
/// `VECTORIZE_DOCS`, a `[[vectorize]]` entry naming the index.
pub const VECTORIZE_BINDING_PREFIX: &str = "VECTORIZE";

/// A `Vectorize` instance's vector length. Fixed when the index is created
/// and never changeable after, so the declaration states it (#3479 A).
pub const VECTORIZE_DIMENSIONS_OPTION: &str = "dimensions";

/// A `Vectorize` instance's distance metric, one of [`VECTORIZE_METRICS`].
pub const VECTORIZE_METRIC_OPTION: &str = "metric";

/// The metadata properties of a `Vectorize` instance a query may filter on,
/// each written `name:type` (#3479 C).
pub const VECTORIZE_INDEXED_OPTION: &str = "indexed";

/// The distance metrics an index is created with.
pub const VECTORIZE_METRICS: &[&str] = &["cosine", "euclidean", "dot-product"];

/// The types a metadata index holds.
pub const VECTORIZE_INDEXED_TYPES: &[&str] = &["string", "number", "boolean"];

/// The most metadata indexes one index carries.
pub const VECTORIZE_MAX_INDEXED: usize = 10;

/// The fewest dimensions a Cloudflare Vectorize index accepts: creating one with
/// fewer fails with `Dimensions must be in range: [32, 1536]`. `@dimensions`
/// below it is refused at compile time, so the failure is not left for a deploy.
pub const VECTORIZE_MIN_DIMENSIONS: i64 = 32;

/// The most dimensions a Cloudflare Vectorize vector can have (its published
/// limit); `@dimensions` above it is refused at compile time.
pub const VECTORIZE_MAX_DIMENSIONS: i64 = 1536;

/// The Worker binding prefix of a `Container` instance (#3477): `capability
/// Renderer = Container @build("containers/renderer") @port(8080)` binds as
/// `CONTAINER_RENDERER`, a Durable Object namespace whose class (derived from
/// the capability's name) runs the container.
pub const CONTAINER_BINDING_PREFIX: &str = "CONTAINER";

/// A `Container` instance's build context: a project-relative directory that
/// holds a `Dockerfile` (#3477 B).
pub const CONTAINER_BUILD_OPTION: &str = "build";

/// The one TCP port the container's HTTP server listens on (#3477 D).
pub const CONTAINER_PORT_OPTION: &str = "port";

/// How long an idle container runs before the platform stops it, applied with
/// `setInactivityTimeout` on every start (#3477 E).
pub const CONTAINER_SLEEP_AFTER_OPTION: &str = "sleepAfter";

/// The instance type the container starts with, one of
/// [`CONTAINER_INSTANCE_TYPES`], passed as `instance` to `start()` (#3477 E).
pub const CONTAINER_INSTANCE_TYPE_OPTION: &str = "instanceType";

/// The names of the Worker secrets passed to the container's process at start
/// (#3477 J).
pub const CONTAINER_FORWARD_OPTION: &str = "forward";

/// The type that names a container's instances (#4112): `@instances(by: TenantId)` makes `send`,
/// `receiveBytes` and `sendBytes` take a `TenantId` where they take a `String`, so the key's
/// constructor is where an author bounds the set of names.
pub const CONTAINER_INSTANCES_OPTION: &str = "instances";

/// The instance types a `Container` can start with under the `durable_object`
/// scheduling policy. There is no `basic` under it.
pub const CONTAINER_INSTANCE_TYPES: &[&str] = &[
    "lite",
    "standard-1",
    "standard-2",
    "standard-3",
    "standard-4",
];

/// The longest inactivity timeout the platform accepts, in seconds (6 hours).
pub const CONTAINER_MAX_SLEEP_AFTER_SECONDS: i64 = 6 * 60 * 60;

/// The most Worker secrets one container forwards.
pub const CONTAINER_MAX_FORWARD: usize = 32;

/// The Worker binding of the `Version` capability (#3300): Cloudflare's
/// Version metadata binding, `[version_metadata] binding = "CF_VERSION_METADATA"`,
/// the name Cloudflare's own documentation uses.
pub const VERSION_BINDING_NAME: &str = "CF_VERSION_METADATA";

/// The Worker binding of the `Ai` capability (#3478): Workers AI's binding,
/// `[ai] binding = "AI"`, the name Cloudflare's own documentation uses.
pub const AI_BINDING_NAME: &str = "AI";

/// The Worker binding of the `Images` capability (#3515): Cloudflare Images'
/// binding, `[images] binding = "IMAGES"`, the name Cloudflare's own
/// documentation uses.
pub const IMAGES_BINDING_NAME: &str = "IMAGES";
/// The Worker binding of the `AnalyticsSql` capability (#3513 B): Cloudflare's Analytics SQL
/// binding, `[analytics] binding = "CF_ANALYTICS_SQL"`. Cloudflare's own documentation names it
/// `ANALYTICS_SQL`; the `CF_` prefix keeps it clear of an `Analytics` instance's binding
/// (`capability Sql = Analytics` would bind as `ANALYTICS_SQL`).
pub const ANALYTICS_SQL_BINDING_NAME: &str = "CF_ANALYTICS_SQL";

/// The prefix an `EdgeCache` instance's binding name would carry (first-party
/// registry L7, #2414). Workers Cache is a Worker-wide `[cache]` setting with
/// no `env` binding, so the name is never emitted: the instance is built from
/// the entry's `ctx` instead.
pub const EDGE_CACHE_BINDING_PREFIX: &str = "EDGE_CACHE";

/// The prefix of a `Tcp` instance's name (#3518). It reaches its destination with
/// `connect()` from `cloudflare:sockets`, which needs no binding, so the name is never emitted as
/// a Worker binding.
pub const TCP_BINDING_PREFIX: &str = "TCP";

/// The host a `Tcp` instance connects to (`@host("cache.example")`, or a `String` constant, which
/// may be `env(NAME)`): fixed at the declaration, never computed from a request.
pub const TCP_HOST_OPTION: &str = "host";

/// The port a `Tcp` instance connects to (`@port(6379)`).
pub const TCP_PORT_OPTION: &str = "port";

/// Whether a `Tcp` instance's connections are TLS (`@tls(on)`, the default), upgraded in place
/// (`@tls(starttls)`) or plaintext (`@tls(off)`, which needs `@cleartext("reason")`).
pub const TCP_TLS_OPTION: &str = "tls";

/// How long a `Tcp` instance waits to connect and for each read (`@timeout(2.seconds)`).
pub const TCP_TIMEOUT_OPTION: &str = "timeout";

/// Why a `Tcp` instance is plaintext (`@cleartext("reason")`), as `Html.unsafe(markup, reason)`
/// takes one.
pub const TCP_CLEARTEXT_OPTION: &str = "cleartext";

/// The values `@tls` takes.
pub const TCP_TLS_MODES: &[&str] = &["on", "starttls", "off"];

/// A `Tcp` instance's `@timeout` when it names none, in seconds. The read timeout is mandatory: a
/// `startTls()` against a server that does not speak TLS hangs rather than fails, so an unbounded
/// read would never fail closed.
pub const TCP_DEFAULT_TIMEOUT_SECS: i64 = 10;

/// The longest `@timeout` a `Tcp` instance may name, in seconds.
pub const TCP_MAX_TIMEOUT_SECS: i64 = 120;

/// The capability operations whose signature may carry a function type, as `(capability, op)`.
///
/// **This is the only place a closure crosses a capability boundary.** Every other capability
/// operation refuses a function type in its signature (`bynk.types.function_at_boundary`), because
/// its arguments must serialise. A scoped operation runs the closure inside the call and the
/// closure never outlives it. Adding an entry needs a ruling: it is what lets a closure reach code
/// the checker cannot see into, so the value the operation hands the closure must itself be unable
/// to leave it (`bynk.tcp.connection_escapes` is that rule for `Tcp`).
pub const SCOPED_CLOSURE_OPS: &[(&str, &str)] = &[("Tcp", "withConnection")];

/// The types the [`SCOPED_CLOSURE_OPS`] hand their closures: values that are valid only until the
/// closure returns (#5400). The checker refuses to pass an opaque value (an effect, a function, a
/// stream) to a function while one of these is in scope, because the function could run it after
/// the scope has ended; a test below keeps this list in step with the operations'
/// signatures in the adapter.
pub const SCOPED_RESOURCE_TYPES: &[&str] = &["TlsConn", "TcpConn"];

/// #3752 (D13): the prefix of an `Upstream` instance's name. It reaches its
/// origin with `fetch`, so no Worker binding is emitted for it.
pub const UPSTREAM_BINDING_PREFIX: &str = "UPSTREAM";

/// The origin an `Upstream` instance forwards to (`@origin("https://…")`).
pub const UPSTREAM_ORIGIN_OPTION: &str = "origin";

/// How long an `Upstream` instance waits for a response head (`@timeout(30.seconds)`).
pub const UPSTREAM_TIMEOUT_OPTION: &str = "timeout";

/// #3752 (D14): the credential headers an `Upstream` instance forwards, which it strips
/// otherwise (`@forwardHeaders(["authorization", "cookie"])`).
pub const UPSTREAM_FORWARD_HEADERS_OPTION: &str = "forwardHeaders";

/// #3752 (D14): the headers `@forwardHeaders` may name; every other one is already forwarded
/// or never may be.
pub const UPSTREAM_FORWARDABLE_HEADERS: &[&str] = &["authorization", "cookie"];

/// #3752 (D14): whether an `Upstream` instance sends `X-Forwarded-For` (`@forwardedFor(false)`
/// turns it off; it is on by default).
pub const UPSTREAM_FORWARDED_FOR_OPTION: &str = "forwardedFor";

/// #3752 (D14, D16): whether an `Upstream` instance keeps the upstream's `Set-Cookie`s, re-scoped
/// onto the proxy (`@responseCookies(true)`; off by default, when they are stripped).
pub const UPSTREAM_RESPONSE_COOKIES_OPTION: &str = "responseCookies";

/// #3752 (D18): whether an `Upstream` instance sends the current trace (`@propagateTrace(true)`;
/// off by default).
pub const UPSTREAM_PROPAGATE_TRACE_OPTION: &str = "propagateTrace";

/// Whether a first-party item is under the 1.0 promise (track D2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stability {
    /// Under the promise: a stable L0/L1 item changes only at a major release; a
    /// stable L2/L3 item may gain operations and, if extensible, variants.
    Stable,
    /// No promise: it may change or disappear in any release, and using it needs
    /// an `[unstable] allow` entry in `bynk.toml`.
    Experimental,
}

impl Unit {
    /// The binding module to emit for this unit on `platform`, as
    /// `(output path, source)`, or `None` for a commons.
    pub fn binding_for(&self, platform: Platform) -> Option<(&'static str, &'static str)> {
        match self.binding {
            Binding::None => None,
            Binding::PerPlatform => Some((
                platform.bynk_binding_filename(),
                platform.bynk_binding_source(),
            )),
            Binding::Fixed { filename, source } => Some((filename, source)),
            Binding::PerPlatformFiles {
                cloudflare,
                node,
                browser,
            } => Some(match platform {
                Platform::Cloudflare => cloudflare,
                Platform::Node => node,
                Platform::Browser => browser,
            }),
        }
    }
}

/// The standard library's first-party units. Dependencies between them are not
/// listed here: they are the `uses`/`consumes` lines of each unit's own source,
/// which the checker follows when it injects. The table's order is
/// [`FIRSTPARTY_SOURCES`]' order; injection follows [`Unit::id_block`].
pub const UNITS: &[Unit] = &[
    Unit {
        name: BYNK_UNIT,
        kind: UnitKind::Adapter,
        identity_path: "bynk.bynk",
        source: BYNK_ADAPTER_SRC,
        binding: Binding::PerPlatform,
        id_block: 0,
        platform: None,
        env_providers: &["SecretsProvider", "IdempotencyProvider"],
        stability: Stability::Stable,
        // K5a (#2586), K5b (#2604), K5c (#2627): the new operations, until a
        // service has used them.
        experimental: &[
            "Fetch.sendWith",
            "Fetch.receiveBytes",
            "Fetch.sendBytes",
            "Fetch.receiveStream",
            "Fetch.sendStream",
            "Logger.log",
            // #3752: the pass-through surface.
            "Upstream",
            "InboundRequest",
            "Forwarded",
            "PassThrough",
            "UpstreamError",
            "UpstreamRequest",
        ],
        extensible: &["FetchError", "Method", "Redirect", "UpstreamError"],
        // #3752 (D13): an upstream origin a pass-through route forwards to. Its
        // instances reach the origin with `fetch`, so the binding name is never
        // emitted as a Worker binding.
        instantiable: &[Instantiable {
            capability: "Upstream",
            binding_prefix: UPSTREAM_BINDING_PREFIX,
            options: &[
                (UPSTREAM_ORIGIN_OPTION, OptionKind::Str),
                (UPSTREAM_TIMEOUT_OPTION, OptionKind::Duration),
                (UPSTREAM_FORWARD_HEADERS_OPTION, OptionKind::StrList),
                (UPSTREAM_FORWARDED_FOR_OPTION, OptionKind::Bool),
                (UPSTREAM_PROPAGATE_TRACE_OPTION, OptionKind::Bool),
                (UPSTREAM_RESPONSE_COOKIES_OPTION, OptionKind::Bool),
            ],
            required: &[UPSTREAM_ORIGIN_OPTION],
            bare: false,
            linked: false,
        }],
        singletons: &[],
    },
    Unit {
        name: CLOUDFLARE_UNIT,
        kind: UnitKind::Adapter,
        identity_path: "bynk/cloudflare.bynk",
        source: CLOUDFLARE_ADAPTER_SRC,
        binding: Binding::Fixed {
            filename: CLOUDFLARE_BINDING_FILENAME,
            source: CLOUDFLARE_BINDING,
        },
        id_block: 1,
        platform: Some(Platform::Cloudflare),
        env_providers: &[
            "WorkersKv",
            "WorkersService",
            "WorkersR2",
            "WorkersRateLimit",
            "WorkersQueue",
            "WorkersAnalytics",
            "WorkersD1",
            "WorkersVersion",
            "WorkersAi",
            "WorkersImages",
            "WorkersStoredSecret",
            "WorkersEmail",
            "WorkersPostgres",
            "WorkersMySql",
            "WorkersVectorize",
            "WorkersContainer",
            "WorkersAiSearch",
            "WorkersMtls",
            "WorkersAnalyticsSql",
        ],
        stability: Stability::Stable,
        // Interop I5 (#1972): a Service Binding to a non-Bynk Worker is new
        // and its surface is untyped, so it lands outside the 1.0 promise.
        // P5 (#2323): R2 ships experimental until the first-party registry has
        // run on it (#2308 R6); its conditions are extensible meanwhile.
        // P3 (#2342): RateLimit too, until the registry has run on it.
        // L7 (#2414): EdgeCache likewise.
        // P2 (#2578): Queue too, until a first-party service has sent on it.
        // P3b (#2582): Analytics too, until a first-party service writes to it.
        // Version metadata (#3300) too, until a first-party service reports it.
        // Workers AI (#3478) too, until a first-party service has called a model.
        // Cloudflare Images (#3515) too, until a first-party service has resized one.
        // mTLS certificates (#3513 A) too, until a first-party service has called an mTLS origin.
        // Secrets Store (#3301) too, until a first-party service reads one.
        // Outbound email (#3302) too: Email Service carries no GA label.
        // Hyperdrive H1 (#3318): `Postgres` too, until a first-party service
        // has run on it; its records are stable and `PgError` is extensible.
        // `request.cf` (#3513 C): `RequestCf` too, until a first-party service reads it.
        // P1 (#2590): the new operations of the stable `Kv`, until a service
        // has used them.
        // D1 shipped experimental (P4a, #2602) and graduated in P4d (#2652)
        // once its migrations and call-site shape were settled (P4b, P4c),
        // by its own gate rather than the registry's.
        experimental: &[
            "Service",
            "R2",
            "RateLimit",
            "EdgeCache",
            "Queue",
            "Analytics",
            "Version",
            "Ai",
            "Images",
            "StoredSecret",
            "Email",
            "Postgres",
            "MySql",
            "Vectorize",
            "Container",
            "AiSearch",
            "MtlsCertificate",
            "AnalyticsSql",
            "RequestCf",
            "Tcp",
            "Kv.getWith",
            "Kv.putWith",
            "Kv.getBytes",
            "Kv.putBytes",
            "Kv.listPage",
            "Kv.getValue",
            "Kv.putValue",
        ],
        extensible: &[
            "R2Condition",
            "R2GetIf",
            "KvExpiration",
            "SqlError",
            "EmailError",
            "AiError",
            "ImageFormat",
            "ImageFit",
            "ImagesError",
            "AnalyticsSqlError",
            "ChatRole",
            "PgError",
            "MySqlError",
            "VectorError",
            "ContainerError",
            "SearchError",
            "TcpError",
            // #3517: the platform may add an outcome or a level; an unknown one decodes to the
            // `Unknown` / `Other` variant, and a `match` needs a wildcard.
            "TraceOutcome",
            "TraceLevel",
        ],
        instantiable: &[
            Instantiable {
                capability: "Kv",
                binding_prefix: KV_BINDING_NAME,
                options: &[],
                required: &[],
                bare: true,
                linked: false,
            },
            Instantiable {
                capability: "Service",
                binding_prefix: SERVICE_BINDING_PREFIX,
                options: &[(SERVICE_WORKER_OPTION, OptionKind::Str)],
                required: &[SERVICE_WORKER_OPTION],
                bare: false,
                linked: false,
            },
            Instantiable {
                capability: "R2",
                binding_prefix: R2_BINDING_PREFIX,
                options: &[(JURISDICTION_OPTION, OptionKind::Str)],
                required: &[],
                bare: false,
                linked: false,
            },
            Instantiable {
                capability: "RateLimit",
                binding_prefix: RATELIMIT_BINDING_PREFIX,
                options: &[
                    (RATELIMIT_LIMIT_OPTION, OptionKind::PositiveInt),
                    (RATELIMIT_PERIOD_OPTION, OptionKind::Duration),
                ],
                required: &[RATELIMIT_LIMIT_OPTION, RATELIMIT_PERIOD_OPTION],
                bare: false,
                linked: false,
            },
            Instantiable {
                capability: "Queue",
                binding_prefix: QUEUE_BINDING_PREFIX,
                options: &[(QUEUE_NAME_OPTION, OptionKind::Str)],
                required: &[QUEUE_NAME_OPTION],
                bare: false,
                linked: false,
            },
            Instantiable {
                capability: "Analytics",
                binding_prefix: ANALYTICS_BINDING_PREFIX,
                options: &[],
                required: &[],
                bare: false,
                linked: false,
            },
            Instantiable {
                capability: "D1",
                binding_prefix: D1_BINDING_PREFIX,
                options: &[(JURISDICTION_OPTION, OptionKind::Str)],
                required: &[],
                bare: false,
                linked: false,
            },
            Instantiable {
                capability: "EdgeCache",
                binding_prefix: EDGE_CACHE_BINDING_PREFIX,
                options: &[],
                required: &[],
                bare: false,
                linked: false,
            },
            // #3518: a declared TCP destination. Its connections are made with `connect()`, which
            // needs no binding, so the name is never emitted as one.
            Instantiable {
                capability: "Tcp",
                binding_prefix: TCP_BINDING_PREFIX,
                options: &[
                    (TCP_HOST_OPTION, OptionKind::Str),
                    (TCP_PORT_OPTION, OptionKind::PositiveInt),
                    (TCP_TLS_OPTION, OptionKind::Word),
                    (TCP_TIMEOUT_OPTION, OptionKind::Duration),
                    (TCP_CLEARTEXT_OPTION, OptionKind::Str),
                ],
                required: &[TCP_HOST_OPTION, TCP_PORT_OPTION],
                bare: false,
                linked: false,
            },
            Instantiable {
                capability: "StoredSecret",
                binding_prefix: STORED_SECRET_BINDING_PREFIX,
                options: &[
                    (STORED_SECRET_STORE_OPTION, OptionKind::Str),
                    (STORED_SECRET_SECRET_OPTION, OptionKind::Str),
                ],
                required: &[STORED_SECRET_STORE_OPTION, STORED_SECRET_SECRET_OPTION],
                bare: false,
                linked: true,
            },
            // #3302: every option is optional, but each use is a named
            // instance (a bare `given Email` is refused, as for `Queue`), so a
            // Worker's mail binding is always one the source names. Nothing is
            // linked: the binding names no resource, and the deploy only
            // *checks* each allowed sender's domain.
            Instantiable {
                capability: "Email",
                binding_prefix: EMAIL_BINDING_PREFIX,
                options: &[
                    (EMAIL_TO_OPTION, OptionKind::Str),
                    (EMAIL_ALLOWED_RECIPIENTS_OPTION, OptionKind::StrList),
                    (EMAIL_ALLOWED_SENDERS_OPTION, OptionKind::StrList),
                ],
                required: &[],
                bare: false,
                linked: false,
            },
            // Hyperdrive H1 (#3318): no options (the connection string is
            // H2's `[deploy.hyperdrive.<Cap>]`), every use a named instance.
            Instantiable {
                capability: "Postgres",
                binding_prefix: POSTGRES_BINDING_PREFIX,
                options: &[],
                required: &[],
                bare: false,
                linked: false,
            },
            // Hyperdrive H5 (#3322): `@tls("…")` from a closed set, optional
            // (`required` when absent); every use a named instance.
            Instantiable {
                capability: "MySql",
                binding_prefix: MYSQL_BINDING_PREFIX,
                options: &[(MYSQL_TLS_OPTION, OptionKind::Str)],
                required: &[],
                bare: false,
                linked: false,
            },
            // #3479: the index is project-owned state, so `bynk deploy` creates
            // it from these (never linked); both fixed at creation, so required.
            Instantiable {
                capability: "Vectorize",
                binding_prefix: VECTORIZE_BINDING_PREFIX,
                options: &[
                    (VECTORIZE_DIMENSIONS_OPTION, OptionKind::PositiveInt),
                    (VECTORIZE_METRIC_OPTION, OptionKind::Str),
                    (VECTORIZE_INDEXED_OPTION, OptionKind::StrList),
                ],
                required: &[VECTORIZE_DIMENSIONS_OPTION, VECTORIZE_METRIC_OPTION],
                bare: false,
                linked: false,
            },
            // #3477: a container is a Durable Object class backed by an image
            // that `wrangler deploy` builds and pushes, so it is neither
            // linked nor provisioned by `bynk deploy`.
            Instantiable {
                capability: "Container",
                binding_prefix: CONTAINER_BINDING_PREFIX,
                options: &[
                    (CONTAINER_BUILD_OPTION, OptionKind::Str),
                    (CONTAINER_PORT_OPTION, OptionKind::PositiveInt),
                    (CONTAINER_SLEEP_AFTER_OPTION, OptionKind::Duration),
                    (CONTAINER_INSTANCE_TYPE_OPTION, OptionKind::Str),
                    (CONTAINER_FORWARD_OPTION, OptionKind::StrList),
                    (CONTAINER_INSTANCES_OPTION, OptionKind::Type),
                ],
                required: &[CONTAINER_BUILD_OPTION, CONTAINER_PORT_OPTION],
                bare: false,
                linked: false,
            },
            // #3480: an AI Search instance is configured and owned by someone
            // else (a data source, models, an indexing lifecycle), so the
            // deploy links to it by name and never creates it. The name is
            // required: a bare `given AiSearch` would name no instance.
            Instantiable {
                capability: "AiSearch",
                binding_prefix: AI_SEARCH_BINDING_PREFIX,
                options: &[(AI_SEARCH_INSTANCE_OPTION, OptionKind::Str)],
                required: &[AI_SEARCH_INSTANCE_OPTION],
                bare: false,
                linked: true,
            },
            // #3513 A: a client certificate is uploaded to the account by its owner, and
            // its private key never passes through Bynk, so the deploy links to it by name
            // and never uploads it. The name is required: a bare `given MtlsCertificate`
            // would name no certificate.
            Instantiable {
                capability: "MtlsCertificate",
                binding_prefix: MTLS_BINDING_PREFIX,
                options: &[(MTLS_CERTIFICATE_OPTION, OptionKind::Str)],
                required: &[MTLS_CERTIFICATE_OPTION],
                bare: false,
                linked: true,
            },
        ],
        // Version metadata (#3300): the running Worker version's id, tag and
        // creation time, one binding per Worker.
        singletons: &[
            Singleton {
                capability: "Version",
                binding: VERSION_BINDING_NAME,
                wrangler_table: "version_metadata",
            },
            // Workers AI (#3478): one `[ai]` binding per Worker, no instances.
            Singleton {
                capability: "Ai",
                binding: AI_BINDING_NAME,
                wrangler_table: "ai",
            },
            // Cloudflare Images (#3515): one `[images]` binding per Worker.
            Singleton {
                capability: "Images",
                binding: IMAGES_BINDING_NAME,
                wrangler_table: "images",
            },
            // Analytics SQL (#3513 B): one account-scoped `[analytics]` binding per Worker, the
            // read side of `Analytics`.
            Singleton {
                capability: "AnalyticsSql",
                binding: ANALYTICS_SQL_BINDING_NAME,
                wrangler_table: "analytics",
            },
        ],
    },
    Unit {
        name: LOCALE_UNIT,
        kind: UnitKind::Commons,
        identity_path: "bynk/locale.bynk",
        source: BYNK_LOCALE_SRC,
        binding: Binding::None,
        id_block: 6,
        platform: None,
        env_providers: &[],
        stability: Stability::Stable,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
    Unit {
        name: LOCALE_TYPES_UNIT,
        kind: UnitKind::Commons,
        identity_path: "bynk/locale/types.bynk",
        source: BYNK_LOCALE_TYPES_SRC,
        binding: Binding::None,
        id_block: 5,
        platform: None,
        env_providers: &[],
        stability: Stability::Stable,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
    Unit {
        name: CRYPTO_UNIT,
        kind: UnitKind::Adapter,
        identity_path: "bynk/crypto.bynk",
        source: BYNK_CRYPTO_SRC,
        binding: Binding::PerPlatformFiles {
            cloudflare: (
                "bynk/crypto-cloudflare.binding.ts",
                CRYPTO_CLOUDFLARE_BINDING,
            ),
            node: ("bynk/crypto-node.binding.ts", CRYPTO_NODE_BINDING),
            browser: ("bynk/crypto-browser.binding.ts", CRYPTO_BROWSER_BINDING),
        },
        id_block: 7,
        platform: None,
        env_providers: &[],
        // Experimental until the first-party registry has signed with it in
        // production (#2308 R6), as P5's R2 does.
        stability: Stability::Experimental,
        experimental: &[],
        extensible: &["Digest", "Signature", "CryptoError"],
        instantiable: &[],
        singletons: &[],
    },
    Unit {
        name: URL_UNIT,
        kind: UnitKind::Commons,
        identity_path: "bynk/url.bynk",
        source: BYNK_URL_SRC,
        binding: Binding::None,
        id_block: 8,
        platform: None,
        env_providers: &[],
        stability: Stability::Stable,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
    Unit {
        name: ORDERING_UNIT,
        kind: UnitKind::Commons,
        identity_path: "bynk/ordering.bynk",
        source: BYNK_ORDERING_SRC,
        binding: Binding::None,
        // 11, not 10: the test-support `bynk.testing` unit takes 10.
        id_block: 11,
        platform: None,
        env_providers: &[],
        stability: Stability::Stable,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
    Unit {
        name: VALIDATION_UNIT,
        kind: UnitKind::Commons,
        identity_path: "bynk/validation.bynk",
        source: BYNK_VALIDATION_SRC,
        binding: Binding::None,
        // 12: `bynk.testing` takes 10 and `bynk.ordering` 11.
        id_block: 12,
        platform: None,
        env_providers: &[],
        stability: Stability::Stable,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
    Unit {
        name: HTML_UNIT,
        kind: UnitKind::Commons,
        identity_path: "bynk/html.bynk",
        source: BYNK_HTML_SRC,
        binding: Binding::None,
        // 13: `bynk.validation` takes 12.
        id_block: 13,
        platform: None,
        env_providers: &[],
        stability: Stability::Stable,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
    Unit {
        name: DECODE_UNIT,
        kind: UnitKind::Commons,
        identity_path: "bynk/decode.bynk",
        source: BYNK_DECODE_SRC,
        binding: Binding::None,
        // 14: `bynk.html` takes 13.
        id_block: 14,
        platform: None,
        env_providers: &[],
        stability: Stability::Stable,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
    Unit {
        name: HTML_REWRITER_UNIT,
        kind: UnitKind::Commons,
        identity_path: "bynk/html/rewriter.bynk",
        source: BYNK_HTML_REWRITER_SRC,
        binding: Binding::None,
        // 16: `bynk.range` takes 15.
        id_block: 16,
        platform: None,
        env_providers: &[],
        stability: Stability::Experimental,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
    Unit {
        name: RANGE_UNIT,
        kind: UnitKind::Commons,
        identity_path: "bynk/range.bynk",
        source: BYNK_RANGE_SRC,
        binding: Binding::None,
        // 15: `bynk.html` takes 13 and `bynk.decode` (#4471) takes 14.
        id_block: 15,
        platform: None,
        env_providers: &[],
        stability: Stability::Stable,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
    #[cfg(feature = "test-support")]
    Unit {
        name: TESTING_UNIT,
        kind: UnitKind::Adapter,
        identity_path: "bynk/testing.bynk",
        source: BYNK_TESTING_SRC,
        binding: Binding::Fixed {
            filename: TESTING_BINDING_FILENAME,
            source: TESTING_BINDING,
        },
        id_block: 10,
        platform: None,
        env_providers: &[],
        // The toolchain's own test support: no promise, and a project must opt in.
        stability: Stability::Experimental,
        experimental: &[],
        extensible: &[],
        instantiable: &[],
        singletons: &[],
    },
];

/// The registry entry for `name`, if it is a first-party unit.
pub fn unit(name: &str) -> Option<&'static Unit> {
    UNITS.iter().find(|u| u.name == name)
}

/// The unit a dotted item path lies in, and the rest of the path relative to it
/// (empty for the unit itself). Unit names contain dots, so the longest unit
/// name that is a whole-segment prefix wins: `bynk.cloudflare.Kv` is in
/// `bynk.cloudflare`, not in `bynk`.
pub fn split_item_path(path: &str) -> Option<(&'static Unit, &str)> {
    split_item_path_in(UNITS, path)
}

/// [`split_item_path`] over a given table (tests pass a synthetic one).
pub fn split_item_path_in<'u, 'p>(units: &'u [Unit], path: &'p str) -> Option<(&'u Unit, &'p str)> {
    units
        .iter()
        .filter_map(|u| {
            if path == u.name {
                Some((u, ""))
            } else {
                path.strip_prefix(u.name)?
                    .strip_prefix('.')
                    .map(|rest| (u, rest))
            }
        })
        .max_by_key(|(u, _)| u.name.len())
}

/// Whether `path` is `prefix` or lies under it, by whole dotted segments.
pub fn covers(prefix: &str, path: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// The stability of a first-party item: a unit (`bynk.cloudflare`), an
/// exported item (`bynk.cloudflare.Kv`) or a capability operation
/// (`bynk.cloudflare.Kv.list`). An item in an experimental unit, or under an
/// experimental item, is experimental, and so is one behind another item's gate
/// ([`BUILTIN_GATED`]) while every gate it is behind is. `None` when no
/// first-party unit holds the path.
pub fn stability_of(path: &str) -> Option<Stability> {
    let experimental = |item: &str| {
        BUILTIN_EXPERIMENTAL.iter().any(|gate| covers(gate, item))
            || stability_of_in(UNITS, item) == Some(Stability::Experimental)
    };
    if gates_of(path).into_iter().all(experimental) {
        return Some(Stability::Experimental);
    }
    stability_of_in(UNITS, path)
}

/// #3752: experimental items the language itself provides, with no unit to
/// export them (a method on a built-in type such as `RequestHeaders`). Each is
/// spelt under `bynk`, as `[unstable] allow` names it, and counts as a
/// first-party item ([`names_first_party_item`]) and an experimental one
/// ([`experimental_items`]).
pub const BUILTIN_EXPERIMENTAL: &[&str] = &[
    "bynk.RequestHeaders.entries",
    // #5488: `String`'s four normalisation methods are one feature.
    "bynk.String.normalise",
    "bynk.actor.ApiKey",
    // #918: an actor's `envelope` clauses, and the handlers of one route told apart by them, are
    // one feature.
    "bynk.actor.envelope",
    // #5733: an agent's `on timer` handlers and `self.timers`, one feature.
    "bynk.agent.timers",
    // #3328 (inbound email): the `from email` service and the types it uses are one feature.
    "bynk.email",
    // #5698: an agent named in a context function's `given`, so that the function may call it.
    "bynk.given.agents",
    "bynk.given.parameters",
    "bynk.html.typed",
    "bynk.http.ANY",
    "bynk.http.rest",
    // The sql-prefix track (#5492): the `sql"…"` literal, one experimental feature.
    "bynk.sql.typed",
    // #3517 (Tail Workers): the `from tail` service and the trace event types are one feature.
    "bynk.tail",
];

/// #3939 (the API keys track, §17): first-party items admitted by another item's gate, as
/// `(item, gate)`. The `ApiKey` scheme's types are reachable only through an `ApiKey` actor, so
/// the scheme, its types and its members are one feature behind `bynk.actor.ApiKey`, promoted as
/// a unit.
pub const BUILTIN_GATED: &[(&str, &str)] = &[
    ("bynk.String.nfc", "bynk.String.normalise"),
    ("bynk.String.nfd", "bynk.String.normalise"),
    ("bynk.String.nfkc", "bynk.String.normalise"),
    ("bynk.String.nfkd", "bynk.String.normalise"),
    ("bynk.ApiKeyId", "bynk.actor.ApiKey"),
    ("bynk.ApiKeyInfo", "bynk.actor.ApiKey"),
    ("bynk.ApiKeyLabel", "bynk.actor.ApiKey"),
    ("bynk.ApiKeyPepper", "bynk.actor.ApiKey"),
    ("bynk.ApiKeySecret", "bynk.actor.ApiKey"),
    ("bynk.ApiKeySweep", "bynk.actor.ApiKey"),
    ("bynk.ApiKeyValue", "bynk.actor.ApiKey"),
    ("bynk.TooManyKeys", "bynk.actor.ApiKey"),
    // #3328: `from email` and the types only it uses are one feature behind `bynk.email`, promoted
    // as a unit. The service header is checked under the synthetic path `bynk.email.service`.
    ("bynk.email.service", "bynk.email"),
    ("bynk.cloudflare.InboundEmail", "bynk.email"),
    ("bynk.cloudflare.InboundAttachment", "bynk.email"),
    ("bynk.cloudflare.EmailHeader", "bynk.email"),
    ("bynk.cloudflare.EmailReply", "bynk.email"),
    ("bynk.cloudflare.EmailActions", "bynk.email"),
    ("bynk.cloudflare.EmailVerdict", "bynk.email"),
    ("bynk.cloudflare.DmarcVerdict", "bynk.email"),
    ("bynk.cloudflare.SenderIdentity", "bynk.email"),
    // #3927 (typed HTML, §14): `Html` and the forms that make one are one feature behind
    // `bynk.html.typed`, promoted as a unit. The `template` declaration is checked under the
    // synthetic path `bynk.html.typed.template`, which the gate covers.
    ("bynk.html.Html", "bynk.html.typed"),
    ("bynk.html.Href", "bynk.html.typed"),
    ("bynk.html.typed.computedCsp", "bynk.html.typed"),
    ("bynk.html.typed.literal", "bynk.html.typed"),
    ("bynk.html.typed.page", "bynk.html.typed"),
    ("bynk.html.typed.template", "bynk.html.typed"),
    ("bynk.sql.typed.literal", "bynk.sql.typed"),
    ("bynk.cloudflare.Sql", "bynk.sql.typed"),
    // #3517: `from tail` and the types its handler takes are one feature behind `bynk.tail`,
    // promoted as a unit. The service header is checked under the synthetic path `bynk.tail.service`.
    ("bynk.tail.service", "bynk.tail"),
    ("bynk.cloudflare.TraceEvent", "bynk.tail"),
    ("bynk.cloudflare.TraceRequest", "bynk.tail"),
    ("bynk.cloudflare.TraceSchedule", "bynk.tail"),
    ("bynk.cloudflare.TraceLog", "bynk.tail"),
    ("bynk.cloudflare.TraceException", "bynk.tail"),
    ("bynk.cloudflare.TraceOutcome", "bynk.tail"),
    ("bynk.cloudflare.TraceLevel", "bynk.tail"),
    // #5621: the types of an experimental item are behind the item's own gate. A type several
    // items use has a row for each, and any one of those gates admits it.
    ("bynk.LogLevel", "bynk.Logger.log"),
    ("bynk.FetchOptions", "bynk.Fetch.sendWith"),
    ("bynk.FetchOptions", "bynk.Fetch.receiveBytes"),
    ("bynk.FetchOptions", "bynk.Fetch.sendBytes"),
    ("bynk.FetchOptions", "bynk.Fetch.receiveStream"),
    ("bynk.FetchOptions", "bynk.Fetch.sendStream"),
    ("bynk.Redirect", "bynk.Fetch.sendWith"),
    ("bynk.Redirect", "bynk.Fetch.receiveBytes"),
    ("bynk.Redirect", "bynk.Fetch.sendBytes"),
    ("bynk.Redirect", "bynk.Fetch.receiveStream"),
    ("bynk.Redirect", "bynk.Fetch.sendStream"),
    ("bynk.BytesResponse", "bynk.Fetch.receiveBytes"),
    ("bynk.BytesResponse", "bynk.Fetch.sendBytes"),
    ("bynk.BytesResponse", "bynk.cloudflare.Container"),
    ("bynk.BytesResponse", "bynk.cloudflare.MtlsCertificate"),
    ("bynk.StreamResponse", "bynk.Fetch.receiveStream"),
    ("bynk.StreamResponse", "bynk.Fetch.sendStream"),
    ("bynk.cloudflare.KvCacheTtl", "bynk.cloudflare.Kv.getWith"),
    ("bynk.cloudflare.KvEntry", "bynk.cloudflare.Kv.getWith"),
    ("bynk.cloudflare.KvGet", "bynk.cloudflare.Kv.getWith"),
    ("bynk.cloudflare.KvKey", "bynk.cloudflare.Kv.listPage"),
    ("bynk.cloudflare.KvList", "bynk.cloudflare.Kv.listPage"),
    ("bynk.cloudflare.KvListing", "bynk.cloudflare.Kv.listPage"),
    ("bynk.cloudflare.R2Body", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2Condition", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2GetIf", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2List", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2Listing", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2Object", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2Part", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2Partial", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2Put", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2Range", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2Read", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2Upload", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.R2UploadOptions", "bynk.cloudflare.R2"),
    ("bynk.cloudflare.QueueDelay", "bynk.cloudflare.Queue"),
    ("bynk.cloudflare.QueueSend", "bynk.cloudflare.Queue"),
    ("bynk.cloudflare.DataPoint", "bynk.cloudflare.Analytics"),
    (
        "bynk.cloudflare.AnalyticsReadError",
        "bynk.cloudflare.AnalyticsSql",
    ),
    (
        "bynk.cloudflare.AnalyticsSqlError",
        "bynk.cloudflare.AnalyticsSql",
    ),
    (
        "bynk.cloudflare.AnalyticsSqlResult",
        "bynk.cloudflare.AnalyticsSql",
    ),
    (
        "bynk.cloudflare.AnalyticsSqlStatistics",
        "bynk.cloudflare.AnalyticsSql",
    ),
    ("bynk.cloudflare.EmailAttachment", "bynk.cloudflare.Email"),
    ("bynk.cloudflare.EmailError", "bynk.cloudflare.Email"),
    ("bynk.cloudflare.EmailMessage", "bynk.cloudflare.Email"),
    ("bynk.cloudflare.PgError", "bynk.cloudflare.Postgres"),
    ("bynk.cloudflare.PgReadError", "bynk.cloudflare.Postgres"),
    ("bynk.cloudflare.PgRun", "bynk.cloudflare.Postgres"),
    ("bynk.cloudflare.PgStatement", "bynk.cloudflare.Postgres"),
    ("bynk.cloudflare.PgValue", "bynk.cloudflare.Postgres"),
    ("bynk.cloudflare.MySqlError", "bynk.cloudflare.MySql"),
    ("bynk.cloudflare.MySqlReadError", "bynk.cloudflare.MySql"),
    ("bynk.cloudflare.MySqlRun", "bynk.cloudflare.MySql"),
    ("bynk.cloudflare.MySqlStatement", "bynk.cloudflare.MySql"),
    ("bynk.cloudflare.MySqlValue", "bynk.cloudflare.MySql"),
    ("bynk.cloudflare.WorkerVersion", "bynk.cloudflare.Version"),
    ("bynk.cloudflare.AiError", "bynk.cloudflare.Ai"),
    ("bynk.cloudflare.GenerateRequest", "bynk.cloudflare.Ai"),
    ("bynk.cloudflare.Generation", "bynk.cloudflare.Ai"),
    ("bynk.cloudflare.ImageFit", "bynk.cloudflare.Images"),
    ("bynk.cloudflare.ImageFormat", "bynk.cloudflare.Images"),
    ("bynk.cloudflare.ImageInfo", "bynk.cloudflare.Images"),
    ("bynk.cloudflare.ImageResult", "bynk.cloudflare.Images"),
    ("bynk.cloudflare.ImageStream", "bynk.cloudflare.Images"),
    ("bynk.cloudflare.ImagesError", "bynk.cloudflare.Images"),
    ("bynk.cloudflare.OutputOptions", "bynk.cloudflare.Images"),
    ("bynk.cloudflare.Overlay", "bynk.cloudflare.Images"),
    ("bynk.cloudflare.TransformOptions", "bynk.cloudflare.Images"),
    ("bynk.cloudflare.IndexInfo", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.MetadataScope", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.Mutation", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.QueryOptions", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.Vector", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.VectorError", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.VectorMatch", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.VectorMatchOf", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.VectorOf", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.VectorReadOf", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.RetrievalType", "bynk.cloudflare.AiSearch"),
    ("bynk.cloudflare.SearchAnswer", "bynk.cloudflare.AiSearch"),
    ("bynk.cloudflare.SearchError", "bynk.cloudflare.AiSearch"),
    ("bynk.cloudflare.SearchHit", "bynk.cloudflare.AiSearch"),
    ("bynk.cloudflare.SearchOptions", "bynk.cloudflare.AiSearch"),
    (
        "bynk.cloudflare.ContainerError",
        "bynk.cloudflare.Container",
    ),
    ("bynk.cloudflare.TcpConn", "bynk.cloudflare.Tcp"),
    ("bynk.cloudflare.TcpError", "bynk.cloudflare.Tcp"),
    ("bynk.cloudflare.TlsConn", "bynk.cloudflare.Tcp"),
    ("bynk.cloudflare.KvExpiration", "bynk.cloudflare.Kv.putWith"),
    (
        "bynk.cloudflare.KvExpiration",
        "bynk.cloudflare.Kv.putBytes",
    ),
    (
        "bynk.cloudflare.KvExpiration",
        "bynk.cloudflare.Kv.putValue",
    ),
    ("bynk.cloudflare.KvPut", "bynk.cloudflare.Kv.putWith"),
    ("bynk.cloudflare.KvPut", "bynk.cloudflare.Kv.putBytes"),
    ("bynk.cloudflare.KvPut", "bynk.cloudflare.Kv.putValue"),
    ("bynk.cloudflare.ChatMessage", "bynk.cloudflare.Ai"),
    ("bynk.cloudflare.ChatMessage", "bynk.cloudflare.AiSearch"),
    ("bynk.cloudflare.ChatRole", "bynk.cloudflare.Ai"),
    ("bynk.cloudflare.ChatRole", "bynk.cloudflare.AiSearch"),
    ("bynk.cloudflare.TokenUsage", "bynk.cloudflare.Ai"),
    ("bynk.cloudflare.TokenUsage", "bynk.cloudflare.AiSearch"),
    ("bynk.cloudflare.Condition", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.Condition", "bynk.cloudflare.AiSearch"),
    ("bynk.cloudflare.FilterOp", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.FilterOp", "bynk.cloudflare.AiSearch"),
    ("bynk.cloudflare.MetaValue", "bynk.cloudflare.Vectorize"),
    ("bynk.cloudflare.MetaValue", "bynk.cloudflare.AiSearch"),
];

/// How a gate closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateOutcome {
    /// The feature was stabilised.
    Stable,
    /// The feature was removed.
    Removed,
}

/// A gate that has closed (#5621). A project may still list its name under `[unstable] allow`, and
/// the entry must then warn and never fail: once the gate leaves [`BUILTIN_EXPERIMENTAL`], or a
/// removed item leaves its unit's exports, nothing else knows the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClosedGate {
    /// The gate's name, as `[unstable] allow` lists it.
    pub name: &'static str,
    pub outcome: GateOutcome,
    /// The release that closed it, such as `1.4`.
    pub release: &'static str,
}

/// Every gate that has closed, newest first. Closing a gate moves its name here.
pub const CLOSED_GATES: &[ClosedGate] = &[];

/// The closed gate `entry` names or lies under, in `closed` (such as [`CLOSED_GATES`]).
pub fn closed_gate<'a>(closed: &'a [ClosedGate], entry: &str) -> Option<&'a ClosedGate> {
    closed.iter().find(|gate| covers(gate.name, entry))
}

/// First-party units that are experimental only together with another gate: `(unit, gate)`. A
/// `uses` of the unit needs the unit's own entry and the gate's, so a feature built on another
/// experimental one ships behind both (#3519: the rewriter takes `Html` and `Href`, which are
/// behind `bynk.html.typed`).
pub const UNIT_REQUIRES: &[(&str, &str)] = &[(HTML_REWRITER_UNIT, "bynk.html.typed")];

/// The gate `unit` also needs, when [`UNIT_REQUIRES`] names one.
pub fn unit_requires(unit: &str) -> Option<&'static str> {
    UNIT_REQUIRES
        .iter()
        .find(|(u, _)| *u == unit)
        .map(|(_, gate)| *gate)
}

/// The `[unstable] allow` names that admit `path`, any one of them enough: its gates, when
/// [`BUILTIN_GATED`] gives it some, else the path itself.
pub fn gates_of(path: &str) -> Vec<&str> {
    let gates: Vec<&str> = BUILTIN_GATED
        .iter()
        .filter(|(item, _)| covers(item, path))
        .map(|(_, gate)| *gate)
        .collect();
    if gates.is_empty() { vec![path] } else { gates }
}

/// The entries that admit `path`, as a message offers them: `"a"`, or `one of "a", "b"`.
pub fn gate_choice(path: &str) -> String {
    let gates = gates_of(path);
    let quoted: Vec<String> = gates.iter().map(|gate| format!("\"{gate}\"")).collect();
    match quoted.as_slice() {
        [one] => one.clone(),
        several => format!("one of {}", several.join(", ")),
    }
}

/// [`stability_of`] over a given table.
pub fn stability_of_in(units: &[Unit], path: &str) -> Option<Stability> {
    let (unit, rest) = split_item_path_in(units, path)?;
    if unit.stability == Stability::Experimental
        || unit.experimental.iter().any(|item| covers(item, rest))
    {
        Some(Stability::Experimental)
    } else {
        Some(Stability::Stable)
    }
}

/// Every experimental item, as a full path: each experimental unit, and each
/// listed item of a stable one.
pub fn experimental_items() -> Vec<String> {
    let mut out = experimental_items_in(UNITS);
    out.extend(BUILTIN_EXPERIMENTAL.iter().map(|item| item.to_string()));
    out
}

/// [`experimental_items`] over a given table.
pub fn experimental_items_in(units: &[Unit]) -> Vec<String> {
    let mut out = Vec::new();
    for u in units {
        if u.stability == Stability::Experimental {
            out.push(u.name.to_string());
        }
        out.extend(
            u.experimental
                .iter()
                .map(|item| format!("{}.{item}", u.name)),
        );
    }
    out
}

/// Whether an `[unstable] allow` list covers `path`: an entry covers itself and
/// everything under it.
pub fn allows(allow: &[String], path: &str) -> bool {
    allow.iter().any(|entry| covers(entry, path))
}

/// Whether `entry`, an `[unstable] allow` entry, reaches anything in
/// `experimental` (a list of experimental item paths, such as
/// [`experimental_items`]): it names an experimental item, lies under one, or
/// contains one. An entry that reaches nothing is stale.
pub fn allow_entry_is_live(experimental: &[String], entry: &str) -> bool {
    experimental
        .iter()
        .any(|item| covers(item, entry) || covers(entry, item))
}

/// The instance kind `capability` of `unit` is, if a context may declare named
/// instances of it (S4a, #1966).
pub fn instantiable(unit: &str, capability: &str) -> Option<&'static Instantiable> {
    self::unit(unit)?
        .instantiable
        .iter()
        .find(|i| i.capability == capability)
}

/// The one-per-Worker capability `capability` of first-party unit `unit`
/// (#3300), if it is one.
pub fn singleton(unit: &str, capability: &str) -> Option<&'static Singleton> {
    self::unit(unit)?
        .singletons
        .iter()
        .find(|s| s.capability == capability)
}

/// Whether `name`, an enum exported by `unit`, is extensible.
pub fn is_extensible(unit: &str, name: &str) -> bool {
    is_extensible_in(UNITS, unit, name)
}

/// [`is_extensible`] over a given table.
pub fn is_extensible_in(units: &[Unit], unit: &str, name: &str) -> bool {
    units
        .iter()
        .any(|u| u.name == unit && u.extensible.contains(&name))
}

/// The names a first-party unit exports: those on its `exports … { … }` lines
/// (an adapter) and its own `fn`s and `type`s (a commons). Read from the
/// source, so the list cannot fall behind it.
pub fn exported_names(unit: &Unit) -> Vec<&'static str> {
    let mut out = Vec::new();
    let source = unit.source;
    let mut offset = 0;
    for line in source.lines() {
        let start = offset;
        offset += line.len() + 1;
        let trimmed = line.trim_start();
        // The list may run over several lines (`bynk-fmt` wraps a long one,
        // one name a line), so it is read from the source up to its `}`.
        if trimmed.starts_with("exports ")
            && let Some(open) = source[start..].find('{').map(|i| start + i)
            && let Some(close) = source[open..].find('}').map(|i| open + i)
        {
            out.extend(
                source[open + 1..close]
                    .split(',')
                    .map(str::trim)
                    .filter(|n| !n.is_empty()),
            );
        } else if unit.kind == UnitKind::Commons
            // A commons' own declarations: at column 0 in the flat form, one tab
            // in the braced `commons bynk.url { … }` form the first-party
            // sources use. Nothing deeper is a declaration.
            && (line == trimmed || line.strip_prefix('\t') == Some(trimmed))
        {
            for keyword in ["fn ", "type "] {
                if let Some(rest) = trimmed.strip_prefix(keyword) {
                    let end = rest
                        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .unwrap_or(rest.len());
                    if end > 0 {
                        out.push(&rest[..end]);
                    }
                }
            }
        }
    }
    out
}

/// Whether `path` names a first-party unit or an item it exports. Operation
/// paths (`bynk.cloudflare.Kv.list`) are accepted when their item exists.
pub fn names_first_party_item(path: &str) -> bool {
    // An entry names a built-in item, or lies on the way to one
    // (`bynk.RequestHeaders`).
    BUILTIN_EXPERIMENTAL
        .iter()
        .any(|item| covers(item, path) || covers(path, item))
        || names_first_party_item_in(UNITS, path)
}

/// [`names_first_party_item`] over a given table.
pub fn names_first_party_item_in(units: &[Unit], path: &str) -> bool {
    match split_item_path_in(units, path) {
        None => false,
        Some((_, "")) => true,
        Some((unit, rest)) => {
            let item = rest.split('.').next().unwrap_or(rest);
            exported_names(unit).contains(&item)
        }
    }
}

#[cfg(test)]
mod tests {
    /// #5400: every scoped operation's closure parameter names a type listed in
    /// `SCOPED_RESOURCE_TYPES`, and each listed type is declared in the adapter.
    #[test]
    fn the_scoped_resource_types_are_the_scoped_operations_closure_parameters() {
        let source = include_str!("../lib/cloudflare/bynk.cloudflare.bynk");
        for (cap, op) in SCOPED_CLOSURE_OPS {
            let block = source
                .split(&format!("capability {cap} {{"))
                .nth(1)
                .unwrap_or_else(|| panic!("the adapter declares `capability {cap}`"));
            let line = block
                .lines()
                .find(|l| l.trim_start().starts_with(&format!("fn {op}")))
                .unwrap_or_else(|| panic!("`{cap}` declares `fn {op}`"));
            let listed: Vec<&&str> = SCOPED_RESOURCE_TYPES
                .iter()
                .filter(|t| {
                    line.contains(&format!("({t} ->")) || line.contains(&format!("f: {t} ->"))
                })
                .collect();
            assert!(
                !listed.is_empty(),
                "`{cap}.{op}`'s closure takes no type in SCOPED_RESOURCE_TYPES: {line}"
            );
        }
        // `TcpConn` is the type an instance declared `@tls(off)` or `@tls(starttls)` hands the same
        // closure (the checker re-types it per instance), so it is listed without being written in
        // the one declared signature. Each listed type is declared in the adapter.
        for t in SCOPED_RESOURCE_TYPES {
            assert!(
                source.contains(&format!("type {t} =")),
                "`{t}` is listed in SCOPED_RESOURCE_TYPES but the adapter does not declare it"
            );
        }
    }

    /// #3939 (slice 2, §9): what `list` answers carries no key material. `ApiKeyInfo`'s fields are
    /// exactly these, none of them an `ApiKeyValue`, a `Secret` or bytes, so its codec cannot pick up
    /// a secret or a digest without this pin, and its review, changing.
    #[test]
    fn api_key_info_holds_no_key_material() {
        let start = BYNK_ADAPTER_SRC
            .find("\ttype ApiKeyInfo = {")
            .expect("`ApiKeyInfo` is declared");
        let body = &BYNK_ADAPTER_SRC[start..];
        let body = &body[..body.find("\n\t}").expect("the record closes")];
        let fields: Vec<&str> = body.lines().skip(1).map(str::trim).collect();
        assert_eq!(
            fields,
            [
                "id: ApiKeyId,",
                "label: ApiKeyLabel,",
                "created: Instant,",
                "expires: Option[Instant],",
                "lastUsed: Option[Instant],",
                "pepper: ApiKeyPepper,",
                "pepperAsOf: Instant,",
            ]
        );
    }

    /// #3939 (D3 B): every `bynk.crypto` binding compares through the runtime's one constant-time
    /// function, the one the `ApiKey` key store calls (`apiKeyEqual`), rather than a copy.
    #[test]
    fn every_crypto_binding_shares_the_runtime_constant_time_comparison() {
        for (name, src) in [
            ("cloudflare", CRYPTO_CLOUDFLARE_BINDING),
            ("node", CRYPTO_NODE_BINDING),
            ("browser", CRYPTO_BROWSER_BINDING),
        ] {
            assert!(
                src.contains("return constantTimeEqualBytes(a, b, platformTimingSafeEqual());"),
                "the {name} binding must call the runtime's `constantTimeEqualBytes`"
            );
            assert!(
                !src.contains("s.verify(\"HMAC\", key, mac"),
                "the {name} binding must not carry its own double-HMAC copy"
            );
        }
    }

    #[test]
    fn first_party_pins_are_exact() {
        for d in super::FIRST_PARTY_NPM {
            assert!(
                super::is_exact_version(d.version),
                "{} must be pinned exactly, not `{}`",
                d.package,
                d.version
            );
        }
        for range in [
            "^4.1.4", "~4.1.4", "4", "4.1", "*", "latest", ">=4.1.4", "4.x",
        ] {
            assert!(!super::is_exact_version(range), "{range}");
        }
        assert!(super::is_exact_version("4.1.4"));
    }

    use super::*;

    /// A synthetic registry with an experimental unit, an experimental item
    /// and an experimental operation inside stable units.
    const SYNTH: &[Unit] = &[
        Unit {
            name: "bynk",
            kind: UnitKind::Adapter,
            identity_path: "bynk.bynk",
            source: "adapter bynk {\n\texports capability { Clock, Fetch }\n\texports transparent { FetchError }\n}\n",
            binding: Binding::PerPlatform,
            id_block: 0,
            platform: None,
            env_providers: &[],
            stability: Stability::Stable,
            experimental: &["Fetch.stream"],
            extensible: &["FetchError"],
            instantiable: &[],
            singletons: &[],
        },
        Unit {
            name: "bynk.cloudflare",
            kind: UnitKind::Adapter,
            identity_path: "bynk/cloudflare.bynk",
            source: "adapter bynk.cloudflare {\n\texports capability { Kv, Ai }\n}\n",
            binding: Binding::None,
            id_block: 1,
            platform: Some(Platform::Cloudflare),
            env_providers: &[],
            stability: Stability::Stable,
            experimental: &["Ai"],
            extensible: &[],
            instantiable: &[],
            singletons: &[],
        },
        Unit {
            name: "bynk.cloudflare.d1",
            kind: UnitKind::Adapter,
            identity_path: "bynk/cloudflare/d1.bynk",
            source: "adapter bynk.cloudflare.d1 {\n\texports capability { D1 }\n}\n",
            binding: Binding::None,
            id_block: 2,
            platform: Some(Platform::Cloudflare),
            env_providers: &[],
            stability: Stability::Experimental,
            experimental: &[],
            extensible: &[],
            instantiable: &[],
            singletons: &[],
        },
        Unit {
            name: "bynk.text",
            kind: UnitKind::Commons,
            identity_path: "bynk/text.bynk",
            source: "commons bynk.text\n\ntype Slug = String\n\nfn shout(s: String) -> String {\n\ts\n}\n",
            binding: Binding::None,
            id_block: 3,
            platform: None,
            env_providers: &[],
            stability: Stability::Stable,
            experimental: &[],
            extensible: &[],
            instantiable: &[],
            singletons: &[],
        },
    ];

    #[test]
    fn item_paths_resolve_to_the_longest_unit() {
        let unit_of = |p| split_item_path_in(SYNTH, p).map(|(u, rest)| (u.name, rest));
        assert_eq!(unit_of("bynk"), Some(("bynk", "")));
        assert_eq!(unit_of("bynk.Fetch.send"), Some(("bynk", "Fetch.send")));
        assert_eq!(
            unit_of("bynk.cloudflare.Kv"),
            Some(("bynk.cloudflare", "Kv"))
        );
        assert_eq!(
            unit_of("bynk.cloudflare.d1.D1"),
            Some(("bynk.cloudflare.d1", "D1"))
        );
        assert_eq!(unit_of("bynkx"), None, "a whole-segment prefix only");
        assert_eq!(unit_of("user.unit"), None);
    }

    #[test]
    fn stability_follows_unit_item_and_operation() {
        let st = |p| stability_of_in(SYNTH, p);
        use Stability::*;
        assert_eq!(st("bynk.Clock"), Some(Stable));
        assert_eq!(st("bynk.Fetch.send"), Some(Stable));
        assert_eq!(
            st("bynk.Fetch.stream"),
            Some(Experimental),
            "an experimental operation"
        );
        assert_eq!(
            st("bynk.Fetch"),
            Some(Stable),
            "its capability stays stable"
        );
        assert_eq!(
            st("bynk.cloudflare.Ai"),
            Some(Experimental),
            "an experimental item"
        );
        assert_eq!(
            st("bynk.cloudflare.Ai.run"),
            Some(Experimental),
            "its operations too"
        );
        assert_eq!(st("bynk.cloudflare.Kv"), Some(Stable));
        assert_eq!(
            st("bynk.cloudflare.d1"),
            Some(Experimental),
            "an experimental unit"
        );
        assert_eq!(st("bynk.cloudflare.d1.D1.query"), Some(Experimental));
        assert_eq!(st("user.unit"), None);
    }

    #[test]
    fn allow_entries_cover_by_whole_segment_prefix() {
        let allow = vec![
            "bynk.cloudflare.Ai".to_string(),
            "bynk.cloudflare.d1".to_string(),
        ];
        assert!(allows(&allow, "bynk.cloudflare.Ai"));
        assert!(allows(&allow, "bynk.cloudflare.Ai.run"));
        assert!(allows(&allow, "bynk.cloudflare.d1.D1.query"));
        assert!(
            !allows(&allow, "bynk.cloudflare.AiX"),
            "not a segment prefix"
        );
        assert!(!allows(&allow, "bynk.Fetch.stream"));
        assert!(!allows(&[], "bynk.cloudflare.Ai"));
    }

    #[test]
    fn an_allow_entry_is_live_while_it_reaches_something_experimental() {
        let synth = experimental_items_in(SYNTH);
        let live = |e| allow_entry_is_live(&synth, e);
        assert!(live("bynk.cloudflare.Ai"));
        assert!(live("bynk.cloudflare.Ai.run"), "under an experimental item");
        assert!(live("bynk.cloudflare"), "contains an experimental item");
        assert!(live("bynk.Fetch.stream"));
        assert!(live("bynk"), "contains an experimental operation");
        assert!(!live("bynk.cloudflare.Kv"), "stable: a stale entry");
        assert!(!live("bynk.text"));
        assert_eq!(
            experimental_items_in(SYNTH),
            [
                "bynk.Fetch.stream",
                "bynk.cloudflare.Ai",
                "bynk.cloudflare.d1"
            ]
        );
    }

    #[test]
    fn exported_names_and_item_existence_come_from_the_sources() {
        assert_eq!(exported_names(&SYNTH[0]), ["Clock", "Fetch", "FetchError"]);
        // K5a (#2586): a list `bynk-fmt` wrapped, one name a line.
        let wrapped = Unit {
            source: "adapter bynk {\n\texports transparent {\n\t\tMethod,\n\t\tRedirect,\n\t}\n\texports capability { Fetch }\n}\n",
            ..SYNTH[0]
        };
        assert_eq!(exported_names(&wrapped), ["Method", "Redirect", "Fetch"]);
        assert_eq!(exported_names(&SYNTH[3]), ["Slug", "shout"]);
        let names = |p| names_first_party_item_in(SYNTH, p);
        assert!(names("bynk.cloudflare"));
        assert!(names("bynk.cloudflare.Ai"));
        assert!(
            names("bynk.cloudflare.Ai.run"),
            "an operation of an existing item"
        );
        assert!(names("bynk.text.shout"));
        assert!(!names("bynk.cloudflare.Aii"), "a typo");
        assert!(!names("user.unit"));
    }

    #[test]
    fn extensibility_is_by_unit_and_name() {
        assert!(is_extensible_in(SYNTH, "bynk", "FetchError"));
        assert!(
            !is_extensible_in(SYNTH, "user.app", "FetchError"),
            "a user's own FetchError"
        );
        assert!(!is_extensible_in(SYNTH, "bynk", "Method"));
    }

    /// #3300: the shipped one-per-Worker capabilities: `bynk.cloudflare`'s
    /// `Version`, bound as `CF_VERSION_METADATA` under `[version_metadata]`.
    /// Each is a capability its unit exports, is not also instantiable, has a
    /// provider that takes `env`, and that provider's default binding in the
    /// TypeScript is the registry's name, so a bare construction reads it.
    #[test]
    fn the_shipped_singletons_are_pinned() {
        let shipped: Vec<(&str, &str, &str, &str)> = UNITS
            .iter()
            .flat_map(|u| {
                u.singletons
                    .iter()
                    .map(move |s| (u.name, s.capability, s.binding, s.wrangler_table))
            })
            .collect();
        assert_eq!(
            shipped,
            [
                (
                    "bynk.cloudflare",
                    "Version",
                    "CF_VERSION_METADATA",
                    "version_metadata"
                ),
                ("bynk.cloudflare", "Ai", "AI", "ai"),
                ("bynk.cloudflare", "Images", "IMAGES", "images"),
                (
                    "bynk.cloudflare",
                    "AnalyticsSql",
                    "CF_ANALYTICS_SQL",
                    "analytics"
                ),
            ]
        );
        for u in UNITS {
            for s in u.singletons {
                assert!(
                    instantiable(u.name, s.capability).is_none(),
                    "{}",
                    s.capability
                );
                assert!(
                    u.source
                        .contains(&format!("capability {} {{", s.capability)),
                    "{} declares `{}`",
                    u.name,
                    s.capability
                );
                assert!(
                    provider_takes_env(u.name, &format!("Workers{}", s.capability)),
                    "`Workers{}` takes `env`",
                    s.capability
                );
                let Binding::Fixed { source, .. } = u.binding else {
                    panic!("{} has a fixed binding", u.name);
                };
                assert!(
                    source.contains(&format!("binding: string = \"{}\"", s.binding)),
                    "`Workers{}` defaults to `{}`",
                    s.capability,
                    s.binding
                );
            }
        }
        assert!(singleton("bynk.cloudflare", "Version").is_some());
        assert!(singleton("bynk.cloudflare", "Kv").is_none());
    }

    /// The shipped instantiable kinds: `bynk.cloudflare`'s `Kv` (S4a, #1966),
    /// binding as `KV_<NAME>` with no creation options, and its `Service`
    /// (interop I5, #1972), binding as `SERVICE_<NAME>` and naming its Worker
    /// with a required `@worker`, never usable bare. Each one is a capability
    /// its unit exports.
    #[test]
    fn the_shipped_instantiable_kinds_are_pinned() {
        let kinds: Vec<(&str, &str, &str)> = UNITS
            .iter()
            .flat_map(|u| {
                u.instantiable
                    .iter()
                    .map(move |i| (u.name, i.capability, i.binding_prefix))
            })
            .collect();
        assert_eq!(
            kinds,
            [
                // #3752: an upstream origin; it is reached with `fetch`, never bound.
                ("bynk", "Upstream", "UPSTREAM"),
                ("bynk.cloudflare", "Kv", "KV"),
                ("bynk.cloudflare", "Service", "SERVICE"),
                ("bynk.cloudflare", "R2", "R2"),
                ("bynk.cloudflare", "RateLimit", "RATELIMIT"),
                ("bynk.cloudflare", "Queue", "QUEUE"),
                ("bynk.cloudflare", "Analytics", "ANALYTICS"),
                ("bynk.cloudflare", "D1", "D1"),
                ("bynk.cloudflare", "EdgeCache", "EDGE_CACHE"),
                ("bynk.cloudflare", "Tcp", "TCP"),
                ("bynk.cloudflare", "StoredSecret", "SECRET"),
                ("bynk.cloudflare", "Email", "EMAIL"),
                ("bynk.cloudflare", "Postgres", "HYPERDRIVE"),
                ("bynk.cloudflare", "MySql", "HYPERDRIVE"),
                ("bynk.cloudflare", "Vectorize", "VECTORIZE"),
                ("bynk.cloudflare", "Container", "CONTAINER"),
                ("bynk.cloudflare", "AiSearch", "AI_SEARCH"),
                ("bynk.cloudflare", "MtlsCertificate", "MTLS")
            ]
        );
        let kv = instantiable("bynk.cloudflare", "Kv").expect("Kv is instantiable");
        assert!(kv.options.is_empty() && kv.required.is_empty() && kv.bare);
        let service = instantiable("bynk.cloudflare", "Service").expect("Service is instantiable");
        assert_eq!(service.option_names().collect::<Vec<_>>(), ["worker"]);
        assert_eq!(service.required, ["worker"]);
        assert!(!service.bare);
        let r2 = instantiable("bynk.cloudflare", "R2").expect("R2 is instantiable");
        assert_eq!(r2.option_names().collect::<Vec<_>>(), ["jurisdiction"]);
        assert!(r2.required.is_empty() && !r2.bare);
        let rl = instantiable("bynk.cloudflare", "RateLimit").expect("RateLimit is instantiable");
        assert_eq!(rl.option_kind("limit"), Some(OptionKind::PositiveInt));
        assert_eq!(rl.option_kind("period"), Some(OptionKind::Duration));
        assert_eq!(rl.required, ["limit", "period"]);
        assert!(!rl.bare);
        let queue = instantiable("bynk.cloudflare", "Queue").expect("Queue is instantiable");
        assert_eq!(queue.option_kind("name"), Some(OptionKind::Str));
        assert_eq!(queue.required, ["name"]);
        assert!(!queue.bare);
        let analytics =
            instantiable("bynk.cloudflare", "Analytics").expect("Analytics is instantiable");
        assert!(analytics.options.is_empty() && !analytics.bare);
        let edge = instantiable("bynk.cloudflare", "EdgeCache").expect("EdgeCache is instantiable");
        assert!(edge.options.is_empty() && !edge.bare);
        // #3301: a stored secret names its store and its secret, both
        // required, and is the one kind the deploy links and never creates.
        let stored =
            instantiable("bynk.cloudflare", "StoredSecret").expect("StoredSecret is instantiable");
        assert_eq!(
            stored.option_names().collect::<Vec<_>>(),
            ["store", "secret"]
        );
        assert_eq!(stored.required, ["store", "secret"]);
        assert!(!stored.bare && stored.linked);
        let linked: Vec<&str> = UNITS
            .iter()
            .flat_map(|u| u.instantiable.iter().filter(|i| i.linked))
            .map(|i| i.capability)
            .collect();
        assert_eq!(linked, ["StoredSecret", "AiSearch", "MtlsCertificate"]);
        // #3480: an AI Search instance names the instance, required, and is
        // linked like a stored secret.
        let search = instantiable("bynk.cloudflare", "AiSearch").expect("AiSearch is instantiable");
        assert_eq!(search.option_names().collect::<Vec<_>>(), ["instance"]);
        assert_eq!(search.required, ["instance"]);
        assert!(!search.bare && search.linked);
        // #3513 A: an mTLS certificate names the certificate, required, and is linked like
        // a stored secret.
        let mtls = instantiable("bynk.cloudflare", "MtlsCertificate")
            .expect("MtlsCertificate is instantiable");
        assert_eq!(mtls.option_names().collect::<Vec<_>>(), ["certificate"]);
        assert_eq!(mtls.required, ["certificate"]);
        assert!(!mtls.bare && mtls.linked);
        // #3302: an email instance takes three optional options and is not
        // linked.
        let email = instantiable("bynk.cloudflare", "Email").expect("Email is instantiable");
        assert_eq!(
            email.option_names().collect::<Vec<_>>(),
            ["to", "allowedRecipients", "allowedSenders"]
        );
        assert_eq!(
            email.option_kind("allowedSenders"),
            Some(OptionKind::StrList)
        );
        assert!(email.required.is_empty() && !email.bare && !email.linked);
        // Hyperdrive H1 (#3318): a Postgres instance takes no option, is
        // never bare, and is not linked.
        // Hyperdrive H5 (#3322): a MySql instance takes only `@tls`, is never
        // bare, is not linked, and shares Postgres's binding prefix.
        let my = instantiable("bynk.cloudflare", "MySql").expect("MySql is instantiable");
        assert_eq!(my.option_names().collect::<Vec<_>>(), ["tls"]);
        assert!(my.required.is_empty() && !my.bare && !my.linked);
        assert_eq!(MYSQL_BINDING_PREFIX, POSTGRES_BINDING_PREFIX);
        assert_eq!(MYSQL_TLS_MODES[0], ("required", "REQUIRED"));
        // #3479: a Vectorize instance states the index's fixed configuration,
        // both required; the metadata indexes are optional. Never bare, and
        // created by the deploy, so not linked.
        let vec = instantiable("bynk.cloudflare", "Vectorize").expect("Vectorize is instantiable");
        assert_eq!(
            vec.option_names().collect::<Vec<_>>(),
            ["dimensions", "metric", "indexed"]
        );
        assert_eq!(vec.option_kind("dimensions"), Some(OptionKind::PositiveInt));
        assert_eq!(vec.option_kind("indexed"), Some(OptionKind::StrList));
        assert_eq!(vec.required, ["dimensions", "metric"]);
        assert!(!vec.bare && !vec.linked);
        // #3477: a Container names its build and port, and may set the rest.
        let container =
            instantiable("bynk.cloudflare", "Container").expect("Container is instantiable");
        assert_eq!(
            container.option_names().collect::<Vec<_>>(),
            [
                "build",
                "port",
                "sleepAfter",
                "instanceType",
                "forward",
                "instances"
            ]
        );
        assert_eq!(
            container.option_kind("sleepAfter"),
            Some(OptionKind::Duration)
        );
        assert_eq!(container.required, ["build", "port"]);
        assert!(!container.bare && !container.linked);
        let pg = instantiable("bynk.cloudflare", "Postgres").expect("Postgres is instantiable");
        assert!(pg.options.is_empty() && pg.required.is_empty() && !pg.bare && !pg.linked);
        for u in UNITS {
            for i in u.instantiable {
                assert!(
                    i.required.iter().all(|r| i.option_kind(r).is_some()),
                    "{}.{}: a required option must be an option",
                    u.name,
                    i.capability
                );
            }
        }
        assert!(exported_names(unit("bynk.cloudflare").unwrap()).contains(&"Kv"));
        assert!(exported_names(unit("bynk.cloudflare").unwrap()).contains(&"Service"));
        assert_eq!(instantiable("bynk", "Clock"), None);
        assert_eq!(instantiable("bynk.cloudflare", "Nope"), None);
    }

    /// The shipped registry: every unit is stable (S3 ships the mechanism,
    /// #1963 Decision C) but `bynk.crypto` (K4), which is experimental until the
    /// first-party registry has signed with it in production, and
    /// `bynk.html.rewriter` (#3519), experimental while the rewriter is built. The one
    /// experimental item inside a stable unit is `bynk.cloudflare`'s `Service`
    /// (interop I5, #1972), and the growing enums are extensible. A slice that
    /// marks an item experimental updates this test, so the change is visible
    /// in review.
    #[test]
    fn the_shipped_stability_is_pinned() {
        for u in UNITS {
            let expected = if u.name == CRYPTO_UNIT
                || u.name == TESTING_UNIT
                || u.name == HTML_REWRITER_UNIT
            {
                Stability::Experimental
            } else {
                Stability::Stable
            };
            assert_eq!(u.stability, expected, "{}", u.name);
        }
        let mut shipped = experimental_items();
        shipped.retain(|i| i != TESTING_UNIT);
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
                // #3752 (D12): a method of a built-in type.
                "bynk.RequestHeaders.entries",
                // #5488: `String`'s four normalisation methods, behind one name.
                "bynk.String.normalise",
                // #3939: the `ApiKey` scheme, with its types and members behind it.
                "bynk.actor.ApiKey",
                // #918: typed headers on a webhook actor, and routing by them.
                "bynk.actor.envelope",
                // #5733: an agent's timers, a language form with no unit.
                "bynk.agent.timers",
                // #3328: `from email` and its types.
                "bynk.email",
                // #5698: an agent in a context function's `given`, a language form with no unit.
                "bynk.given.agents",
                // #3959: capability parameters, a language form with no unit.
                "bynk.given.parameters",
                "bynk.html.typed",
                // #3752 (D7): the pass-through route form.
                "bynk.http.ANY",
                // #3752 (D2): the rest segment, a route form.
                "bynk.http.rest",
                // The sql-prefix track (#5492): the `sql"…"` literal.
                "bynk.sql.typed",
                // #3517: `from tail` and its trace event types.
                "bynk.tail"
            ]
        );
        let extensible: Vec<(&str, &str)> = UNITS
            .iter()
            .flat_map(|u| u.extensible.iter().map(move |e| (u.name, *e)))
            .collect();
        assert_eq!(
            extensible,
            [
                ("bynk", "FetchError"),
                ("bynk", "Method"),
                ("bynk", "Redirect"),
                ("bynk", "UpstreamError"),
                ("bynk.cloudflare", "R2Condition"),
                ("bynk.cloudflare", "R2GetIf"),
                ("bynk.cloudflare", "KvExpiration"),
                ("bynk.cloudflare", "SqlError"),
                ("bynk.cloudflare", "EmailError"),
                ("bynk.cloudflare", "AiError"),
                ("bynk.cloudflare", "ImageFormat"),
                ("bynk.cloudflare", "ImageFit"),
                ("bynk.cloudflare", "ImagesError"),
                ("bynk.cloudflare", "AnalyticsSqlError"),
                ("bynk.cloudflare", "ChatRole"),
                ("bynk.cloudflare", "PgError"),
                ("bynk.cloudflare", "MySqlError"),
                ("bynk.cloudflare", "VectorError"),
                ("bynk.cloudflare", "ContainerError"),
                ("bynk.cloudflare", "SearchError"),
                ("bynk.cloudflare", "TcpError"),
                ("bynk.cloudflare", "TraceOutcome"),
                ("bynk.cloudflare", "TraceLevel"),
                ("bynk.crypto", "Digest"),
                ("bynk.crypto", "Signature"),
                ("bynk.crypto", "CryptoError"),
            ]
        );
        for (unit, name) in extensible {
            assert!(
                exported_names(self::unit(unit).unwrap()).contains(&name),
                "{unit} lists {name} as extensible but does not export it"
            );
        }
        assert!(names_first_party_item("bynk.cloudflare.Kv.list"));
        assert!(names_first_party_item("bynk.url.parse"));
        assert!(!names_first_party_item("bynk.cloudflare.Kvv"));
    }

    /// #1958: `WorkersKv` reads the namespace at the name every generated
    /// Worker declares it under (`[[kv_namespaces]] binding`, its `Env`), the
    /// one TypeScript literal no Rust constructor can supply. Since S4a (#1966)
    /// the name is a constructor parameter, so a derived capability's instance
    /// can pass its own; the bare `Kv`'s is the parameter's default.
    ///
    /// Matched as a whole identifier, then by its neighbours, so the test
    /// ignores formatting but not a rename: `KVX` is not `KV` (review of
    /// #1962).
    #[test]
    fn the_cloudflare_binding_reads_kv_binding_name() {
        let ident = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
        let src = CLOUDFLARE_BINDING;
        let uses: Vec<(&str, &str)> = src
            .match_indices(KV_BINDING_NAME)
            .map(|(at, name)| (&src[..at], &src[at + name.len()..]))
            .filter(|(before, after)| !before.ends_with(ident) && !after.starts_with(ident))
            .collect();
        assert!(
            uses.iter().any(|(b, a)| {
                b.trim_end().ends_with("binding: string = \"") && a.starts_with('"')
            }),
            "the constructor's `binding` no longer defaults to \"{KV_BINDING_NAME}\""
        );
        assert!(
            src.contains("?.[this.binding]"),
            "the namespace is no longer read at `env[binding]`"
        );
    }

    /// #3458: `bynk.testing` is the toolchain's own test support, so a build
    /// without the `test-support` feature (every release) does not know it, and
    /// `[unstable] allow = ["bynk.testing"]` names no standard-library item.
    #[cfg(not(feature = "test-support"))]
    #[test]
    fn a_release_does_not_contain_the_test_support_unit() {
        assert!(unit(TESTING_UNIT).is_none());
        assert!(!UNITS.iter().any(|u| u.name == TESTING_UNIT));
        assert!(!names_first_party_item(TESTING_UNIT));
    }

    /// A `uses` of a removed commons gets a note naming what replaces it; nothing else gets one; and a removed name is no live unit.
    #[test]
    fn a_removed_unit_has_a_note_and_is_not_live() {
        for (name, _) in REMOVED_UNITS {
            let note = removed_unit_note(name).expect("a removed unit has a note");
            assert!(
                note.contains(&format!("`{name}` is not part of the language")),
                "{note}"
            );
            assert!(unit(name).is_none(), "{name} is removed but still a unit");
        }
        assert_eq!(REMOVED_UNITS.len(), 4);
        assert_eq!(removed_unit_note("bynk.url"), None);
        assert_eq!(removed_unit_note("app.list"), None);
    }

    /// Each unit's `ExprId` block is permanent: emitted output and the
    /// process-wide parse cache depend on it. These are the blocks the
    /// hand-written injection used before the registry (S1, #1945); a new
    /// unit takes a new block and never moves one of these.
    #[test]
    fn id_blocks_are_pinned_and_distinct() {
        // `bynk.testing` (#3458) exists only with the `test-support` feature.
        let blocks: Vec<(&str, u32)> = UNITS
            .iter()
            .filter(|u| u.name != TESTING_UNIT)
            .map(|u| (u.name, u.id_block))
            .collect();
        assert_eq!(
            blocks,
            [
                ("bynk", 0),
                ("bynk.cloudflare", 1),
                ("bynk.locale", 6),
                ("bynk.locale.types", 5),
                ("bynk.crypto", 7),
                ("bynk.url", 8),
                ("bynk.ordering", 11),
                ("bynk.validation", 12),
                ("bynk.html", 13),
                ("bynk.decode", 14),
                ("bynk.html.rewriter", 16),
                ("bynk.range", 15),
            ]
        );
        for unit in UNITS {
            assert!(
                !REMOVED_ID_BLOCKS.contains(&unit.id_block),
                "{} takes the id block {}, which a removed unit held",
                unit.name,
                unit.id_block
            );
        }
        let mut sorted: Vec<u32> = UNITS.iter().map(|u| u.id_block).collect();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), UNITS.len(), "two units share an id block");
    }

    /// Hover and completion read [`FIRSTPARTY_SOURCES`] in order, so it is
    /// pinned to the order the hand-written list had.
    #[test]
    fn firstparty_sources_keep_their_order() {
        // `bynk.testing` (#3458) exists only with the `test-support` feature.
        let names: Vec<&str> = FIRSTPARTY_SOURCES
            .iter()
            .map(|(n, _)| *n)
            .filter(|n| *n != TESTING_UNIT)
            .collect();
        assert_eq!(
            names,
            [
                "bynk",
                "bynk.cloudflare",
                "bynk.locale",
                "bynk.locale.types",
                "bynk.crypto",
                "bynk.url",
                "bynk.ordering",
                "bynk.validation",
                "bynk.html",
                "bynk.decode",
                "bynk.html.rewriter",
                "bynk.range",
            ]
        );
        for (unit, (name, source)) in UNITS.iter().zip(FIRSTPARTY_SOURCES) {
            assert_eq!((unit.name, unit.source), (*name, *source));
        }
    }

    /// The views over the table answer as the hand-written matches did.
    #[test]
    fn metadata_views_match_the_previous_answers() {
        assert_eq!(platform_of("bynk.cloudflare"), Some(Platform::Cloudflare));
        for name in ["bynk", "bynk.url", "bynk.locale", "user.unit"] {
            assert_eq!(platform_of(name), None, "{name}");
        }
        assert!(provider_takes_env("bynk", "SecretsProvider"));
        assert!(provider_takes_env("bynk.cloudflare", "WorkersKv"));
        assert!(!provider_takes_env("bynk", "WorkersKv"));
        assert!(!provider_takes_env("bynk.cloudflare", "SecretsProvider"));
        assert!(!provider_takes_env("bynk", "ClockProvider"));
        assert!(!provider_takes_env("user.unit", "SecretsProvider"));
    }

    /// An adapter carries a binding and a commons does not, and every name and
    /// identity path is unique, every name inside the reserved prefix.
    #[test]
    fn entries_are_well_formed() {
        for u in UNITS {
            assert!(
                u.name == "bynk" || u.name.starts_with("bynk."),
                "{}",
                u.name
            );
            assert_eq!(
                UNITS.iter().filter(|o| o.name == u.name).count(),
                1,
                "{}",
                u.name
            );
            // Two entries under one identity path would be two parsed units
            // that diagnostics and emission cannot tell apart.
            assert_eq!(
                UNITS
                    .iter()
                    .filter(|o| o.identity_path == u.identity_path)
                    .count(),
                1,
                "{}",
                u.identity_path
            );
            match u.kind {
                UnitKind::Adapter => assert_ne!(u.binding, Binding::None, "{}", u.name),
                UnitKind::Commons => {
                    assert_eq!(u.binding, Binding::None, "{}", u.name);
                    assert!(u.env_providers.is_empty(), "{}", u.name);
                }
            }
        }
        assert_eq!(
            unit("bynk.cloudflare").and_then(|u| u.binding_for(Platform::Node)),
            Some((CLOUDFLARE_BINDING_FILENAME, CLOUDFLARE_BINDING))
        );
        assert_eq!(
            unit("bynk").and_then(|u| u.binding_for(Platform::Browser)),
            Some(("bynk-browser.ts", BYNK_BROWSER_BINDING))
        );
        assert_eq!(
            unit("bynk.url").and_then(|u| u.binding_for(Platform::Node)),
            None
        );
    }

    /// The three `bynk.crypto` bindings are one body with one marked region of
    /// platform difference (the constant-time comparison primitive). They are
    /// separate files because each ships alone, so this keeps them from drifting.
    #[test]
    fn the_crypto_bindings_differ_only_in_their_platform_region() {
        const START: &str = "// --- platform: constant-time comparison primitive";
        const END: &str = "// --- end platform";
        fn shared(src: &str) -> String {
            let (head, rest) = src.split_once(START).expect("platform region start");
            let (_, tail) = rest.split_once(END).expect("platform region end");
            // The second header line names the platform.
            let head = head.lines().skip(2).collect::<Vec<_>>().join("\n");
            format!("{head}\n{tail}")
        }
        let cloudflare = shared(CRYPTO_CLOUDFLARE_BINDING);
        assert_eq!(cloudflare, shared(CRYPTO_NODE_BINDING));
        assert_eq!(cloudflare, shared(CRYPTO_BROWSER_BINDING));
    }

    /// The hardcoded [`BYNK_SURFACE_CAPABILITIES`] must match the adapter's
    /// `exports capability { … }` line — otherwise the unknown-name quick-fix
    /// (#852) would offer a stale `consumes bynk { … }` set.
    #[test]
    fn bynk_surface_capabilities_match_the_adapter() {
        let src = BYNK_ADAPTER_SRC;
        // The list may span lines once `bynk-fmt` wraps it.
        let (_, after) = src
            .split_once("exports capability {")
            .expect("adapter declares `exports capability`");
        let (inner, _) = after.split_once('}').expect("braced capability list");
        let declared: Vec<&str> = inner
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(
            declared, BYNK_SURFACE_CAPABILITIES,
            "BYNK_SURFACE_CAPABILITIES is out of sync with bynk.bynk"
        );
    }

    /// #5621: an item with one gate is offered that entry, and a type several items use is offered
    /// each of theirs. An item with no gate of its own is its own entry.
    #[test]
    fn gate_choice_offers_every_entry_that_admits_an_item() {
        assert_eq!(
            gate_choice("bynk.cloudflare.R2Object"),
            "\"bynk.cloudflare.R2\""
        );
        let shared = gates_of("bynk.FetchOptions");
        assert!(shared.len() > 1, "{shared:?}");
        let choice = gate_choice("bynk.FetchOptions");
        assert!(choice.starts_with("one of "), "{choice}");
        for gate in shared {
            assert!(choice.contains(&format!("\"{gate}\"")), "{choice}");
        }
        assert_eq!(gates_of("bynk.cloudflare.R2"), ["bynk.cloudflare.R2"]);
    }

    /// #5621: a closed gate is found by its own name and by a name under it, never by a longer
    /// name that only starts the same way.
    #[test]
    fn closed_gate_covers_its_own_name_and_what_lies_under_it() {
        let closed = [ClosedGate {
            name: "bynk.cloudflare.Sample",
            outcome: GateOutcome::Stable,
            release: "1.2.0",
        }];
        let found = |entry| closed_gate(&closed, entry).map(|gate| gate.name);
        assert_eq!(
            found("bynk.cloudflare.Sample"),
            Some("bynk.cloudflare.Sample")
        );
        assert_eq!(
            found("bynk.cloudflare.Sample.part"),
            Some("bynk.cloudflare.Sample")
        );
        assert_eq!(found("bynk.cloudflare.Samples"), None);
    }
}
