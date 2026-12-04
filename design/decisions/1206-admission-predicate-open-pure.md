# 1206 — A refinement's `where` over a token-carrying base is an open pure `Bool` expression, evaluated fail-closed at the seam

- **Status:** Accepted (v0.885.1)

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
