# 1212 — Amendment to the three `where` tiers: tier 2 is closed descriptors over platform-identity bases, the claim catalogue is gone, and the predicate is open over token-carrying bases

- **Status:** Accepted (v0.885.1)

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
