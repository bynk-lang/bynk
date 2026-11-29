---
level: patch
changelog: In a service or agent handler, a call to a method a built-in type's statics lack (`List.range(0, 3)`) is `bynk.resolve.unknown_static_member`, and a `let` that takes the name of a declared type or function is `bynk.resolve.let_shadows_type` or `bynk.resolve.let_shadows_fn`, as in a `fn`; the first used to pass the checker and stop the build with `bynk.internal.missing_checker_fact`, the others were accepted
---
