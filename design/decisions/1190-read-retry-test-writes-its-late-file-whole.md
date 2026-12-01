# 1190 — The read-retry test's late file appears whole, as the real writer's does

- **Status:** Accepted (v0.883.1)

**Context.** `a_notfound_that_clears_is_retried_to_success` (#4769, #4770) starts a thread that, after 30 ms, creates the snapshot a retrying read is waiting for. It used `fs::write(path, ..)`, which creates the file and then fills it, so a retry landing between the two reads an empty file and the assertion `read == "late\n"` fails with `left: ""` (seen in a trial of an unrelated pull request).

**Decision.** The thread writes `.late.ts.tmp` beside the path and renames it over, as the shared writer does, so the file is absent or whole. The test still asserts what it asserted: a `NotFound` that clears is retried to success, and with no retries a missing file errors at once.

**Consequences.** On a 4-core container with four CPU burners, running the test's binary 1000 times before the change failed twice (`left: ""`, `right: "late\n"`); 4000 runs after failed none.
