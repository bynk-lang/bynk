---
level: patch
changelog: Test suite only: five integration-test helpers that name a scratch directory by the process and a name now also count the directories made, so two tests that pass one name can never share a directory; nothing in bynk itself changes
---

## ADR: integration-test-scratch-directories-are-unique-per-call
title: Five integration-test helpers give each call a scratch directory of its own
summary: A per-process count in the name of each, and a test per pattern that two calls with one name do not share a directory

**Context.** #4794 found two workerd tests that passed one project name and so shared, and deleted, one scratch directory. An audit of every `temp_dir()` site in `bynk-tests` found no other collision today, but three patterns where the same would happen the day two tests pass one name: `emit` in `platform_nodes` and `cross_context_nodes` (both named `bynk_platform_<pid>_<fixture>` and removed the directory before and after use, whatever the other did); `scratch` in `ord_bound_fixes` and `key_bound_fixes` (one directory per file, one file per `name`); and `codes` and `diagnostics` in `store_checker` (one name shape, `bynk_store_<pid>_<tag>`, for two helpers). `test_calls_nodes` already had the count (#4405).

**Decision.** Each of these takes a per-process count into the name, as `test_calls_nodes` does, so every call has a directory of its own. The two `emit` helpers also get distinct prefixes (`bynk_platform_` and `bynk_xctx_nodes_`), because each file's count starts at zero. One test per pattern asserts that two calls with the same name do not share a directory (or, for `scratch`, a path) and, for `scratch`, that each file keeps its own text. No behaviour of any test changes.

**Consequences.** None of the five can collide by a name chosen later. The audit's other findings are unchanged: nothing else in `bynk-tests` names a directory or port in a way two tests can share.
