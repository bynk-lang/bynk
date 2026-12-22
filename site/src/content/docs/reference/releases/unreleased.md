---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0-rc.26**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5589** | Internal only, no change to the compiler. CI and the merge queue refuse a pull request that cuts a release while a merged increment is still waiting for the stamp, so a release can't ship a change its notes don't list |
| **#5584** | Internal only, no change to the compiler. `bynk-driver` and `bynk` refuse wildcard arms over enums, as `bynk-ts`, `bynk-model` and `bynk-emit` do (back-half paydown exit) |
| **#5586** | Only a release has a version now. A `bynk` built from `main` reports a development version such as `1.0.0-rc.27.dev`, [`bynk upgrade-notes`](/reference/tooling/bynk-cli/#bynk-upgrade-notes) on one includes the Unreleased entries, and a package's minimum `toolchain` treats it as the release it leads to |
| **#5585** | `bynk migrate sweep` sweeps each environment on its own Cloudflare account, which `bynk deploy` now records in `bynk.deploy.lock` and `--account ENV=ID` can name. It no longer raises a class's floor over an environment whose account isn't known, and it stops before changing anything when an account has no Worker of the expected name (#5575) |
| **#5583** | Every change is now tested against a frozen set of programs and stored agent data, so a 1.x release that would break either is caught before it merges |
| **#5581** | The note under a passing history property that names a handler no step of which changed the state now prints the run's seed, so `bynk test --seed` repeats it |
| **#5582** | Every change now declares which part of the 1.0 promise it touches, and from 1.0.0 one that would break a promised part is refused before it merges |
| **#5578** | `+`, `-` and `*` on `Int`, `Duration` and `Instant` [fault](/reference/operators/#int-overflow) when the result is past ±(2^53 − 1), and so does a `sum` whose total is, where the result was rounded to a wrong number; `bynk check --int-overflow` lists the multiplications that can get there, and a generated test sets an overflowing draw aside |
| **#5574** | Every failure report prints a record as Bynk writes it (`{ order: "o1", amount: 2500 }`): a comparison, `is`, `?`, contract or counterexample line printed one as JSON. `Val` of a record with a `File`, `Bytes`, `Duration` or `Instant` field now fills it, so `bynk test --smoke` answers a `@multipart` route instead of failing with a `TypeError` |
| **#5580** | Internal only, no change to the compiler. Each crate has a floor on its own unit tests, unit-test coverage is re-measured per crate, and 24 negative fixtures are retired, each replaced by a unit test (back-half paydown 3.2 to 3.4) |
| **#5566** | A CI run on `main` that failed only because GitHub never gave a job a runner is re-run, up to three times, and the nightly opens an issue only once those are spent |
| **#5567** | `bynk.toml` takes an optional `edition` in `[project]` and `[package]`, and `bynk new` writes it. `"2027"` is the only edition, so the key changes nothing yet; it is reserved so that every 1.x toolchain can read a manifest that declares it |
| **#5561** | An adapter binding that imports a file beside it by a relative path is now refused as `bynk.adapter.binding_import_unresolved`, naming the import, instead of failing `tsc` with a module that is not found |
| **#5570** | The Reference gains [Stability and compatibility](/reference/stability/), which says what 1.x promises not to break, and a release page whose increments break nothing now says there is nothing to change |
| **#5571** | Internal only, no change to emitted output. The TypeScript printer's tests are split into one file per concern (back-half paydown 2.6c) |
| **#5559** | An adapter binding in a nested directory (an adapter named `acme.jsonld`) imports the runtime as `./runtime.js` from where it sits, as the docs say, instead of failing `tsc` with a module that is not found |
| **#5558** | The sequence diagram shows the calls inside a `.race(…)`/`.within(…)` and draws a `par { … }` and a `.race(…)` as parallel blocks |
