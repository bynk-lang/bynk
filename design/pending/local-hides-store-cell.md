---
level: patch
surface: foundations
changelog: In an agent handler, a parameter, `let`, pattern binding or lambda parameter hides a `store` `Cell` of the same name, as it already hid a `Map`, `Set`, `Cache` or `Log`. Before, the generated code read the cell and ignored the local, without a warning. `owner := owner` with a parameter `owner` now writes the parameter to the cell
breaking: An agent handler with a parameter named like one of its `store` `Cell` fields now reads the parameter by that name; it read the cell, and the parameter was ignored. There is no diagnostic unless the types differ (`bynk.types.type_mismatch`). To keep reading the cell, rename the parameter
soundness: A local hides an outer binding of its name, and the emitted code reads what the checker resolved; the parameter was silently dropped. No warning came first, because the old behaviour was a wrong result and not a refused program
---

## ADR: local-hides-store-cell
title: A parameter or local hides a `store` cell of the same name
summary: What a bare name means in an agent handler when a cell and a binding share it

**Context.** A `Cell` is in a handler's scope as a bare name, and the checker put it there after the
parameters, so the cell replaced a parameter of the same name. The emitter went further and read the
cell for any binding of the name, a `let` or a pattern included, although the checker had given the
name the local's type. A `Map`, `Set`, `Cache` or `Log` field was already hidden by any binding, and so
was a cell named by a record's shorthand field (#5744).

**Decision.** The innermost binding wins: a parameter, a `let`, a pattern binding or a lambda parameter
hides a `store` field of any kind. The target of a `:=` always names the cell, so `owner := owner` with a
parameter `owner` writes the parameter, and is not `bynk.cell.self_reference`. Making the clash an error
was rejected: it would refuse programs that compile today, and `on call set(owner: String)` is the
natural way to write a setter.

**Consequences.** A handler whose parameter shares a cell's name changes meaning. The old meaning ignored
an argument the caller passed.
