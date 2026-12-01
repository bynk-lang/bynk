---
level: patch
changelog: Test suite only: the workerd system tests limit how many wranglers boot at once across the whole test run, to one and a half per core by default, so a machine with more tests than cores no longer fails them with "wrangler had not logged Ready"; nothing in bynk itself changes
---

## ADR: workerd-smokes-limit-concurrent-wrangler-boots
title: A cross-process limit on how many wranglers boot at once in the workerd tests
summary: `Wrangler::spawn` takes one of `ceil(1.5 × cores)` machine-wide slots, held until the boot wait ends; `BYNK_TEST_WRANGLER_BOOTS` overrides it (`off` or `0` for none)

**Context.** #4578 lists workerd system tests that fail under load with "wrangler had not logged `Ready` ... within the 180s boot deadline". The soaks in the pull requests for it found that none of those failures is an assertion: a `wrangler dev` boot is minutes of CPU on a loaded machine, and the harness started as many as the test runner had threads, so on a machine with more tests than cores they slowed each other past the deadline. One cause was found and fixed on its own (two tests sharing a scratch directory, #4794). The rest is saturation.

**Decision.** `Wrangler::spawn` takes a boot slot before it starts the process and `wait_until_ready*` gives it back when the boot wait ends, however it ends. A slot is an exclusive `File::try_lock` on `slot-<k>` in `$TMP/bynk-test-boot-slots-<user>`, so it is shared by every test process of that user (nextest runs each test as its own process) and the kernel frees it when its holder dies. The limit is an optimisation, not a gate: if no slot file can be opened and locked at all (an unwritable or full temp directory, a file system without locks) a boot goes ahead without one and says so on stderr, and a boot that has queued for 60 s says so once. The limit is `ceil(1.5 × cores)`, at least two; `BYNK_TEST_WRANGLER_BOOTS` sets it (`off` or `0` for no limit). The harness's own tests of the stopping code spawn `sh` with `Wrangler::spawn_unslotted` and take none. A thread holds at most one slot however many wranglers its test boots, so a test that boots two Workers never waits for a second slot while holding the first. The 180 s deadline starts when the wait does, after the slot is taken, so time spent queued is not charged against it. Not done, on purpose: a retry, a longer deadline, a skip, or any weaker assertion.

**Consequences.** Measured on a 4-core container with the `workerd` test group (200 tests; wall time per run, failures of 200):

| load | uncapped | cap 4 | cap 6 (default) | cap 8 |
|---|---|---|---|---|
| 48 threads, 8 CPU burners | 43, 39, 3, 44, 43, 43 failures; 233 to 369 s | 0 failures; 155 to 161 s | 0; 131 to 135 s | 0; 119 to 128 s |
| 24 threads, 4 burners | 0; 93 to 104 s | 0; 122 to 132 s | 0; 106 to 117 s | 0; 98 to 101 s |
| 12 threads, no burners | 0; 76 to 77 s | 0; 83 to 86 s | 0; 71 to 75 s | 0; 75 to 83 s |

The default is the one that costs nothing measurable at normal load and removes the saturation failures. CI runs `cargo nextest` with one test per core, so there at most `cores` boots are ever in flight and the cap (`1.5 × cores`: 6 on a 4-core hosted runner) does not bind; it matters when the thread count is raised or the machine is shared. A slot can be free a few milliseconds after its holder drops it, because another thread's `fork` holds a copy of the descriptor until its `exec`; waiters poll, so nothing depends on it, and the tests that check release wait for it. This does not explain every flake in #4578: `stream_request_body` has not reproduced.
