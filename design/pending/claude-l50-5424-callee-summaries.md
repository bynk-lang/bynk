---
level: patch
changelog: A helper that only applies an effect or function is accepted while a connection is in scope
---

## ADR: scoped-resource-callee-summaries
title: A callee summary relaxes the scoped-resource refusal for a helper that only applies its argument
summary: Per-parameter "may outlive" summaries, computed from the callee's own body

**Context.** The #5400 rule refuses an opaque argument (an effect, a function, a stream) to any user
function while a scoped resource is in scope, because the function could run it after the scope
ends. That also refuses a helper that never does: `retry(3, () => c.readLine())`, where `retry` only
applies its argument. #5424 asked for a summary of each parameter, so that an argument is refused
only when its parameter may be kept past the call.

**Decision.** `checker/scoped_summary.rs` answers `may_outlive(decl, index)` from the callee's own
declaration and nothing else: no types and no resolution of the callee's calls. A call is refused
only when the matching parameter "may" outlive the call.

A parameter is "no" only if every occurrence of it in the body (found by name, so a shadowing
binder only adds occurrences) is one of these shapes:

1. the value of an effect-let, `let r <- f()` (run now, finished before the next statement);
2. a returned value: the block's tail, or an arm or branch in tail position (the caller meets it as
   the value of the call, which is an opaque argument, a detached effect or a closure result, each
   refused by an existing rule while the resource is in scope);
3. passed unchanged, in its own position, to a call of the function itself.

Every other shape is "may": a method call on it (`f().detach()`, and every kernel method, so the
allowlist of kernel methods that run their argument synchronously is empty in this slice), a lambda
that mentions it, a plain `let`, a record, list, option or `Ok`/`Err` holding it, any other call
that is given it, a contract that mentions it, a `let … else`, and a position-swapping recursive
call.

*Soundness.* A parameter that is only run now cannot be running after the call returns. A parameter
that is returned reaches the caller as a value, where the #5400 rule and `connection_escapes` apply
to it as to any other effect. The self-call case is the greatest fixpoint over a one-node call
graph: begin with "no" and flip to "may" on an escaping occurrence. A cycle with no escaping
occurrence cannot background anything, and an escaping occurrence anywhere in the body (`retry`
with `.detach()` on its last attempt) makes the parameter "may", cycle or not. This departs from
the issue, which had recursion count as "may": that would refuse a recursive `retry`, the motivating
example. Because the summary reads no types, a callee in another unit is summarised the same way.

The summary also relaxes the #5400 generic rule in one respect: a parameter a body never mentions is "no",
so an unused argument of a generic function (a `T`-typed parameter the body ignores) is accepted. That is
sound, since an unused value cannot be run. A generic function that keeps its `T` is still refused, and a
connection given for a type parameter is still refused whatever the body does.

The summary relies on three facts about calls, each pinned by a fixture: argument `j` is parameter `j`
(`self` is not in `params`, there are no named or defaulted arguments: `5424_scoped_summary_method_alignment`,
`…_named_arguments`); a bare call of the function's own name is the function even where a pattern binding or
a lambda parameter has the same name (`…_own_name_pattern`, `…_own_name_lambda`, where the resolver holds the
call to the function's own arity); and a qualified call is not a `Call` of a bare name, so it is not
recognised as recursion.

The receiver of a method call is not summarised and stays refused. The generic-instantiation rule
(a connection given for a type parameter) and the kernel point-free rule (`xs.map(bg)`) are not
relaxed.

**Consequences.** This only accepts programs the rule refused, so no program that compiled stops
compiling. The summary does not follow a call to a different function, so a helper that hands its
argument to a second helper that only applies it is still refused (`outer` calling `inner`), as is
a mutually recursive pair; extending the summary across the call graph needs the callee's resolved
calls, which the checker does not hold when it checks a caller (it checks a file at a time), and is
left to a later slice. A parameter the body never mentions is "no". Four existing negative fixtures
had helpers that ignored their argument (`Effect.pure(())`) and were refused only by the old rule;
they now keep it, so they stay refused for the right reason.
