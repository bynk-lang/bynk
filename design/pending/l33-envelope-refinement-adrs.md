---
level: patch
changelog: Design only, no code yet: records the envelope-refinement ADRs (verification closed and admission open, the actor-body separators, the `envelope` clause, the open admission predicate, route-level discrimination, the catch-all, the predicate case rule) and the amendment to the three `where` tiers; nothing is available yet
---

## ADR: verification-closed-admission-open
title: Verification is closed and compiler-owned; admission is open, scheme-independent and predicate-shaped
summary: The organising commitment of the envelope-refinement track: no predicate reaches verification, and an admission predicate only decides what an already-verified party may do

- **Provenance:** The envelope-refinement track (`design/tracks/envelope-refinement.md`, spine [#918](https://github.com/bynk-lang/bynk/issues/918)), settled by the maintainer's ruling of 2 December 2026 (§12). This is slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); no code lands with it. Track decision D1.
- **Relates:** ADR 0080 (the closed nominal scheme set), ADR 0082 (verify, then body), ADR 0085, ADR 0091 (refinement actors: the 401/403 split), ADR 0175 (`Oidc`), ADR 0087 (bypass-class tests on every slice).

**Context.** An actor declares how a party proved itself and the compiler generates the verification. Admission, what a verified party may do, is today a closed catalogue (`hasClaim`, `claimEquals`) coupled to the `Bearer` mechanism, and each platform base has since grown its own closed descriptor (`IsContext`, `Dmarc`, and a pending `Scope(…)`). Nothing says where the line between *who you are* and *what you may do* sits, so each new base would add one more closed section.

**Decision.**

1. **Verification stays closed.** It is compiler-owned and widened only by the scheme enum, exactly as ADR 0080 and ADR 0175 fix it. No predicate, expression or author-supplied code influences it. A proposal that lets a predicate reach verification is out of bounds on this ADR alone.
2. **Admission is scheme-independent and predicate-shaped.** A refinement's `where` over a token-carrying base is an ordinary expression whose scope is what the base's seam produced (`identity`, `claims`, and later a scheme's own outputs) and, for discrimination only, the declared envelope fields (see the discrimination ADRs of this batch).
3. **The anti-`Verifier[T]` argument does not apply to admission.** ADRs 0085, 0091 and 0175 hold that app-authored code must not decide *who you are*. None of that touches an expression that decides only *what a verified party may do*, because the verified party is already established when it runs.
4. **Two failure channels, never conflated.** `401`: not verified, or the verified token does not project into the declared identity. `403`: verified but the admission predicate is false, or its evaluation failed. A discriminator that does not match is neither: it falls to the next arm (see the route-level discrimination ADR).
5. **The seam order is one order.** Verify (`401`), project the identity (`401`), decode the envelope (`400`), evaluate the predicate or select the arm (`403` or next arm), then parse the arm's body. The identity projection runs only when the handler has a binder or the predicate reads `identity`; a binder-less handler whose predicate does not read `identity` is unchanged. Where the projection now runs before the predicate, **precedence changes** from today's predicate-first order: a token that fails both the predicate and the identity projection answers `403` today and `401` after. Slice S1 records and tests that case. Nothing author-supplied (a predicate, a refined-type check, a `Matches`) runs over an unauthenticated request.
6. **Closed descriptors stay where the decision is compile-time or enumerable.** `IsContext` (decided against the call graph) and `Dmarc` (decided by enumerating a three-value verdict) keep their capitalised closed form: their arguments are names the compile-time check depends on, and re-expressing them as an open predicate would lose that. They are not retired.

**Consequences.**

- Each new token-carrying base gets admission for free from the rule rather than from a new closed section; `ApiKey` scopes (track D15) will be an ordinary predicate over a seam-provided `scopes` output.
- ADR 0091's coupling of admission to the `Bearer` mechanism is superseded in the direction of the open predicate; the claim catalogue is deprecated and then retired by later slices.
- The two-tier end state is partial by design: an actor refinement over a token-carrying base is an open predicate, over a platform-identity base a closed descriptor. The amendment to ADR 0189 in this batch records that.
- The `401`/`403` precedence change in point 5 is the one behaviour change a user can observe from the order, and only for a token that fails both checks.

## ADR: actor-body-separators
title: An actor body accepts commas or newlines between entries
summary: Both separators are valid, a trailing separator is allowed, and `bynk fmt` emits the newline form; existing programs are unchanged

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D2, maintainer's ruling of 2 December 2026.
- **Relates:** the actor declaration grammar (`auth`, `identity`), ADR 0080; `agent_decl`, which is newline-only.

**Context.** The actor body is a fixed comma-separated pair, `auth = Scheme(...)` then an optional `, identity = T`, and `auth` and `identity` are grammar keywords. The track adds a repeatable typed declaration (`envelope`, see the next ADR) that reads badly on one line.

**Decision.** Entries in an actor body are separated by commas **or** newlines, in any mix, and a trailing separator is allowed. `bynk fmt` emits the newline form. Every program that compiles today keeps compiling unchanged and with the same meaning, so the change is additive and needs no migration. The alternatives were rejected: newline-only (as `agent_decl` does) is a breaking change to a Foundations-layer surface for no gain, and keeping commas and adding `envelope` as one more comma entry works but reads badly. The separator rule is one of the frozen-surface commitments the track lists for the freeze.

**Consequences.**

- The tree-sitter grammar and `bynk-fmt` gain the newline form in the slice that ships the `envelope` clause (S5); this record only fixes the rule.
- Formatting an existing single-line actor rewrites it to the newline form, which is a formatting change only.

## ADR: envelope-clause-per-field
title: The `envelope` clause is one keyword per field, and envelope fields are request facts, never scheme outputs
summary: `envelope <name>: <Type> = <Source>(...)`, after `auth` and `identity`; `identity` and `claims` are reserved; `Header(name)` is the only source at 1.0; HTTP only

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decisions D3, D4 and D5, maintainer's ruling of 2 December 2026.
- **Relates:** ADR 0932 (typed `headers`), ADR 0987 (a field a binder already consumes is refused), ADR 0089 (`Signature`), and the separators ADR of this batch.

**Context.** A webhook provider registers one URL, signs every delivery with one secret and discriminates event kinds by a header the signature does not cover. The language can say how a party proved itself but cannot name what its request carried.

**Decision.**

1. **A per-field keyword, not a section.** `envelope <name>: <Type> = <Source>(...)`, one per field, after `auth` and `identity`, in the shape of `store`. Each field can carry its own doc and annotation and the checker gets one declaration per symbol. An `envelope { … }` block was rejected as one more nested grammar for no extra expressiveness.
2. **Envelope fields are request facts; `auth`, `identity` and claims are scheme outputs.** The split is in the grammar, not in prose, because it is what makes admission scheme-independent rather than merely permitted. A field named `identity` or `claims` is refused (`bynk.actor.envelope_name_reserved`), so the predicate scope names `identity` and `claims` are reserved for good.
3. **The source vocabulary is `Header(name)` only at 1.0.** A new source is admissible only if it is (i) a fact about the inbound request visible before the body is parsed, (ii) decodable to one typed value by the shared decoder, and (iii) not already owned by a Foundations surface. `Method` and `Path` fail (iii), since routing already discriminates on them. `Query` and `Cookie` pass and are deferred; adding an enum member later is additive.
4. **The decoder is shared with typed headers.** An envelope `Header(...)` field decodes with the same routine as `headers: T` (ADR 0932): names compare without case, `@name` rules and `List` splitting apply, and a failure is a `400` naming the field. There is one text-to-typed decoding in the checker and runtime, not two. An optional header is an `Option[T]` field; a missing required header is `400`.
5. **Envelope is HTTP only.** On `queue`, `email` and the other protocols the prelude actors (`Producer`, `Sender`) already carry the platform's facts; an `envelope` clause there is `bynk.actor.envelope_http_only`. `cors`, `security` and `limits` are not re-expressed over this seam: they are service-level policy over the response and connection, not facts a handler or predicate reads.
6. **A `Signature` binder yields the envelope** (its identity stays `()`), which is how a handler reads the delivery id and the event kind.

**Consequences.**

- Everything here is additive: a new clause, a new reserved-name diagnostic, a relaxed `Signature` binder rule. No existing actor changes meaning.
- Envelope refined types, including a `Matches`, run only after verification (the seam order of the first ADR), so no author-supplied check runs over an unauthenticated request.
- Secret sourcing (`Bearer(secret = "<ENV>")`) and mTLS are out of scope; the string form can stay accepted for ever and any better form is an additional spelling.

## ADR: admission-predicate-open-pure
title: A refinement's `where` over a token-carrying base is an open pure `Bool` expression, evaluated fail-closed at the seam
summary: Literals, field access on `identity` and `claims`, comparisons, `&&`/`||`/`!`, `is` patterns and pure kernel methods; no effects, no user calls; a failed evaluation is `403`, never allow; claims are read through `TokenClaims`

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decisions D6 and D7, maintainer's ruling of 2 December 2026 (including the Q2 answer: no automatic fix for `hasClaim`).
- **Relates:** ADR 0985 (`.claims: TokenClaims`), ADR 0091 (the catalogue this replaces), ADR 0087, the verification-closed ADR of this batch.

**Context.** `claimEquals("n", "v")` is exactly `claims.get("n") == Some("v")`, and `.claims` already exists on a `Bearer` or `Oidc` binder (ADR 0985). What is missing is evaluating an open predicate at the seam, and a way to read a non-string claim.

**Decision.**

1. **The predicate is an ordinary expression.** The `where` of a refinement over a token-carrying base is a pure `Bool` expression: literals, field access on `identity` and `claims`, comparisons, `&&`/`||`/`!`, `implies`, `is` patterns (`claims.get("scope") is Some(s) && s == "…"` works because `is` collects depth-1 payload bindings and the collector recurses through `&&`), and built-in pure kernel methods. No effects, no capability use and no user function calls at 1.0 (an additive extension later). The position inherits ADR 0144's whole predicate surface and its D4 diagnostic pair: a non-`Bool` predicate is `not_bool` and an impure one is `impure_predicate`, under this position's family (the exact codes, `bynk.actor.not_bool` and `bynk.actor.impure_predicate`, are confirmed by the slice that implements them). A named sub-grammar was rejected: it would re-create the closed catalogue the track exists to retire.
2. **Lowered inline at the seam, fail-closed.** The emitted guard is `try { allowed = <expr> } catch { allowed = false }`. An evaluation failure is **`403`, never allow**; the try/catch is in the emitted seam and does not trust the expression's totality. The checker additionally rejects anything that could diverge or perform an effect.
3. **Claims are read as `TokenClaims`, extended.** The predicate reads `claims` as the existing `TokenClaims`, plus `getBool(name): Option[Bool]` so a boolean claim is expressible, and a list reader (spelling per the checker) that is `Some` for any JSON array, `[]` included. The list reader exists because `hasClaim` admits an empty array and a presence test and a non-empty test are different replacements; a non-empty test composes from the reader.
4. **No automatic fix for `hasClaim`.** `hasClaim` is JavaScript truthiness over any JSON value, and no single rewrite preserves its admitted set: `claims.has` widens admission (it admits `false`, `0`, `""` and `null`) and a boolean test narrows it (it locks out string, number, array and object claims, the common identity-provider shape being an array). Negation flips the direction. So the diagnostic offers type-specific suggestions only, and the one automatic fix is for `claimEquals`, which is exact. A bridge reader such as `claims.truthy` was rejected: it would keep JavaScript truthiness as a permanent method.
5. **Typed `claims = R` is later, opt-in and additive; its projection semantics are fixed now.** An actor that declares no `claims = R` keeps `TokenClaims`, so no program changes meaning. When it ships (after 1.0): verified claims are constructed *through* the record, refined fields validated, undeclared claims dropped; an optional claim is an `Option[T]` field; a projection failure is **`401`**, consistent with the identity's own refinement failure today.
6. **An `Oidc` actor can be refined** once the predicate is open (the slice that deprecates the catalogue relaxes `bynk.actor.refinement_base_unsupported`); its verification is unchanged.

**Consequences.**

- The claim catalogue and `bynk.actor.refinement_predicate_unsupported`'s "closed set" wording are retired in later slices, over a two-release deprecation.
- Test-principal witnesses and `bynk token` are retargeted at the emitted shapes in a later slice; for any other predicate they say so and ask for explicit claims (`--claim`, or `TokenClaims.of([…])`, ADR 0985).
- Bypass-class tests are mandatory on every slice (ADR 0087): unverified with a satisfying predicate (`401`), verified with a false predicate (`403`), a predicate that throws (`403`), a token failing both the predicate and the identity projection (`401`), and the claim-type matrix (`false`, `"yes"`, `1`, `null`, `0`, `""`, `[]`, `["a"]`, `{}`, absent) against every suggested replacement.

## ADR: route-level-discrimination
title: Discrimination lands at the route: sibling handlers `by` refinements of one base, with verification arm-independent
summary: `bynk.http.duplicate_route` widens to a conflict unless the `by` refinements are provably disjoint; the sum form stays open and is not built

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D9 and answer 11, maintainer's ruling of 2 December 2026.
- **Relates:** ADR 0090 (multi-actor sum dispatch), the disjointness and catch-all ADRs of this batch.

**Context.** One webhook URL receives a dozen event kinds with different body shapes. Two places could host the discrimination: sibling handlers on one route, or a sum of sibling refinements with per-arm bodies.

**Decision.**

1. **Route level first.** Sibling handlers on one method and path may each be `by` a refinement of the **same base**. `bynk.http.duplicate_route` widens to "conflict unless the `by` refinements are provably disjoint" (disjointness rule: next ADR).
2. **Verification stays arm-independent.** Sibling handlers share their base actor, so the HMAC or JWT check, its secret and its `401` are identical for every arm. Discrimination happens after verification and cannot change it. A sum cannot offer that, since each arm brings its own verifier.
3. **The sum form is not built.** A sum of sibling refinements with per-arm `body =` would need `duplicate_sum_scheme` widened and `refinement_in_sum` retired. Every one of those is a *relaxation* of a diagnostic, so it stays additive after 1.0, and the route-level design does not foreclose it: the disjointness rule and the catch-all are defined over "a set of arms" and the sum form would reuse them. It is recorded as "stays additive", not rejected.
4. **Body parsing becomes per arm and lazy**, so an event with no arm, or a catch-all that only records, never parses the body; and `bynk.actor.signature_requires_body` goes away for an arm that does not read the body, since the HMAC is verified over raw bytes whether or not an arm parses them. `bynk.http.stream_body_signature` stays.

**Consequences.**

- Strictly fewer changes than the sum form: no change to ADR 0090's scheme-disjointness rules.
- ADR 0090's statement that the compiler does not reason about predicate-level disjointness is kept; the next ADR defines the one narrow form it will check.

## ADR: envelope-facts-discriminate-never-admit
title: Envelope facts select among handlers a caller is already admitted to; they never admit
summary: A refinement predicate is either an admission predicate (reads `identity` and `claims`; `403`) or a discriminator (reads envelope fields only; mismatch falls to the next arm); mixing the two is refused

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D10, findings F5 and F6 and answer 5, maintainer's ruling of 2 December 2026. **Security-sensitive.**
- **Relates:** the verification-closed ADR of this batch, ADR 0089 (`Signature` signs the body and only the timestamp header it is told to), ADR 0087.

**Context.** The discriminant of a webhook is attacker-chosen even on a valid signature: GitHub's HMAC covers the body, not `X-GitHub-Event`, and no current scheme integrity-protects an arbitrary header. A header that decides *admission* would put a spoofable value into a `403` decision.

**Decision.** A refinement predicate is **either** an *admission predicate* (reads `identity` and `claims`; `403` on false) **or** a *discriminator* (reads envelope fields only; a mismatch falls to the next arm, and is never a `4xx`). Mixing the two in one predicate is `bynk.actor.predicate_mixes_admission_and_envelope`, decided by inspection: which names the expression mentions. So an envelope fact **can select among handlers the caller is already admitted to; it cannot be what admits them**, and that is structural, not a convention. Until a later slice allows refining a refinement, an author who needs both writes the claim test in the handler. Allowing mixing was rejected (it trusts the author with a spoofable input); allowing it only for fields a scheme provably covers is this rule with a dormant extension point, and is revisited if a scheme ever integrity-protects an arbitrary header.

**Consequences.**

- A mismatched body, reached by a spoofed discriminant on a valid signature, fails its own typed validation (`400`); it never escalates privilege.
- The bypass tests of the slice that ships this include a spoofed `X-GitHub-Event` against a valid signature, and a case where no arm matches (the catch-all, not a `4xx`).

## ADR: discriminator-disjointness-by-inspection
title: Two sibling discriminators are disjoint exactly when one envelope field is compared to disjoint literal sets
summary: The whole rule is `f == L` or an `||` of such equalities, possibly as a top-level `&&` conjunct, with `Option` discriminants admitting `Some("…")` and `None`; anything else is `bynk.http.discriminator_overlap_unproven`

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D11, maintainer's ruling of 2 December 2026.
- **Relates:** ADR 0090 (the compiler does not reason about predicates in general; that bar is kept), the route-level ADR of this batch.

**Context.** Widening `duplicate_route` needs the compiler to know two sibling arms cannot both match. Reasoning about predicates in general is out of bounds (ADR 0090); a rule checkable by eye is not.

**Decision.** Two sibling discriminators are disjoint **iff** there is one envelope field `f` such that each predicate is, or has a top-level `&&` conjunct that is, `f == L` or an `||` of such equalities, and the two literal sets are disjoint. That is the whole rule.

- **Admitted floor:** `==` against a string literal, `||` of equalities, and `&&` with other conjuncts on other fields. For an `Option[T]` discriminant field the literal is `Some("…")` or `None`, and `None` is one more literal, disjoint from every `Some("…")`, so `event == None` and `event == Some("push")` are provably disjoint.
- **Not admitted:** `!=`, ranges, `is` patterns and any other form. A sibling pair outside the form is `bynk.http.discriminator_overlap_unproven`, naming both arms and the rule, rather than a silent order dependence.
- **The catch-all is exempt** from the check (next ADR): it overlaps every discriminator by design and is correct only because it comes last.

**Consequences.** The rule can be widened later by adding forms; narrowing it would be a break, so it is deliberately the minimum the forcing case needs. Each overlapping form has a fixture and a diagnostic in the slice that ships it.

## ADR: discriminated-route-catch-all
title: A discriminated route must end in an author-written unrefined arm, so an unmatched event is never a 4xx
summary: Missing is `bynk.http.discriminated_route_no_catch_all`; the arm chooses its own status; a missing required discriminant header is a `400` before arm selection, and an `Option` field lets it reach the catch-all

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D12 and answer 6, maintainer's ruling of 2 December 2026.
- **Relates:** the discrimination and disjointness ADRs of this batch, `bynk.actor.unreachable_sum_arm` (the must-come-last rule it reuses).

**Context.** An event no handler claims must never be a `4xx`: a provider retries, then disables the webhook. `401` would be false (the sender authenticated) and `403` would be false (it is not forbidden). That is an availability property, not only an operational one.

**Decision.**

1. A discriminated route **must** end in an unrefined arm over the base, reusing the existing must-come-last reachability rule one level down. Missing is `bynk.http.discriminated_route_no_catch_all`. **A route is discriminated as soon as any handler on it is `by` a discriminator refinement, including a lone one with no sibling**: with no next arm a mismatch has nowhere to go, and it may not be a `403` (the discriminator never admits), so the catch-all is required there too and slice S6 carries a fixture for the lone case. The arm chooses its own status, so a `204`, or the `400` a field report wants for an *unknown* header value, is the author's choice. An implicit `204` was rejected: it hides the one decision that matters operationally, and silence here is the production failure the feature exists to prevent.
2. **A *missing* required discriminant header is different.** Under the shared decoder it is already a `400` at decode time, before any arm is selected, so the catch-all never sees it. An author who wants a missing header to reach the catch-all declares the field `Option[T]`; the discriminator then compares the option (`event == Some("push")`) and the disjointness rule reads the `Some` wrapper.
3. An unmatched event never parses the body (lazy per-arm parsing).

**Consequences.** Dispatch on a discriminated route is total. Every webhook author makes the unknown-kind decision once, in code, where a reviewer can see it.

## ADR: predicate-case-rule
title: The predicate case rule: capitalised names are closed constructors or descriptors, lowercase names are ordinary value expressions
summary: Stated normatively; the audit finds `hasClaim` and `claimEquals` the only lowercase names in predicate position that violate it

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D13 and its audit, maintainer's ruling of 2 December 2026. The rule was followed provisionally by `IsContext`, `Dmarc`, `.claims` and `ApiKey`; this record states it before anything is frozen.
- **Relates:** ADR 0189 (the three predicate tiers), ADR 0901, ADR 0994, ADR 1048.

**Context.** The language reads a predicate-position name as either a closed compiler-known construct or an ordinary expression, and a reader needs to tell which from the spelling alone. Two names broke the habit, which is plausibly why they read as tier 3 when they were tier 2.

**Decision.** The rule governs the **head** of a predicate: the name a predicate call or descriptor is spelled with. A **capitalised** head names a closed compiler-known constructor or descriptor (`Matches`, `NonEmpty`, `IsContext`, `Dmarc`, and the rest of the lists below) and is never a user-defined function. A **lowercase** head is an ordinary value expression: a binding, a field, a function or a method. A closed compiler-known check must not be spelled lowercase, and an ordinary function or method must not be spelled capitalised. Capitalised *values* (sum variants such as `Some`, `None` and `DmarcPass`, and upper-camel constants under ADR 0678, including a constant standing as a refinement argument under ADR 0945) are not predicate heads and keep their own case rules.

**The audit.** Method: every parser site that takes a predicate after `where` (`bynk-syntax/src/parser`: the type, `opaque` type and record-field refinements, the match/`is` pattern guard, the `for all … where` filter, the match-arm `if` guard of ADR 0169, and the actor refinement), plus the three closed-predicate recognisers in the checker (`parse_claim_predicate`, `parse_caller_predicate`, `parse_sender_predicate` in `bynk-check/src/actors.rs`), plus the tree-sitter `predicate_name` list. The contract positions (`requires`, `ensures`, `invariant`, `transition`, `expect`) take the open tier-3 expression and so contain only ordinary lowercase value expressions.

| Position | Names | Spelling | Conforms |
|---|---|---|---|
| Type, `opaque` type, record-field and pattern-guard refinement (tier 1) | `Matches`, `InRange`, `AtLeast`, `AtMost`, `MinLength`, `MaxLength`, `Length`, `NonNegative`, `Positive`, `NonEmpty`, `IsoDate`, `Cron` | capitalised | Yes |
| Actor refinement over `Bearer` (tier 2, claim) | `hasClaim`, `claimEquals` | **lowercase** | **No: the only violations.** Both are closed compiler-known checks spelled as ordinary calls. Deprecated by the slice that opens the predicate and retired by the removal slice |
| Actor refinement over `Caller` or `Producer` | `IsContext` | capitalised | Yes. Its arguments are lowercase dotted context paths (`shop.admin`); they are names resolved against the call graph, not predicate heads, so the rule does not apply to them |
| Actor refinement over `Sender` | `Dmarc` | capitalised | Yes. Its arguments are the capitalised `DmarcVerdict` variants |
| Combinators in every closed form | `&&`, `\|\|`, `!` | operators | Not names; shared with tier 3 |
| `for all … where`, match-arm `if` guards (ADR 0169), `requires`, `ensures`, `invariant`, `transition`, `expect` (tier 3) | any pure `Bool` expression | lowercase value expressions | Yes: ordinary expressions by construction |

No other lowercase name in predicate position is a closed compiler-known construct, and no capitalised head names an ordinary function or method: the capitalised heads are exactly those in the first, third and fourth rows. After the removal slice the table has no violating row. Under the open admission predicate, `identity`, `claims` and (with the envelope clause) the declared envelope field names are ordinary lowercase bindings, which is what the rule requires.

**Consequences.** The rule is a frozen-surface commitment. A future closed descriptor (for example a mTLS check) must be capitalised, and a future ordinary predicate helper lowercase.

## ADR: three-where-tiers-after-envelope-refinement
title: Amendment to the three `where` tiers: tier 2 is closed descriptors over platform-identity bases, the claim catalogue is gone, and the predicate is open over token-carrying bases
summary: Amends ADR 0189 (tier 2) as the envelope-refinement track lands; ADR 0144's claim about tier 3 stands

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D8 and finding F4, maintainer's ruling of 2 December 2026.
- **Amends:** ADR 0189 (three `where` predicate tiers). ADR 0189 itself is not edited; this record is the amendment, and takes effect as the slices land (the claim catalogue is deprecated in S2 and removed in S4).
- **Relates:** ADR 0144 (one predicate surface), ADR 0091, the case-rule and open-predicate ADRs of this batch.

**Context.** ADR 0189 names three tiers: (1) the closed type-refinement catalogue, (2) the actor claim, closed by static semantics to `hasClaim`/`claimEquals` with `&&`/`||`/`!` over a `Bearer` base, and (3) the open boolean contracts and tests. The envelope-refinement track retires the claim catalogue and opens the admission predicate.

**Decision.**

1. **Tier 2 is redefined.** It is **closed descriptors over platform-identity bases**: `IsContext` over `Caller` and `Producer`, and `Dmarc` over `Sender`. These stay closed and capitalised because they are decided at compile time (the call graph) or by enumerating a three-value verdict, and their arguments are names the check depends on. They are unchanged and not part of the break.
2. **The claim catalogue is gone.** `hasClaim` and `claimEquals` stop being a tier. In the warning release they still compile and carry `bynk.actor.claim_predicate_deprecated`; in the removal release they are the error `bynk.actor.claim_predicate_retired`.
3. **An actor refinement over a token-carrying base (`Bearer`, and `Oidc`) is an open predicate**, in the same open tier as the contract positions, inheriting ADR 0144's predicate surface (including `implies`) and its `not_bool`/`impure_predicate` diagnostic pair: any pure `Bool` expression over `identity` and `claims`, evaluated fail-closed at the seam (the open-predicate ADR of this batch). The honest end state is therefore: open over a token-carrying base, closed descriptor over a platform-identity base.
4. **The tree-sitter and reference changes ADR 0189 made stand.** `actor … where` already parses `_expression`; the prose that names the claim catalogue as tier 2 is rewritten in the slice that removes it.
5. **ADR 0144's claim stands.** "One predicate surface" describes tier 3; this amendment widens the set of positions that share it and narrows nothing else.

**Consequences.** ADR 0189's tier 2 reading ("the actor-claim catalogue") must not be taken as current after the removal slice; readers of ADR 0189 are pointed here. The reference's tier table is updated in the slice that retires the catalogue.
