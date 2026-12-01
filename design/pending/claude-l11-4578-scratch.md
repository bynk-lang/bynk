---
level: patch
changelog: Two workerd smoke tests that used the same project name no longer delete each other's scratch directory, which made one of them time out waiting for a wrangler log that had been removed
---

## ADR: workerd-smoke-scratch-directories-are-unique
title: Each workerd smoke run gets its own scratch directory
summary: `binding_workerd`'s smoke helper names its scratch directory by project, process and a run count; no assertion or production code changes

**Context.** #4578 lists workerd system tests that fail under load with wrangler never logging `Ready`. `binding_workerd::run_smoke_awaiting` made its scratch directory `bynk-binding-workerd-{project}-{pid}` and deleted it when it started and when it finished. Two tests pass the project name `q-smoke` (`binding_workerd`'s queue test and `pass_through_workerd`'s root pass-through test) and run in one test process, so they shared a directory and each removed the other's `wrangler.log`, `out` and project. The test that lost saw no `wrangler.log` at all ("could not read ... No such file") and waited out its 180 s boot deadline. Run alone, or with the two apart in time, both pass, which is why it looked like load.

**Decision.** `scratch_dir(project)` adds a per-process run count to the name, so every run has a directory of its own. A test asserts that two runs of one project name do not share one. Nothing is retried, skipped or loosened.

**Consequences.** On a 4-core container with the `workerd` group at 24 threads and four CPU burners, `workers_queue_delivers_to_a_bynk_consumer_on_workerd` failed in 10 of 10 iterations before this change; the counts after are in the pull request. This does not claim the other flakes in #4578 (`stream_request_body`, `ai_stream`, `cron_failed`, the websocket port) are explained: none reproduced in the soaks.
