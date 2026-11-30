---
level: patch
changelog: A deploy test that checks wrangler's messages no longer fails when the test binary is started with SIGINT ignored, such as from a backgrounded shell
---

## ADR: wrangler-messages-test-resets-its-signals
title: The wrangler-messages test starts its stand-ins from SIGINT and SIGTERM at their default
summary: One call to `crate::stop::reset()` under the test's existing lock; no production code changes

**Context.** `every_wrangler_operation_of_the_resource_kinds_keeps_its_messages` has a case, `deploy · interrupted by SIGINT`, whose stand-in wrangler is a shell script that signals itself with `kill -INT $$`. A child inherits an ignored SIGINT, and a test binary started from a backgrounded shell (`... &`, or `trap '' INT`) has it ignored, so the `kill` does nothing and the script reaches its `exit 99`: the case shows `exit 99 wrangler deploy failed` where the fixture has `ok Interrupted` (#4754). `move_e2e_tests` already resets the signals for the same reason.

**Decision.** The test calls `crate::stop::reset()` (test-only: SIGINT and SIGTERM back to `SIG_DFL`) right after taking `stop::TEST_LOCK`, which it already holds so that no other test signals this process during it. No production code changes, and the fixture is untouched.

**Consequences.** The test passes however the test binary was launched. Run directly under `trap '' INT` it failed before and passes after; the whole `bynk` lib passes with SIGINT ignored. `cargo test` itself restores SIGINT for the test binary it starts, so the failure shows only when the binary is run directly or from a shell that backgrounds it.
