---
level: minor
changelog: `bynk.secret.literal_in_source` follows an immutable `let` in the same body back to a string literal, a `const`, or text of only those, so `let t = "…"` then `Secret.of(t)` is refused like `Secret.of("…")`; a call, a parameter, a decoded value, a shadowed name and an effect-bound value stay allowed
breaking: A `Secret.of(name)` whose name an immutable `let` in the same body binds to a string literal, a `const`, or text built only of those is now `bynk.secret.literal_in_source`, as `Secret.of("…")` already was; read the credential with `Secrets.get`, decode it from a token exchange's reply, or compute it at run time
---
