---
level: patch
probes: ts_writes
raises: ts_writes — the reserved `__bynkCheck` member is one more emitted member in the runtime's std output
changelog: Codecs, path parameters and actor identities validate a refined or opaque type through a reserved built-in check, so a type's own `of` can no longer weaken or replace what decoding admits
---

## ADR: codecs-validate-through-reserved-check
title: Boundary validation of refined and opaque types goes through a reserved `__bynkCheck`, not the type's user-visible `of`
summary: Every codec, path parameter and identity mint calls `T.__bynkCheck`, which source cannot name; a type with its own `of` fails closed at the boundary

**Context.** #4689. The emitted object for a refined or opaque type carried the built-in `of`, and user-declared statics were appended to the same object literal, so a user `fn T.of(..)` replaced the built-in (a duplicate key, last wins). The codec probe then called `T.of` and refused only on `tag === "Err"`: a user `of` returning `None` or any non-`Err` value was admitted, producing an undefined or unvalidated value from untrusted input. The same call was made for path and wrapper parameters and when minting an actor's identity from a verified subject, so the hole was reachable from the network.

**Decision.** (A) Each refined or opaque type's object gains `__bynkCheck(value): Result<T, ValidationError>`, always the built-in predicate check (a total type returns `Ok`). The built-in `of` becomes a thin wrapper over it and is omitted when the type declares its own `of`. (B) Every boundary call site validates through `__bynkCheck`: the owned codecs (including `ViaConstructor` revalidation and the Decimal codec), path and wrapper parameters, the nine identity-minting sites, the generated test session driver, and the consumer-context forwarding object (which forwards both members). (C) Fail closed: for a type that declares its own `of`, `__bynkCheck` returns `Err("T is built only by T.of")`, so a boundary path that should have refused such a type, but was missed by the checker, refuses rather than admits. (D) The name cannot be written in source: a leading underscore after `.` is a lexer error (`bynk.parse.expected_token`), pinned by two negative fixtures, so user code can neither declare nor call it. A user's own `T.of(x)` calls are unchanged.

**Consequences.** A boundary can no longer be weakened by a type's own `of`. Every refined and opaque type's emitted object grows by one member, so the committed emitted-output goldens move. Types without their own `of` behave as before; a type with its own `of` that previously decoded through it is now refused at the boundary, which is the intended fix.
