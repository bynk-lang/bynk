---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
changelog: While a `Tcp` connection is in scope, an effect, a function or a stream is not passed to a function (`bynk.tcp.scoped_effect_passed`), which closes the indirect route by which an effect that captured the connection could run after it was closed (closes #5400)
---

## ADR: scoped-resource-no-opaque-arguments
title: While a scoped resource is in scope, no opaque value is passed to a function
summary: How `Tcp.withConnection` keeps an effect that captured its connection from running after the connection is closed, and what the rule costs

**Context.** A connection is valid until the closure `withConnection` runs finishes. The checker already
refuses a closure result that holds one (`bynk.tcp.connection_escapes`) and refuses `detach`, `within` and
`race` wherever one is in lexical scope. That leaves an indirect route: an effect built where the connection
is in scope (`mkEffect(c)`, closing over `c`) passed to a function that backgrounds it where the connection is
not (`bg(mkEffect(c))`). The type system does not track what an `Effect` or a function captured, so the
call type-checks. The runtime makes it safe (a call after the closure finishes is `Err(Closed)` and touches
no socket), but a safe failure the program cannot see is still a surprise, and the user ruled #5400 must be
a compile error before rc.1.

**Decision.** While a value of a scoped type is in scope, an argument of opaque type is refused at a call to a
user function, a method or a function value: `bynk.tcp.scoped_effect_passed`. Opaque is an effect, a function,
a stream or a type parameter, or any type that holds one at any depth (a list, an option, a record field, a sum
payload). The rule is on the call, not on the value: a captured effect can only be made where the resource is in
scope, so it needs no dataflow, and it covers every route by construction (direct, through a `let`, a
collection, a record, a generic function, a function-typed parameter, a transitive chain, a function in another
unit). A kernel method given a lambda literal (`List.map` and the rest, which run it now; the literal's body is checked in scope), a constructor, the scoped
operation itself, the resource passed on as an argument and a bare name bound before the resource existed (it
cannot have captured it) are not affected.

Three routes the first version missed are closed. A kernel method takes a user function *value* point-free
(`[c.readLine()].map(bg)`), so a function value (not a lambda literal) given to a kernel method is refused when
any of its parameters is opaque. A type parameter hides a connection (`later(c, send)` with
`later[T](x: T, f: T -> …)`), so a connection given for a parameter typed by a type parameter of the callee (its own, and for a method its owning type's, so `Box { v: c }.later(send)` and
`Box.wrap(c)` are refused) is refused, whatever the callee does with it. A refined collection (`type Jobs = List[Effect[…]] where …`) is walked
as its base collection, for this rule and for `connection_escapes`; a refined collection of connections is already
refused at its declaration (`stream_at_boundary`). A named type the checker has no declaration for is treated as
opaque, so a missing entry fails closed.

The scoped types are the ones `bynk_std::SCOPED_CLOSURE_OPS` hands their closures
(`bynk_std::SCOPED_RESOURCE_TYPES`, kept in step with the adapter's signatures by a test), so a future scoped
operation gets the rule by being added to the list, not by a change to the checker.

The routes that are not calls are closed by existing rules, which fixtures now pin: an agent's handler refuses a
function or an effect in its signature (`function_at_boundary`), a queue message must be `Codable`
(`not_codable`), and a record that holds an effect cannot be the closure's result: `connection_escapes` walks
the record's fields, so nothing can leave the scope that way (a record cannot hold a function at all,
`function_at_boundary`).

**Consequences.** The rule refuses programs that are safe: a helper that only applies its argument
(`twice(() => c.readLine())`) is refused, as is passing `Effect.pure(…)` inside the scope. The remedy is to
inline what the helper does or call it outside the closure. Loosening a refusal later is not a breaking change, so
the refinement that follows what a function does with its argument (a per-parameter "may be backgrounded"
summary over the call graph, which the checker can compute because it holds every callee's body) can follow
without risk to the stability promise; it is tracked separately. No code under the standard library or the
fixtures is affected today.
