---
level: patch
changelog: `bynk check --fix` is no longer refused, and no longer writes nothing, when applying a fix makes a warning appear: only a new error the fixes introduce that has no single machine-applicable fix stops a run, and `--fix=<code>` follows the same rule (a warning a fix reveals, such as `bynk.option.error_discarded` once a `1.days` parses, is reported as `check` reports it)
---

## ADR: check-fix-gate-counts-errors-only
title: `check --fix`'s gate counts errors only: a warning a fix reveals does not refuse the run
summary: Amends ADR 0671 Gate (D) and Input (G) so a warning or hint never stops `--fix`, since a lint a parse error held back appears once the fix makes the file parse

- **Provenance:** #5361, found by the #5339 first-party upgrade runs (gap H1): in `bynk-lang/github-hooks` the v0.651.0 duration fix could not be applied.
- **Amends:** ADR 0671 (`check --fix`), decisions D (the gate) and G (the final state held against the input).

**Context.** ADR 0671's gate accepted a pass only if every *diagnostic* it introduced carried a single machine-applicable fix, and held the final state against the input ("may hold no diagnostic the input did not"). A diagnostic there included warnings and hints. But the checker holds a file's later lints back while an earlier error stops it from parsing or type-checking that function, so a fix that makes the file parse is exactly the moment those lints first appear. In an upgrade the effect was that `--fix` refused (`applying the fixes would introduce a problem that needs a human`) and wrote nothing, on a warning that was already in the code and had only been hidden, so the codemod an Upgrading entry promises could not be applied in the situation the entry describes. `--fix=<code>` runs the same gate and failed the same way.

**Decision.** The gate counts **errors only**, in both places it is applied.

1. **Per pass (D).** A pass may introduce an error only if that error carries a single machine-applicable fix, so the next pass can take it. Any other new error needs a human and refuses the run, as before.
2. **Final state (G).** The accepted state may hold no *error* the input did not. It may hold warnings and hints the input did not: they do not fail a build, and they are reported afterwards exactly as `check` reports them.
3. **Severity is the registry's** (`Severity::for_error`): a code the registry knows as a warning or hint never refuses; anything else, including a code the registry does not hold, is an error and does.
4. **`--fix=<code>`** uses the same gate and so follows the same rule; naming a code only narrows which fixes are taken.

**Consequences.** A project upgrading across a breaking increment can apply a codemod without first resolving every lint the fix reveals; those lints are listed after the run for a human to decide. The guard that matters, a fix that would leave the project with a new error nobody can fix mechanically, is unchanged and is pinned by unit tests. A warning the fix reveals is never silently hidden: the run still prints it. The CLI help, the CLI reference, the "apply a migration without an editor" guide and the Upgrading entries for v0.651.0 and v0.709.0 say so.
