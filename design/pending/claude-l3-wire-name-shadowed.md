---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: An enum that declares its own `wireName` method or `fromWireName` static now gets the warning `bynk.types.wire_name_shadowed`, since it hides the built-in that agrees with the codecs
---

## ADR: wire-name-shadowed-is-a-warning
title: A declaration that hides an enum's built-in wire-name accessor is warned, not refused
summary: `bynk.types.wire_name_shadowed`, a warning on the declaration; the type's own still wins

**Context.** #4560 added `e.wireName()` and `E.fromWireName(text)` to every enum, reading the wire names the codecs read. The ruling said to refuse a user-declared method or static of those names as a clash; the implementation let the type's own declaration win instead, so no program that compiled before the built-ins existed changes meaning (the rule `compare` follows). The cost, noted when #4627 merged: such a type silently loses the guarantee that the accessor agrees with the codec by construction, which is what the built-in is for.

**Decision.** (A) `bynk.types.wire_name_shadowed`, a warning, on the declaration of an instance method `wireName` or a static `fromWireName` on an enum (a non-generic sum with at least one variant and none carrying a payload), at the method's name. (B) A warning, not an error, because the declaration is legal and was legal before the built-ins existed, and a program that compiled must keep compiling; it is reported where the shadowing is declared, once per declaration, and says what is lost and what to do (keep it, or rename it). (C) Nothing else changes: the type's own method or static still answers, completion still offers the declared signature, and a record, or a sum with a payload, that declares a method of the same name is not hiding anything and does not warn. (D) It is `level: minor` with the rest of the enum accessor: a new diagnostic is part of the language surface a program is checked against.

**Consequences.** A program that already declared one of these names compiles as before and now shows a warning at the declaration. Nothing is refused, so no `breaking:` key is needed.
