# 1209 — Two sibling discriminators are disjoint exactly when one envelope field is compared to disjoint literal sets

- **Status:** Accepted (v0.885.1)

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D11, maintainer's ruling of 2 December 2026.
- **Relates:** ADR 0090 (the compiler does not reason about predicates in general; that bar is kept), the route-level ADR of this batch.

**Context.** Widening `duplicate_route` needs the compiler to know two sibling arms cannot both match. Reasoning about predicates in general is out of bounds (ADR 0090); a rule checkable by eye is not.

**Decision.** Two sibling discriminators are disjoint **iff** there is one envelope field `f` such that each predicate is, or has a top-level `&&` conjunct that is, `f == L` or an `||` of such equalities, and the two literal sets are disjoint. That is the whole rule.

- **Admitted floor:** `==` against a string literal, `||` of equalities, and `&&` with other conjuncts on other fields. For an `Option[T]` discriminant field the literal is `Some("…")` or `None`, and `None` is one more literal, disjoint from every `Some("…")`, so `event == None` and `event == Some("push")` are provably disjoint.
- **Not admitted:** `!=`, ranges, `is` patterns and any other form. A sibling pair outside the form is `bynk.http.discriminator_overlap_unproven`, naming both arms and the rule, rather than a silent order dependence.
- **The catch-all is exempt** from the check (next ADR): it overlaps every discriminator by design and is correct only because it comes last.

**Consequences.** The rule can be widened later by adding forms; narrowing it would be a break, so it is deliberately the minimum the forcing case needs. Each overlapping form has a fixture and a diagnostic in the slice that ships it.
