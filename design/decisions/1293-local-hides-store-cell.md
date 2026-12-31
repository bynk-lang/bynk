# 1293 — A parameter or local hides a `store` cell of the same name

- **Status:** Accepted (#5752)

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
