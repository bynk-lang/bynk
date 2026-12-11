---
level: patch
changelog: `bynk check --fix` is no longer refused, and no longer writes nothing, when applying a fix makes a warning appear: only a new error the fixes introduce that has no single machine-applicable fix stops a run, and `--fix=<code>` follows the same rule (a warning a fix reveals, such as `bynk.option.error_discarded` once a `1.days` parses, is reported as `check` reports it)
---
