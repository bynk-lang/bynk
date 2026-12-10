---
level: patch
changelog: The fix `bynk check` offers for a bare `if` or `match` statement that holds an effect is now `do` (or `let _ <-` when the effect returns a `Result`), not the parser's `let _ =`, which left the effect unrun and failed with `unbound_effect`; a bare `if` that is a pure value still gets `let _ =`
probes: emit_diagnostics
---
