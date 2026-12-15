---
level: patch
changelog: A helper that only passes an effect or function on to helpers that only apply it is accepted while a connection is in scope
---

## ADR: scoped-resource-cross-function-summaries
title: A callee summary follows a parameter passed on to another function in the same file
summary: The per-parameter "may outlive" summary becomes a graph over functions, solved as a greatest fixpoint

**Context.** Slice 1 (#5424) judged a parameter from the callee's own body: a parameter passed on to any
function other than the callee itself counted as "may outlive", so `outer` calling `inner`, where `inner`
only applies it, was refused although neither can keep it.

**Decision.** `scoped_summary::may_outlive` builds the graph of the parameters reachable from the one
asked about: a node is a function's parameter, and an edge says a bare occurrence of it is passed to a
call of another function, in its position. A node "may" outlive the call when its own body has an
escaping occurrence (slice 1's shapes, unchanged), and so does every node with an edge to a "may" node.
That is the greatest fixpoint over the reachable graph: a cycle of only safe uses (a recursive `retry`,
a mutually recursive pair, the swapped-position `swap(n - 1, g, f)`) keeps nothing, and one escaping
occurrence anywhere in a cycle spreads "may" round all of it. The rule-4 allowlist of kernel methods stays
empty. A question explores at most 256 nodes, beyond which it is "may".

*What a call may be followed to.* A name in a callee's body means what its own unit's scope makes it, and
the checker holds only the caller's scope: it does not know which unit an imported function came from
(`imported_from` names types, and is empty in a handler's check). A call is therefore followed only where
the two cannot differ: to a free function declared in the **same file** as the body that names it. A file
declares a name once and a unit holds no import under a name it declares, so that body's `name` is that
declaration. Everything else (a function of a sibling file or another unit, a private function, a method,
a static, a function value, an arity mismatch) is not followed, and the passed parameter is "may". A local binding of the
same name cannot take the call: a call by name is the top-level function even where a lambda or function
parameter, a match, `is` or `let … else` binder has that name (the call is typed against the top-level
function), and a `let` of the name is refused (`let_shadows_fn`). `5424_scoped_chain_shadow_lambda_param`, `…_match_binder`,
`…_let_else` and `…_let` pin each. The first version of this slice tracked the providing unit instead and was unsound: with `uses helpers
{ outer }` and a local `inner`, `helpers.outer`'s own `inner` (which detaches) was read as the local one.
`5424_scoped_chain_name_clash` pins it.

**Consequences.** This only accepts programs the rule refused. A chain of helpers in one file, a mutually
recursive pair that only applies, and a chain through an imported function whose callees are in its own
file are accepted; one that keeps the argument at any depth is refused, and so is a chain through another
file (a later slice could follow it, with the declaring unit's identity). Three slice-1 fixtures that pinned
"a call to another function is not followed" (`passed_on`, `mutual_recursion`, `swapped_position`)
now accept, and are positive fixtures. No new syntax, code or public API.
