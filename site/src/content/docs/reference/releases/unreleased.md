---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v0.923.1**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v0.924.4** | `bynk deploy --percentage` refuses a split in which a service contract differs between two versions that can meet across a service binding, even when the change is compatible (`bynk.split.contract_changed`), because a callee accepts only a caller hash it provides or its contracts lock records, and a split adds nothing to that lock, so every call across such a pair failed; ship a contract change with an ordinary `bynk deploy` and split changes that leave contracts the same (part of #5284) |
| **v0.924.3** | bynk test --against now reports a route's redirect as its own answer, so SeeOther and the other redirects hold against a deployment, instead of following it to the page it names |
| **v0.924.2** | A live `bynk deploy --percentage` or `--promote` run now prints its split warnings in the text output (for example `bynk: warning: bynk.split.cron_both_versions: …`), as the JSON plan always carried them, and a plain deploy refused for an open split prints `bynk.split.open` with its message |
| **v0.924.1** | bynk tail now gives a .bynk frame the runtime already mapped relative to the project root, as in src/faultprobe.bynk:15:3, in exception events and in the fault frames of a request event |
| **v0.924.0** | A case that drives a route an `Oidc` actor guards is now refused before a `bynk test --against` run (`bynk.test.remote_unsupported_oidc`, naming the target) and skipped under `--skip-unsupported`, instead of running and failing with a runtime error about an in-process Worker |
| **v0.923.5** | `bynk test --coverage` lists and counts only the project's own source files; the standard library's sources (`bynk.bynk`, `cloudflare.bynk`, `types.bynk`) no longer appear in the table or the total, in the report or in the JSON |
| **v0.923.4** | A `system` suite over a handler that sends with `detach` now compiles under `bynk test --against <target>` instead of failing with a TypeScript TS2393 (duplicate function implementation); the remote build's retry helper has its own name |
| **v0.923.3** | `bynk test --mutate` no longer generates a mutant that only weakens an `ensures`, `invariant` or `transition` (no case can fail it, so it only ever reported as a survivor), and `[test.mutate] exclude` can name a rule clause (`unit.decl.clause_name`, or `unit.decl.ensures` for every clause of a kind), with an error for a clause that does not exist |
| **v0.923.2** | bynk test --smoke builds a route's headers argument from the type the route declares (a record such as UploadHeaders is fabricated by Val, only the raw RequestHeaders view is built empty), gives a streamed upload's Stream[Bytes] body one chunk, and skips and names a route whose header record Val cannot fabricate, instead of failing the whole run with "this is a bug in --smoke" |
