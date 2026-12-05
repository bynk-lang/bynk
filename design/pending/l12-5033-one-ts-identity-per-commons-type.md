---
level: patch
probes: ts_writes
changelog: A value of a commons type that crosses between two contexts that both use it, such as an event's field read into an agent key, no longer fails bynk test with a TS2345 in the generated TypeScript; every context's view of a commons type is now the one type, as it is to the checker (#5033)
---

## ADR: one-ts-identity-per-commons-type
title: A commons type has one TypeScript identity across the contexts that use it
summary: Supersedes ADR 0432 and reverses design R4.10/R8.5: a context's re-declaration of a used commons type carries no per-context brand

**Context.** A context that `uses` a commons re-declares each of its types it names, so the module exports the name with its value-side forwarders (#527, v0.4 §6.2). Until now the re-declaration was the commons type intersected with an *optional* brand naming the context (ADR 0432, #1704): `export type PollId = __CommonsPollId & { readonly __ctxBrand?: "closures" }`. Two contexts' views of one commons type were then mutually unassignable under `tsc` (`"polls" | undefined` is not assignable to `"closures" | undefined`), although the checker has one type per commons declaration and accepts a value crossing between them. An event's `PollId` field, read in the consumer and used as an agent key, passed `bynk check` and failed `bynk test` with TS2345 in code the author never wrote (#5033).

The emitter's answer to that disagreement had been a cast through `unknown` at each crossing it noticed (#2035/#2041, #2042/#2051, #2825/#2827, #2828/#2829, #3807, #4573), so each unnoticed crossing was another bug. A read of an event payload's field was one. The brand never held a runtime fact: it is a type-level, optional member that no value carries, the codecs and the callee's contract check are what make a boundary safe, and the contract hash is computed from Bynk types in the callee's namespace (ADR 0200), not from the TypeScript brand. Searching the issue trail for `__ctxBrand` and rebranding finds about fifteen issues, each `tsc` rejecting a valid program; none where the brand caught a defect.

**Decision.** A context's re-declaration of a used commons type is the commons type: `export type PollId = __CommonsPollId`. The per-context export, the value-side forwarders (`of`, `unsafe`, attached methods) and the threaded generic parameters stay, so every import keeps working; only the discriminating member goes. Every context's `PollId` is therefore one TypeScript type. A refined or opaque type a context declares *itself* keeps its own brand (`brand_prefix`), which is a different mechanism for a different fact: two contexts' locally declared `Order` types are different Bynk types.

**Consequences.**
- Emitted output changes only in the removed `& { readonly __ctxBrand?: "<context>" }` text of each re-declaration: 119 golden files in 83 positive fixtures, line for line.
- The casts the emitter spells at a crossing (`param_cast`, `return_cast`, the workers entry's) stay and become no-ops for such a type; they are not removed here.
- The `tsc` probe that pinned the old rejection (`context_brands_admit_commons_values_and_reject_other_contexts`, over `1704_context_brands_distinct`) now asserts every direction fits, including the one that used to be rejected; it is renamed `one_commons_type_is_one_type_in_every_context`.
- The new fixture `5033_commons_type_across_contexts` passes a commons type from one context's event into another's agent key and call argument, and fails `tsc` without the change.
- Design R4.10 and R8.5 (`design/bynk-greenfield-compiler.md`) are rewritten and marked reversed. The checker's mirror of the predicate (`is_uses_commons_type`, which says which names a context re-declares) is unchanged.
- ADR 0432's "the nominal distinction #527 exists for still holds" no longer holds.
