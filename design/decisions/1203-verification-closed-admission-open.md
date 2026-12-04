# 1203 — Verification is closed and compiler-owned; admission is open, scheme-independent and predicate-shaped

- **Status:** Accepted (v0.885.1)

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
