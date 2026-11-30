---
level: patch
changelog: The test that guards the shared-snapshot bless no longer fails on Windows when a reader opens a snapshot at the instant a bless replaces it; every reader of a shared snapshot now retries that one case for a bounded time
---

## ADR: shared-snapshot-readers-retry-notfound-on-windows
title: Readers of a shared snapshot retry a `NotFound` on Windows, for a bounded time
summary: A bless still renames a temporary file over each changed snapshot; every reader reads through `read_snapshot`, which retries `NotFound` at most 20 times, 5 ms apart, on Windows only

**Context.** #4540 made a bless of the shared snapshots rename a temporary file over each changed one, so a concurrent reader sees the old bytes or the new ones and never a partly written file, and #4572's race test (`a_bless_never_hides_a_snapshot_from_a_parallel_reader`) holds that. On Windows, replacing an existing file is not guaranteed to leave the destination openable for a concurrent opener, and the test's Windows leg failed with a reader finding `std/bynk/m4/f19@a+b.ts` missing during a bless (os error 2), on both attempts within the run (#4769).

**Decision.** The guarantee is stated per platform in the module doc: never a partly written snapshot anywhere; on Unix `rename(2)` is atomic, so old-or-new; on Windows old-or-new, or a transient `NotFound`. One helper, `read_snapshot`, reads a snapshot and retries `NotFound`, and only that, up to `READ_RETRIES` times (20 on Windows, none elsewhere), `READ_RETRY_PAUSE` (5 ms) apart, about 100 ms in all, far longer than a replace. The real readers (`check_regions`, `expand`) and the race test's readers all read through it, so the test still asserts that no reader finds a snapshot missing or partly written, through the production read path. A snapshot that really is missing still fails, after that wait; a new test holds that, and that no other error is retried. Only `NotFound` is retried, because it is the one error observed; the module doc says why a `PermissionDenied` (or the writer's own `rename` failing) is not guessed at, and what to do if the Windows leg shows one. The retry is checked on every platform by `read_retrying`, which takes its bound as arguments. Not done, on purpose: the writer is unchanged (no `ReplaceFileW`, which has its own failure cases with other openers), and the test is neither skipped nor loosened.

**Consequences.** The race test passes on Windows when a replace and an open coincide, and a missing shared snapshot on Windows takes about 100 ms longer to report. The Windows leg of the pull request is the check; it cannot be run on Linux.
