# 1145 — A deploy's visibility wait says how long it slept

- **Status:** Accepted (v0.848.1)

**Context.** #4098 (#4657) made a deploy wait, for up to 30 s, until Cloudflare shows what it has just created. The wait printed nothing unless it gave up, so a run's output could not show how long the platform lagged. The live check of a fresh-account first deploy is meant to set the real figure behind the 30 s cap, and the coordinator asked for the wait times in the output to record it.

**Decision.**

- `visible::wait_until` answers how long it slept before the resource was seen (`Some(slept)`, zero when seen at once), or `None` when the wait ran out.
- `visible::shown` turns a wait into its note: `bynk: note: Cloudflare showed <the queue or new Worker> after N s` when it slept, and nothing when it did not.
- The queue step and the forgiven first upload's wait print the note on stderr as the wait ends, so a timestamped log shows when.

**Consequences.** A deploy whose platform lagged now says so, with a figure; the common case, where everything is visible at once, is unchanged and silent. The live check reads its timings from these notes instead of from gaps between lines.
