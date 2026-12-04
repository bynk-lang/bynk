# 1207 — Discrimination lands at the route: sibling handlers `by` refinements of one base, with verification arm-independent

- **Status:** Accepted (v0.885.1)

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
