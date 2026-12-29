# Envelope refinement: admission as one predicate over what verification produced, and discrimination over what the request carried

- **Status:** Settled (2 December 2026). The maintainer ruled on 2 December 2026 that #918 is
  resolved **before 1.0**, including its slice 2, the breaking removal of the claim-predicate
  catalogue (`hasClaim`, `claimEquals`), and answered every open question the same day; §12 records
  each answer. S0 to S4 shipped in 1.0. S5 and S6 shipped in 1.3
  behind `bynk.actor.envelope`; what building them settled is in
  [ADR 1283](../decisions/1283-envelope-ships-on-signature-actors-behind-one-gate.md). S7 shipped in
  github-hooks on 29 December 2026. S8 and S9 left the track for [#5728](https://github.com/bynk-lang/bynk/issues/5728) and [#5727](https://github.com/bynk-lang/bynk/issues/5727). The track now
  waits behind its gate, whose proof is on [#5714](https://github.com/bynk-lang/bynk/issues/5714).
- **Spine issue:** [#918](https://github.com/bynk-lang/bynk/issues/918).
- **Realises:** `design/bynk-design-notes.md` §6 (actor declarations as contracts, and the
  "authorisation invariants" and "replay and ordering" categories), §7 *Boundary validation via
  refined types* (which promises that "a header" is a trust boundary, the one clause the compiler
  never implemented), and §21 *Authentication scheme extensibility* (the half
  [ADR 0175](../decisions/0175-oidc-jwks-scheme.md) left open).
- **Posture:** Feature track per [ADR 0076](../decisions/0076-feature-track-posture.md). It
  qualifies on all three axes: it spans several increments (§10), its surface is not settled (§12),
  and it is the authentication and authorisation seam (§8).
- **Governing records:** [ADR 0080](../decisions/0080-actor-schemes-closed-nominal.md) (the closed
  scheme set), [ADR 0082](../decisions/0082-by-clause-verify-then-body-defaults.md) (verify, then
  body), [ADR 0089](../decisions/0089-signature-hmac-sha256-webhooks.md) (`Signature`),
  [ADR 0090](../decisions/0090-multi-actor-sum-dispatch.md) (sums),
  [ADR 0091](../decisions/0091-authorisation-invariants-refinement-actors.md) (refinement actors:
  the 401/403 split and the closed catalogue this track retires),
  [ADR 0189](../decisions/0189-three-where-predicate-tiers.md) (the three `where` tiers),
  [ADR 0985](../decisions/0985-bearer-claims.md) (`.claims` on a `Bearer` binder),
  [ADR 0932](../decisions/0932-typed-headers-record.md) (typed `headers`), and
  [ADR 0087](../decisions/0087-security-ci-posture.md) (bypass-class tests on every slice).
- **Not a build authorisation.** Merging this doc settles direction. Each slice in §10 is cut as an
  ordinary increment proposal, a sub-issue of the spine.

Facts about the repository are taken from `main` at `f49a27d7` and carry a file reference. Where the
spine issue's text has been overtaken by merged work, §3 says so.

---

## 1. The theme

Bynk's boundary can say *how* a party proved itself, but not *what its request carried*. An actor
declares a scheme and the compiler generates the verification. Everything else the request brought,
such as a header, is invisible to the language.

The forcing case is the inbound webhook. GitHub registers one URL, signs every delivery with one
secret, and sends a dozen event kinds to it, each with a different body shape, discriminated only by
`X-GitHub-Event`. `bynk-lang/github-hooks` runs in production on today's surface and shows the
workaround: one `@raw` route, a hand-read header, a deliberately small shared body envelope, and a
hand-written dedupe on `X-GitHub-Delivery` (spine comment of 3 November 2026).

The end state this track settles: **an actor's admission is one ordinary predicate over what
verification produced (identity and claims), and nothing else; what the request carried (declared
envelope fields) is read by a separate kind of predicate that selects among the handlers a route
carries, and never admits (D10); sibling handlers are discriminated by provably disjoint
predicates; and the closed claim catalogue is retired**, because a general predicate over typed
inputs supersedes it.

## 2. The current surface

### 2.1 Actor declarations

- `ActorDecl` has two clauses and a refinement form: `auth: Option<Ident>`, `auth_config`,
  `identity: Option<TypeRef>`, and `refinement: Option<ActorRefinement>` (`bynk-syntax/src/ast.rs:2307`).
- The body is a fixed, comma-separated pair: `auth = Scheme(...)`, then an optional
  `, identity = T`. `auth` and `identity` are grammar keywords, not author-named fields
  (`bynk-syntax/src/parser/declarations.rs:2712`, the body at `:2745`). So repeatable typed
  declarations do not fit it.
- The scheme set is closed and nominal (ADR 0080): `None`, `Internal`, `Bearer`, `Signature`,
  `Oidc`, `Foreign`, `SignedCookie`, `ApiKey` (`bynk-check/src/actors.rs:36`). mTLS, which the
  design notes §6 list, was never built.
- The refinement form `actor Admin = Base where <expr>` parses a **full expression**
  (`declarations.rs:2719`) and a static-semantics pass narrows it. ADR 0189 names this "tier 2".

### 2.2 The claim catalogue

- `ClaimPredicate` is `HasClaim(String) | ClaimEquals(String, String) | And | Or | Not`
  (`bynk-check/src/actors.rs:1443`). `parse_claim_predicate` recognises it and returns the first
  out-of-set span for `bynk.actor.refinement_predicate_unsupported` (`:1463`).
- The check requires the base to be a declared `Bearer` actor (`context_checks.rs:3356`,
  `bynk.actor.refinement_base_unsupported`) and the predicate to be in the set (`:3378`). So an
  **`Oidc` actor cannot be refined at all today**: it verifies a JWT and carries claims, but has no
  admission channel.
- The emitter lowers the predicate to a TypeScript expression at the seam
  (`bynk-emit/src/emitter/claim_predicate.rs:22`): `globalThis.Boolean(claims["n"])` for
  `hasClaim`, `(claims["n"] === "v")` for `claimEquals`. It is checked after the token verifies and
  before the identity mints (`bynk-emit/src/emitter/workers.rs:988`, and `workers_ws_auth.rs:121`
  for upgrades). Failure to verify is `401`; a failed predicate is `403`
  (`refused(failure, "Forbidden")`).
- **Semantics worth keeping in view:** `hasClaim` is JavaScript truthiness over any JSON value
  (`true`, a non-empty string, a non-zero number, and **every array and object, including `[]` and
  `{}`**, pass; `false`, `0`, `""`, `null` and an absent claim fail).
  `claimEquals` is strict string equality.

### 2.3 What else leans on the catalogue

This is wider than the spine issue says, and it is why the removal needs a migration story (§9).

| Consumer | Where | Dependency |
|---|---|---|
| Test-principal witnesses | `bynk-check/src/actors.rs:1690`–`1960` (`ClaimNeed`, `merge_need`, `claim_witnesses`, `claim_witness`, `claim_witness_js`) | An exact search over the closed vocabulary finds a claim set satisfying (or contradicting) a predicate, so `by Admin("root")` in a `system` case signs a token that passes the seam (ADR 0489). |
| `bynk token` | `bynk/src/token.rs:218` (`refinement_claims`) | Hand-mints a token carrying the witness claims. It refuses a predicate "outside `hasClaim`, `claimEquals`, `&&`, `||`, `!`". |
| Editor | `bynk-ide/src/symbols.rs:3247`, `:5695`; `bynk-ide/src/actor_refinement.rs:231` | Hover and symbol tests spell the catalogue. |
| Grammar and spec | `tree-sitter-bynk/grammar.js:1515`; `site/src/content/docs/reference/{grammar.md,actors.md,spec/static-semantics.md,spec/syntactic-grammar.md}`; `book/guides/actors/authorisation.md` | Prose and examples. |
| Diagnostics | `bynk-syntax/src/diagnostics.rs:354`–`366`; three generated JSON pages under `site/src/generated/diagnostics/` | The `explain` text and examples for `refinement_base_unsupported`, `refinement_in_sum` and `refinement_predicate_unsupported`. |
| Examples and fixtures | `examples/feature-flags/src/flags.bynk:15`; `bynk-driver/src/smoke.rs:848`; 23 fixture and test files under `bynk-tests/tests/fixtures/` and `bynk-tests/tests/system/refinement_auth.rs` | Source that must migrate. |

### 2.4 The rest of the admission surface

- `Caller`, `Producer` and `Sender` are already refinement bases with **their own closed,
  capitalised descriptors**: `IsContext(a.b, …)` ([ADR 0901](../decisions/0901-caller-refinement-is-context.md),
  `actors.rs:1503`), the same over `Producer` ([ADR 1048](../decisions/1048-producer-refinement-names-producing-contexts.md)),
  and `Dmarc(DmarcPass, …)` ([ADR 0994](../decisions/0994-email-sender-refinement.md),
  `actors.rs:1543`). They reuse `&&`, `||`, `!`. They are decided at compile time (the call graph) or
  by enumerating a three-value verdict, and `refinement_in_sum` already exempts them
  (`context_checks.rs:2222`).
- A `Bearer` or `Oidc` binder exposes `.claims: TokenClaims` with two methods: `get(name)`, which
  returns `Option[String]` for a JSON string and `None` for anything else, and `has(name)`, which is
  presence of any type (ADR 0985; `bynk-check/src/checker/expressions.rs:4165`,
  `actors.rs:681`). So the claims are already readable in a handler body, just not at the seam.

### 2.5 Sums, routes and signatures

- A sum's peers are told apart by scheme; two of one scheme are `bynk.actor.duplicate_sum_scheme`;
  a `None` peer must come last (`bynk.actor.unreachable_sum_arm`); a refinement is not a peer
  (`bynk.actor.refinement_in_sum`) (`context_checks.rs:2237`, `:2417`–`:2430`). ADR 0090 states
  that the compiler does not reason about predicate-level disjointness.
- Two handlers with one method and path are `bynk.http.duplicate_route`
  (`context_checks.rs:3903`).
- A `Signature` handler must take a `body` (`bynk.actor.signature_requires_body`,
  `context_checks.rs:2366`) and cannot stream it (`bynk.http.stream_body_signature`). A binder on a
  `Signature` actor is not allowed, its identity being `()`.
- Verification is generated, fail-closed, and runs before the body (ADRs 0082, 0085, 0089, 0175).

## 3. What has changed since the issue was written

1. **Typed `headers: T` has shipped** (#3911, ADR 0932; ADR 0987 refuses fields a binder already
   consumes). A handler can already decode and validate headers into a record with a `400` naming
   `headers.<field>`. It is a handler input, not an actor input, and runs after the actor's check.
   The envelope clause must **reuse this decoder** rather than add a second (§5, D5).
2. **`Idempotency.claim` has shipped** (#2840). The issue's slice 4 (S7 here) is no longer contingent: what is left is
   only that the delivery id becomes a declared, typed envelope field.
3. **The `IsContext`, `Dmarc`, `.claims` and `ApiKey` work the issue lists as "leaning on #918" has
   shipped** (#3890, #3899, #3888, #3937, #3939; ADRs 0901, 1048, 0994, 0985 and the api-keys
   track). Each followed this track's provisional case rule. What remains gated is api-keys slice 6
   (scopes, `design/tracks/api-keys.md` §14 and §16 Q6).
4. **#540 is closed.** The issue's request to settle the Foundations layer boundary "against #540"
   needs a new home (§12, Q12).

## 4. Findings that shape the design

**F1. The break needs less new surface than the issue assumes.** The issue makes typed claims
(`claims = <Record>`) the replacement for the catalogue. But `.claims: TokenClaims` already exists
(ADR 0985), and `claimEquals("n","v")` is exactly `claims.get("n") == Some("v")`. What is
missing is only the **seam-time evaluation of an open predicate** and a way to read a non-string
claim. Typed claims become an additive, opt-in improvement rather than a prerequisite (D7).

**F2. The break is not freeze-critical in the same way as the envelope.** Retiring the catalogue
needs nothing from the envelope clause. Slice 2 can therefore ship first. The envelope, discrimination
and delivery-id slices are all additive (new clause, new bases, relaxed diagnostics), so they cannot
break a 1.0 program, but the ruling still wants them settled before 1.0 (§10).

**F3. Migration is not mechanical for `hasClaim`.** `hasClaim("admin")` admits `admin: true`,
`"yes"`, `1`, and any array or object (`groups: []` included). `TokenClaims.get` returns `None` for
all but the string, and `has` admits `admin: false`, `0`, `""` and `null`. A naive rewrite to
`claims.has("admin")` **widens admission**, a fail-open change on a security surface. A rewrite to a
boolean test **narrows** it and locks out every caller whose claim is an array, which is the most common
shape an identity provider issues for this check (`groups`, `roles`, `amr`). No single rewrite is right
without knowing the claim's JSON type, which the source does not say. Worse, **negation flips the direction**: a rewrite that narrows `hasClaim`
makes `!hasClaim("x")` *wider*. The code action has to respect this (§9).

**F4. The two-tier end state is partial.** ADR 0189's tier 2 does not disappear. After this track
the claim catalogue is gone, but `IsContext` and `Dmarc` remain closed capitalised descriptors
because they are decided at compile time or by enumeration (§2.4, D8). The honest end state is
"an actor refinement over a token-carrying base is an open predicate; over a platform-identity base
it is a closed descriptor". ADR 0189 is superseded in part, not wholly.

**F5. Verification is arm-independent, which makes route-level discrimination safe.** Sibling
handlers on one route share their base actor, so the HMAC or JWT check, its secret and its failure
(`401`) are identical for every arm. Discrimination happens after verification and cannot change
it. A sum cannot offer that (each arm brings its own verifier), which is why D9 prefers route level.

**F6. The discriminant is attacker-chosen even on a valid signature.** GitHub's HMAC covers the
body, not `X-GitHub-Event`. No current scheme integrity-protects an arbitrary header (`Signature`
signs only the timestamp header it is told to). So an envelope fact can **select among handlers
the caller is already admitted to; it cannot be what admits them**. D10 makes that structural.

## 5. The target design

```bynk
// Admission over verified claims: the catalogue's replacement (slices 1 to 4).
actor User { auth = Bearer(secret = "JWT_KEY"), identity = UserId }
actor Admin = User where claims.get("role") is Some(r) && r == "admin"

// A webhook actor that declares the request facts it reads (slices 5 to 7).
actor GitHub {
  auth = Signature(secret = "APP_WEBHOOK_SECRET", header = "X-Hub-Signature-256")
  envelope event: String = Header("X-GitHub-Event")
  envelope delivery: DeliveryId = Header("X-GitHub-Delivery")
}
actor Push        = GitHub where event == "push"
actor PullRequest = GitHub where event == "pull_request"

service Hooks from http {
  on POST("/github") (body: PushEvent)        -> Effect[HttpResult[()]] by p: Push        { ... }
  on POST("/github") (body: PullRequestEvent) -> Effect[HttpResult[()]] by p: PullRequest { ... }
  on POST("/github") ()                       -> Effect[HttpResult[()]] by g: GitHub      { Ok(()) }
}
```

Four commitments, in the order they bind:

1. **Verification stays closed, compiler-owned, widened only by the scheme enum.** No predicate
   influences verification.
2. **Admission is scheme-independent and predicate-shaped.** A refinement's `where` is an open
   pure `Bool` expression whose scope is *what the base's seam produced* (`identity`, `claims`, and
   later a scheme's own outputs) and, for discrimination only, *the declared envelope fields*.
3. **Two failure channels, never conflated.** `401`: not verified, or the verified token does not
   project into the declared identity. `403`: verified but the admission predicate is false.
   *Next arm, then the catch-all*: a discriminator did not match. An unmatched event is never a 4xx.
4. **Verify, project identity, envelope, predicate, body.** Strictly in that order: verification (`401`),
   then the identity projection (`401`), then the envelope decode (`400`), then the predicate (`403`), then
   the body. An author-supplied predicate or refined-type check never runs over unauthenticated input. The
   identity projection runs **only when the handler has a binder or the predicate reads `identity`**
   (today it mints only with a binder, `workers.rs:995`), so a binder-less handler whose predicate does not
   mention `identity` is unchanged. Where the projection does now run before the predicate, precedence
   **changes** from today (the predicate runs first, `workers.rs:988`–`1009`): a token that fails both the
   predicate and the identity projection answers `403` today and `401` after. S1 records and tests that case.
   The alternative is to drop `identity` from the predicate scope at 1.0; this doc prefers the order change,
   because a predicate over the caller's identity is the common case. §7 states the same single order.

## 6. Decisions

Each decision gives options and a recommendation. The **ADRs to land up front** are marked ▲.

### D1 ▲ The organising commitment: verification is closed, admission is open

- **A (recommended).** Verification is closed and widened only by enum ([ADR 0080](../decisions/0080-actor-schemes-closed-nominal.md)
  and [0175](../decisions/0175-oidc-jwks-scheme.md) unchanged). Admission is scheme-independent and
  predicate-shaped. A proposal that lets a predicate influence verification is out of bounds on
  this ADR alone.
- **B.** Keep admission coupled to the Bearer mechanism (ADR 0091's coupling) and add each base's
  predicate by hand. Rejected: that is the path that produced `IsContext`, `Dmarc` and the pending
  `Scope(…)`, one closed section per base.

The anti-`Verifier[T]` argument (0085, 0091, 0175) is that app-authored code must not decide *who
you are*. None of it applies to an expression that only decides *what a verified party may do*,
because the verified party is already established. This is the sentence the ADR must carry.

### D2 ▲ Actor body: both separators, `envelope` as a repeatable clause

- **A (recommended).** Accept commas **or** newlines between entries (trailing separator allowed);
  `bynk fmt` emits the newline form. Existing programs keep compiling unchanged, so this is
  additive and needs no migration.
- **B.** Move to newline-only, as `agent_decl` does. A breaking change to a Foundations-layer
  surface, needing its own migration, for no gain A does not give.
- **C.** Keep commas and add `envelope` as another comma entry. Works, but a repeatable typed
  declaration reads badly on one line.

### D3 ▲ The envelope clause: per-field keyword, not a section

- **A (recommended).** `envelope <name>: <Type> = <Source>(...)`, one per field, after `auth` and
  `identity`, in the shape of `store`. Each field can carry its own doc and annotation, and the
  checker gets one declaration per symbol.
- **B.** An `envelope { … }` block. One more nested grammar for no extra expressiveness.

Envelope fields are **request facts**; `auth`, `identity` and claims are **scheme outputs**. The split
is in the grammar, not prose, because it is what makes admission scheme-independent rather than merely
permitted. A field named `identity` or `claims` is refused (`bynk.actor.envelope_name_reserved`).

### D4 The source vocabulary and its admission criteria

- **A (recommended).** `Header(name)` only at 1.0. A new source is admissible only if it is (i) a
  fact about the inbound request visible before the body is parsed, (ii) decodable to one typed
  value by the shared decoder (D5), and (iii) not already owned by a Foundations surface. `Method`
  and `Path` fail (iii): routing already discriminates on them. `Query` and `Cookie` pass but are
  deferred: adding an enum member later is additive.
- **B.** `Header | Query | Cookie` now. Wider surface frozen at 1.0 with no forcing case.

`cors`, `security` and `limits` are **not** re-expressed over this seam, and the ADR should say so.
They are service-level policy over the response and the connection, not facts the handler or the
predicate reads. Envelope is HTTP only: on `queue`, `email` and the rest, the prelude actors
(`Producer`, `Sender`) already carry the platform's facts, and an `envelope` clause there is
`bynk.actor.envelope_http_only`.

### D5 The decoder is shared with typed headers

An envelope `Header(...)` field decodes with the same routine as ADR 0932 `headers: T`: names compare
without case, `@name` rules and `List` splitting apply, and a failure is a `400` naming the field. One
text-to-typed decoding in the checker and runtime, not two. An optional header is an `Option[T]` field;
a missing required header is `400` (the spine's field report asks for this, issue comment of 3 November).

### D6 ▲ The admission predicate: an open pure expression, fail-closed

- **A (recommended).** The `where` of a refinement over a token-carrying base is a pure `Bool`
  expression: literals, field access on `identity` and `claims`, comparisons, `&&`/`||`/`!`, `is`
  patterns, and built-in pure kernel methods. No effects, no capability, no user function calls at
  1.0 (an additive extension later). Lowered inline at the seam. An evaluation failure is **`403`,
  never allow** (the try/catch is in the emitted seam, not trusted to the expression's totality).
- **B.** A named sub-grammar (comparisons and `&&`/`||`/`!` only). Decidable, but it re-creates a
  closed catalogue the track exists to retire.

`claims.scope is Some(s) && s == "…"` is already expressible: `is` collects depth-1 payload bindings
and `collect_is_bindings_into` recurses through `BinOp::And` (spine, question 7).

### D7 Reading claims: `TokenClaims` now, typed `claims = R` later and opt-in

- **A (recommended).** The predicate reads `claims` as the existing `TokenClaims` (ADR 0985), plus
  **`getBool(name): Option[Bool]`** so a boolean claim is expressible, and a **list reader**
  (`getList(name)`, spelling per the checker) that is `Some` for an array of strings, `[]` included (an array holding a non-string is `None`, which fails closed), because
  `hasClaim` admits an empty array and a presence test and a non-empty test are different replacements
  (a non-empty test composes from the reader). A typed `claims = <Record>`
  clause is a later, **opt-in, additive** improvement: an actor that declares none keeps `TokenClaims`,
  so no program changes meaning. Projection semantics, for the ADR to fix now so the later slice does not
  reopen it: verified claims are constructed *through* the record, refined fields validated, undeclared
  claims dropped; an optional claim is an `Option[T]` field; a projection failure is **`401`**, consistent
  with the identity's own refinement failing today (`workers.rs`, `__bynkCheck` then `refused(…, "Unauthorized")`).
- **B.** Typed claims first, as the issue proposes. Larger, and not needed to remove the catalogue (F1).
- **C.** Neither: leave the predicate on `claims.has(...)` only. Rejected: it cannot express a boolean
  claim, and F3 shows the resulting rewrite would widen admission.

### D8 Closed descriptors stay for platform-identity bases

`IsContext` (compile-time against the call graph, `bynk.actor.caller_not_admitted`) and `Dmarc` (enumerated
verdicts) keep their capitalised closed form. Their arguments are **names**, which the compile-time check
depends on (issue comment of 22 November), and re-expressing them as `identity in [shop.admin]` would
lose that. They are not retired and not part of the break. ADR 0189 gains an amendment: tier 2 is "closed
descriptors over platform-identity bases"; the claim catalogue is gone.

### D9 ▲ Where discrimination lands: route level first, the sum stays open

- **A (recommended).** Sibling handlers on one method and path, each `by` a refinement of the **same
  base**. `bynk.http.duplicate_route` widens to "conflict unless the `by` refinements are provably
  disjoint" (§6, D11). Strictly fewer changes, and verification stays arm-independent (F5).
- **B.** A sum of sibling refinements with per-arm `body =`, `duplicate_sum_scheme` widened,
  `refinement_in_sum` retired. Arguably better modelling (a discriminant implies a payload shape) but
  each arm may bring a different verifier, which is the hard part. The widenings in B are all *relaxations*
  of diagnostics, so B stays additive after 1.0. A does not foreclose it: the disjointness rule and catch-all
  are defined over "a set of arms" and B reuses them.

### D10 ▲ Envelope facts discriminate; they never admit

This closes the sharpest threat-model question structurally (F6).

- **A (recommended).** A refinement predicate is **either** an *admission predicate* (reads `identity` and
  `claims`; `403` on false) **or** a *discriminator* (reads envelope fields only; a mismatch falls to the
  next arm). Mixing the two in one predicate is `bynk.actor.predicate_mixes_admission_and_envelope`. The
  check is by inspection: which names the expression mentions. Both can compose by refining a refinement
  only if a later slice allows it; until then an author who needs both writes the claim test in the handler.
- **B.** Allow mixing and trust the author. Rejected: it puts a spoofable header into a `403` decision.
- **C.** Allow mixing but only for fields a scheme provably covers. No scheme covers an arbitrary header
  today, so this is A with a dormant extension point. Revisit if one does.

### D11 ▲ Disjointness is decidable by inspection only

The compiler does not reason about predicates in general (ADR 0090's bar, kept). Two sibling discriminators
are disjoint **iff** there is one envelope field `f` such that each predicate is, or has a top-level `&&`
conjunct that is, `f == L` or an `||` of such equalities, and the two literal sets are disjoint. That is the
whole rule, checkable by eye.

- **Floor (recommended):** `==` against a string literal, `||` of equalities, `&&` with other conjuncts on
  other fields. For an `Option[T]` discriminant field (D12) the literal is `Some("…")` or `None`, and `None`
  is one more literal: it is disjoint from every `Some("…")`, so `event == None` and `event == Some("push")`
  are provably disjoint arms.
- **Not admitted:** `!=`, ranges, `is` patterns, any other form. A sibling pair outside the form is
  `bynk.http.discriminator_overlap_unproven`, naming both arms and the rule, rather than a silent order
  dependence. **The catch-all (D12) is exempt** from this check: it overlaps every discriminator by design
  and is correct only because it comes last.

### D12 ▲ The unmatched kind is a mandatory, author-written catch-all

An event no handler claims must never be a 4xx: a provider retries, then disables the webhook. `401` is false
(the sender authenticated) and `403` is false (it is not forbidden).

- **A (recommended).** A discriminated route **must** end in an unrefined arm over the base, reusing the
  existing must-come-last reachability rule one level down (`bynk.actor.unreachable_sum_arm`'s logic).
  Missing is `bynk.http.discriminated_route_no_catch_all`. The arm chooses its own status, so `204` or the
  `400` the field report wants for an *unknown* header value are both the author's. A *missing* required
  discriminant header is different: under D5 it is already a `400` at decode time, before any arm is
  selected, so the catch-all never sees it. An author who wants a missing header to reach the catch-all
  declares the field `Option[T]`; the discriminator then compares the option (`event == Some("push")`),
  not a bare string literal, and D11's form is read with the `Some` wrapper. Silence here is the
  production failure the feature exists to prevent, so it is loud.
- **B.** An implicit `204`. Convenient, but hides the one decision that matters operationally.

Relaxations that follow: `bynk.actor.signature_requires_body` goes away for an arm that does not read
the body, because the HMAC is verified over raw bytes whether or not an arm parses them. Body parsing becomes
**per arm and lazy**, so an event with no arm, or a catch-all that only records, never parses the body
(spine comment, point 4). `stream_body_signature` stays.

### D13 ▲ The predicate case rule, stated normatively

**Capitalised** identifiers are closed constructors or descriptors, valid in type position and never values:
`Matches`, `NonEmpty`, `Signature`, `Oidc`, `IsContext`, `Dmarc`. **Lowercase** identifiers are ordinary value
expressions. Under it `hasClaim` and `claimEquals` are the outliers, which is plausibly why they read as tier 3
when they were tier 2. The audit of anything else violating the rule is a docs-only slice (S0), run before
anything is frozen.

### D14 Secret sourcing is out of scope, with a reason

`Bearer(secret = "<ENV>")` bakes an environment-variable name into the contract (ADR 0175 B). It is **not**
freeze-critical here: the string form can stay accepted for ever and any better form is an additional spelling.
The track says so rather than deferring silently. `Oidc` already takes public parameters only.

### D15 mTLS and `ApiKey` scopes

- **mTLS** is named and deferred. It is a new `Scheme` member (additive by ADR 0080) needing platform setup
  Bynk does not manage (`request.cf.tlsClientAuth` on a zone with API Shield). It is not part of #918.
- **`ApiKey` scopes** (api-keys Q6) get the rule this track provides: an admission predicate reads what the
  scheme's seam produced. The api-keys slice 6 then specifies a `scopes` output of the `ApiKey` seam and uses
  an ordinary predicate, with no `Scope(…)` descriptor. That track owns the output; this one owns the rule.

## 7. Architecture notes

- **One seam, one lowering.** The seam already evaluates a lowered boolean after verification
  (`workers.rs:988`). The open predicate lowers through the existing expression emitter into the same
  position and the same `403`. `claim_predicate.rs` is deleted in slice 4, not extended.
- **Fail-closed evaluation.** The emitted guard is `try { allowed = <expr> } catch { allowed = false }`, and
  the checker rejects anything that could diverge or perform an effect (D6).
- **Binder.** A refinement's binder carries its base's identity and claims, as it does today (ADR 0985). A
  `Signature` binder, forbidden today, yields the **envelope** (D3); the identity stays `()`.
- **Ordering at the seam.** Verify, then project the identity (only when there is a binder or the predicate
  reads `identity`), then decode the envelope, then evaluate the predicate or select the arm, then parse the
  arm's body. Envelope refined types (including a `Matches`) therefore never run over an
  unauthenticated request.

## 8. Threat model

**Assets.** The authentication decision (`401`), the authorisation decision (`403`), and, new here, the routing
decision: which handler and which body type a verified request reaches.

**Adversary.** An unauthenticated caller; a caller with a valid credential for a *different* admission class;
and, for webhooks, a party who can replay or craft a request with attacker-chosen headers.

| Risk | Resolution |
|---|---|
| Discriminant is not integrity-protected (F6) | D10: envelope facts select a handler, never admit. A mismatched body then fails its own typed validation (`400`). |
| Author predicate or `Matches` runs over unauthenticated input (ReDoS; [ADR 0223](../decisions/0223-matches-no-nested-quantifiers.md) is conservative, not total) | §7 ordering: strictly after verification. Nothing author-supplied runs pre-authentication. |
| Opening the predicate surface softens the `401` channel | D1: no predicate reaches verification. D6: evaluation failure is `403`, never allow. Projection failure is `401`, consistent with identity refinement. |
| Routing on a header widens the router's attack surface | D11 and D12: disjointness is checkable, and the catch-all makes dispatch total. |
| An unknown kind causes a 4xx, so the provider disables the webhook | D12: mandatory catch-all; an availability property, not only an operational one. |
| Migration widens admission (F3) | §9: the code action fixes only `claimEquals`, which is exact; a `hasClaim` is never fixed automatically, because no single replacement preserves its admitted set. |

**Standing guards (ADR 0087).** Every slice carries behavioural bypass-class tests extending
`refinement_auth.rs`, `signature_auth.rs`, `oidc_auth.rs` and `multi_actor_sum.rs`. Cases that must exist:
unverified with a satisfying predicate (`401`); verified with a false predicate (`403`); an `admin: false`,
`admin: "yes"`, `admin: 1`, `admin: null`, `admin: 0`, `admin: ""`, `groups: []`, `groups: ["a"]`,
`admin: {}` and absent-claim matrix against every suggested `hasClaim` replacement; a spoofed
discriminant against a valid signature; no arm matches (catch-all, not 4xx); wrong arm selected; predicate
evaluation throws (`403`).

## 9. Migration story for the breaking removal

The break is `hasClaim` and `claimEquals` ceasing to parse as predicates. It happens in a pre-1.0 minor, so it
is allowed, but the freeze makes this the last chance, so the path is deliberately gentle.

### 9.1 Two releases, not one

1. **Deprecation release (slice 2).** The open predicate ships. `hasClaim` and `claimEquals` still compile but
   emit **`bynk.actor.claim_predicate_deprecated`**, a warning with a machine-applicable fix. The repository
   already has this pattern (`bynk.list.deprecated_function`: "warning; auto-fixable",
   `bynk-syntax/src/diagnostics.rs:10316`).
2. **Removal release (slice 4).** The catalogue is gone. The old spelling is the error
   **`bynk.actor.claim_predicate_retired`**, which recognises the old call shapes so it can still offer the
   same fix and a `bynk explain` page saying what to write instead. It does not fall through to the generic
   `refinement_predicate_unsupported`, whose text is rewritten (it no longer says "closed set").

If the release schedule leaves only one release before the freeze, fold both into one: the retired error with the
fix attached. The fix, not the warning window, is the load-bearing part.

### 9.2 The code action and its safety rule

| Old | New | Exact? |
|---|---|---|
| `claimEquals("n", "v")` | `claims.get("n") == Some("v")` | Yes: `get` is `Some` only for a JSON string, and `===` is string equality. It binds nothing, so two of them compose under `&&`. |
| `hasClaim("n")` | no single rewrite; the diagnostic suggests one per JSON type: `claims.getBool("n") == Some(true)` for a boolean, a list reader for an array (spelling per the checker), `claims.has("n")` only where presence is what is meant | **No.** A boolean test is narrower and locks out string, number, array and object claims; `has` is wider (it admits `false`, `0`, `""` and `null`). |
| `&&`, `\|\|` | the operands rewritten, same combinator, **each parenthesised** under `\|\|` or `!` | Exact if each operand is. |
| `!(p)` | `!(…)` over the rewritten `p`, parenthesised | Exact if `p` is, and only offered when `p` contains no `hasClaim`. |

The rule: **the automatic fix is exact or absent, and never widens admission.** It is offered only for a
predicate built entirely from `claimEquals`, `&&`, `||` and `!`. **A predicate containing any `hasClaim`
gets no fix for the whole predicate**, including `claimEquals("r","ops") && hasClaim("admin")`: a partial fix
would leave output that becomes an error in the removal release. A `hasClaim` is never fixed automatically:
the claim's JSON type is unknown, and a wrong guess either locks out every array-claim caller or admits
`admin: false`. The diagnostic names the type-specific
rewrites and the upgrading notes (§9.4) tell people to check their tokens. Failing closed is the safe
direction, but it is only a choice the author can make.

### 9.3 Tooling that moves with it

- **`bynk token` and `system` test witnesses.** The witness search (`actors.rs:1690`–`1960`) is retargeted at the
  emitted `claimEquals` shape **and** the per-type `hasClaim` replacements the diagnostic suggests
  (`getBool(n) == Some(true)` witnesses `n: true`, the list reader a non-empty array, `has(n)` any present
  value), with `&&`, `||` and `!`, so existing tests and hand-minted tokens keep working, including for the
  actors the manual `hasClaim` migration hits hardest. For any other predicate, `bynk token` and a `system` case say so and ask for
  explicit claims (`--claim`, or `by User("ada", TokenClaims.of([…]))`, ADR 0985 D). The exact-search code is kept,
  not deleted.
- **Editor.** Hover and symbol text and the `actor_refinement.rs` tests move to the new spelling; the fix is
  offered as a quick-fix on the deprecation warning.
- **Grammar and docs.** `tree-sitter-bynk/grammar.js:1515` comment, `reference/actors.md`, `reference/grammar.md`,
  both spec chapters, the authorisation guide, `examples/feature-flags/src/flags.bynk`, `smoke.rs:848` and the
  fixtures listed in §2.3 migrate in the removal slice. The three `explain` pages are rewritten.

### 9.4 Upgrading notes (text for the release page)

> **Claim predicates.** `hasClaim` and `claimEquals` are retired. A refinement actor's `where` is now an
> ordinary expression over `claims`. Run `bynk check --fix=bynk.actor.claim_predicate_deprecated` (the warning release) or
> `--fix=bynk.actor.claim_predicate_retired` (the removal release), or accept the editor quick-fix, to rewrite
> `claimEquals`. `claimEquals("role", "ops")` becomes `claims.get("role") == Some("ops")` and means exactly the
> same. `hasClaim("n")` is **not** rewritten for you: it admits a boolean `true`, a non-empty string, a non-zero
> number and every array or object (an empty `groups: []` included), and no single replacement matches that.
> Write the test for the claim's actual type: `claims.getBool` for a boolean, the list reader for an array,
> `claims.has` for presence alone. Check the tokens your identity provider issues, in particular array-valued
> `groups`, `roles` and `amr` claims. A `hasClaim` inside `!(…)` needs the same decision, and a wrong guess there
> widens admission. An `Oidc` actor can now be
> refined in the same way.

## 10. Slice plan

Order differs from the issue's: the **break comes first** (F2), because it is freeze-critical, it needs nothing
from the envelope, and it unblocks api-keys slice 6. Everything after it is additive.

| # | Slice | Acceptance criterion |
|---|---|---|
| S0 | **ADRs and the case-rule audit.** Land the ▲ ADRs (D1, D2, D3, D6 with D7's projection rule, D9 to D13) and amend ADR 0189; audit the language for case-rule violations. | The ADRs are merged and cited by every later slice; the audit lists every lowercase predicate-position name and states for each whether it conforms. Docs only. |
| S1 | **Admission predicate at the seam.** An open pure predicate over `identity` and `claims` on a `Bearer` base, lowered at the seam, fail-closed; `TokenClaims.getBool` and a list reader; the seam order of §5 (identity projects before the predicate). | The `refinement_auth.rs` trichotomy (`401`/`403`/allow) passes for the new form, including a predicate that throws (`403`) and a token failing both the predicate and the identity projection (`401`, the recorded precedence change), with no catalogue code touched. |
| S2 | **Deprecate the catalogue, with the fix.** `claim_predicate_deprecated` and its code action; relax `refinement_base_unsupported` so an `Oidc` actor can be refined. | A matrix test shows every `claimEquals` shape rewrites to a predicate admitting exactly the same token set, and that a `hasClaim` is never fixed automatically; the claim matrix of §8 (`false`, `"yes"`, `1`, `null`, `0`, `""`, `[]`, `["a"]`, `{}`, absent) is covered for each type-specific rewrite the diagnostic suggests; an `Oidc` refinement answers `403` on a false predicate. |
| S3 | **Witnesses and `bynk token` on the new shapes.** Retarget the `ClaimNeed` search; explicit-claims message otherwise. | `system` cases acting as a refinement (`by Admin("root")`) and `bynk token Admin` still pass the seam for the `claimEquals` shape and for each suggested `hasClaim` replacement (each tested), and say what to do for any other. |
| S4 | **Retire the catalogue (the break).** Remove `ClaimPredicate`, `parse_claim_predicate`, `claim_predicate.rs`; add `claim_predicate_retired` with the fix; migrate docs, examples, fixtures and the editor; write the upgrading notes. | `grep -rn 'hasClaim\|claimEquals' bynk-check bynk-emit bynk-ide` finds only the retired-diagnostic recogniser; the repository's own examples and fixtures compile on the new spelling; the release page carries §9.4. |
| S5 | **The envelope clause.** Both separators in the actor body (D2); `envelope name: T = Header(…)` (D3); decoded after verification by the ADR 0932 decoder (D5); a `Signature` binder yields the envelope. | A `Signature` actor declaring two envelope fields exposes them on its binder; a missing required header is `400` naming the field; a bad signature is `401` regardless of the headers; no existing actor changes meaning. |
| S6 | **Discrimination at the route.** The disjointness rule (D11), `duplicate_route` widened, the mandatory catch-all (D12), `signature_requires_body` relaxed, per-arm lazy body parsing, the admission/envelope split (D10). | The three-handler webhook of §5 compiles and dispatches; overlapping, mixed and catch-all-less forms each have a diagnostic with a fixture; the bypass tests of §8 pass, including a spoofed `X-GitHub-Event` against a valid signature; an unmatched event never parses the body. |
| S7 | **The delivery id seam** (this is #3545 part 1). `X-GitHub-Delivery` as a typed envelope field keying `Idempotency.claim`. | `bynk-lang/github-hooks` drops its hand-read header and hand-written dedupe and its tests pass against the new surface. **Shipped** without the dedupe ([github-hooks#183](https://github.com/bynk-lang/github-hooks/pull/183)): a repeated delivery there must react again, to retry a failed action, and a claim would skip it. |
| S8 | **`ApiKey` scopes** (api-keys slice 6). | **Moved to [#5728](https://github.com/bynk-lang/bynk/issues/5728)**, which uses the §6 D15 rule. |
| S9 | **Typed `claims = R`** (opt-in). | An actor declaring `claims = R` exposes a typed `.claims`; an actor without it is unchanged; projection failure is `401`. **Moved to [#5727](https://github.com/bynk-lang/bynk/issues/5727).** |
| S10 | **The sum form.** Only if D9 B is wanted. | Recommended **not built**: closed as "stays additive", with the reason recorded. |

## 11. What must be true by the freeze

Frozen-surface commitments, however the slices fall: S4 shipped (the removal), the case rule stated (D13), the
predicate scope names `identity` and `claims` reserved, and the actor-body separator rule fixed (D2). S5 to S9 are
additive on top of those and cannot break a 1.0 program, so if the schedule slips they slip safely, though the
maintainer's ruling is that they are settled (not necessarily shipped) before 1.0.

## 12. Decided (2 December 2026)

The maintainer answered every question on 2 December 2026. Each entry gives the answer and, where it
differs from or sharpens the lean, what changed.

1. **Order.** *Decided as leaned:* the break first (S1 to S4), the envelope after.
2. **`hasClaim` rewrite.** *Decided: A.* No automatic fix for `hasClaim`; per-JSON-type suggestions only
   (§9.2). The narrowed boolean rewrite would lock out string, number, array and object claims (the common
   identity-provider shape is an array: `groups`, `roles`, `amr`, and `hasClaim("groups")` today admits even
   `[]`). `null` is not locked out: `hasClaim` already rejects it, as it does `false`. B, an exact bridge reader
   such as `claims.truthy`, is rejected: it would keep JavaScript truthiness as a permanent method.
3. **Deprecation window.** *Decided:* two releases, the warning with the code action and then the removal, falling
   back to one only if the schedule forces it (§9.1).
4. **Typed claims.** *Decided:* later, after 1.0. S9 stays an opt-in additive slice; the projection semantics in D7
   are fixed now.
5. **Mixing admission and envelope.** *Decided as leaned:* refused (D10 A).
6. **Catch-all.** *Decided as leaned:* mandatory and author-written (D12 A).
7. **Source vocabulary.** *Decided as leaned:* `Header` only (D4 A).
8. **Closed descriptors.** *Decided as leaned:* `IsContext` and `Dmarc` stay closed capitalised forms (D8).
9. **`ApiKey` scopes.** *Decided as leaned:* a predicate over a seam-provided `scopes` output, no `Scope(…)`
   descriptor (D15).
10. **Secret sourcing.** *Decided as leaned:* out of scope, for the reason in D14.
11. **The sum form.** *Decided as leaned:* not built, recorded as additive (S10).
12. **The Foundations boundary.** *Decided as leaned:* the whole actor surface, admission included, is
    Foundations at 1.0. Record it in `bynk-1.0-definition.md`'s next amendment and in #4093, so the ambiguity does
    not outlive this track. *Amended 21 December 2026 (maintainer):* the envelope clause and route discrimination
    (S5 and S6) are not in 1.0.0. They come in a later 1.x release and are Foundations from the release that ships
    them. *Amended 24 December 2026 (maintainer, #5620):* they start behind a gate, and are Foundations from the
    release that stabilises them.

## 13. Out of scope

User-supplied verifiers (`Verifier[T]`, §21; ADR 0175 A keeps it closed), mTLS (D15), secret sourcing (D14), `cors`,
`security` and `limits` re-expression (D4), non-HTTP envelopes (D4), replay ordering (ADR 1110: best effort),
event-log storage (#3545 parts 3 and 4).

## 14. Docs delta

Per slice, with the slice that lands it: the actors reference and both spec chapters (S1, S4, S5, S6); the
authorisation guide and a new webhook guide (S4, S6); the `explain` pages for every new code (each slice);
`bynk-cli.md` `bynk token` (S3, S4); the tree-sitter grammar and its generated artefacts (S4, S5); the release
page (S4); ADR 0189 amendment and the ▲ ADRs (S0). Numbers are taken at merge.
