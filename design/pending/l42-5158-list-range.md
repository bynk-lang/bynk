---
level: minor
changelog: `List.range(start, end)` builds the integers from `start` up to but not including `end` as a `List[Int]`, for N fixtures, rows or polls; a range of more than a million elements is a runtime fault
---

## ADR: list-range
title: List.range: an integer range as a kernel static, half open and capped
summary: The shape, placement, element type and size limit of the one way to build a range of integers

**Context.** Bynk had no way to produce a range of integers or to repeat something N times; `List.range(a, b)` was `bynk.resolve.unknown_static_member`. Code that needs N items (tests building fixtures, polling several times) fell back to `"x".repeat(99).chars()` or a hand-written recursive builder. Proposed in #5158 (found in the S0 onboarding baseline, #4994).

**Decision.** (A) Shape. `List.range(start: Int, end: Int) -> List[Int]`: the integers from `start` up to but not including `end`, ascending; `start >= end` is `[]`; negative bounds are allowed; the call is pure. It is half-open, like `String.slice(start, end)` and `Bytes.slice`. There is no inclusive form, no step and no `Int.times`: `range(1, n + 1)` is inclusive, a step is a `map`, and repeating something N times is `List.range(0, n).map((_) => x)`, so there is one way. (B) Placement. A kernel static beside `List.empty()` (`ListStatic::Range`), not a `bynk.*` commons function: `bynk.list` is a deprecated shim over the kernel methods, and the cap needs a runtime helper (`__bynkRange`, in the `int` runtime module with the other faulting `Int` operations). (C) Element type. The result is `List[Int]`; a refined element comes from mapping (and a literal in a lambda body, #4991). A literal-bounded range is not special-cased. (D) Limit. The list is eager and capped at 1,000,000 elements: a larger range, or one whose size `end - start` is not a safe integer, faults at run time (`List.range: more than 1000000 elements`), as a negative `String.repeat` count faults, so a mistake is a message and not a Worker that runs out of memory (a million integers is about 8 MB). A lazy `Stream.range` is left to a later proposal.

**Consequences.** Nothing that checked before changes. `List.range` with other than two arguments is `bynk.types.method_arity` and a non-`Int` bound is `bynk.types.type_mismatch`. The size cap is observable only as the fault. Hover and signature help show the registered signature, completion lists it after `List.`, and semantic tokens are unchanged because `range` is a member of an existing static type. No new diagnostic code.
