---
level: patch
changelog: The Book states how a test addresses a route with path parameters, that `Log.since(t)` includes `t` while `before(t)` does not, and how `advance Clock by` moves a log's stamps; it also says responses stay tagged unless `json { options: plain }` is set while requests read leniently, and clears up the event-delivery wording (#5036, part 2)
---
