# 1208 — Envelope facts select among handlers a caller is already admitted to; they never admit

- **Status:** Accepted (v0.885.1)

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D10, findings F5 and F6 and answer 5, maintainer's ruling of 2 December 2026. **Security-sensitive.**
- **Relates:** the verification-closed ADR of this batch, ADR 0089 (`Signature` signs the body and only the timestamp header it is told to), ADR 0087.

**Context.** The discriminant of a webhook is attacker-chosen even on a valid signature: GitHub's HMAC covers the body, not `X-GitHub-Event`, and no current scheme integrity-protects an arbitrary header. A header that decides *admission* would put a spoofable value into a `403` decision.

**Decision.** A refinement predicate is **either** an *admission predicate* (reads `identity` and `claims`; `403` on false) **or** a *discriminator* (reads envelope fields only; a mismatch falls to the next arm, and is never a `4xx`). Mixing the two in one predicate is `bynk.actor.predicate_mixes_admission_and_envelope`, decided by inspection: which names the expression mentions. So an envelope fact **can select among handlers the caller is already admitted to; it cannot be what admits them**, and that is structural, not a convention. Until a later slice allows refining a refinement, an author who needs both writes the claim test in the handler. Allowing mixing was rejected (it trusts the author with a spoofable input); allowing it only for fields a scheme provably covers is this rule with a dormant extension point, and is revisited if a scheme ever integrity-protects an arbitrary header.

**Consequences.**

- A mismatched body, reached by a spoofed discriminant on a valid signature, fails its own typed validation (`400`); it never escalates privilege.
- The bypass tests of the slice that ships this include a spoofed `X-GitHub-Event` against a valid signature, and a case where no arm matches (the catch-all, not a `4xx`).
