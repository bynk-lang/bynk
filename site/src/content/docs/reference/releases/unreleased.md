---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.3.0**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5724** | A Worker logs the declared route when an HTTP handler answers `500`, such as `shop.api GET /orders/:id answered 500` (#5720). A fault already named its route; an answered `500` left only the path that was asked for |
| **#5723** | `bynk deploy` names the Git commit in each version's message on Cloudflare, ending in `-dirty` for changes that weren't committed, and a `from tail` handler reads it as `TraceEvent.commit` (#5718). The commit becomes visible to anyone who can see the account's versions |
| **#5722** | Inbound email reads `Reply-To` and `Cc` with `postal-mime` 4.3.0, a security update. A malformed entry that could be read as more than one address is now left out of `mail.replyTo` and `mail.cc`, where one of its possible readings could appear before |
| **#5721** | `[workers.observability]` takes `issues = true`, which keeps [Cloudflare's Issues](https://developers.cloudflare.com/workers/observability/issues/) on for the project's Workers, and a worker group can override it (#5719). Before, switching Issues on in the dashboard lasted only until the next `bynk deploy` |
| **#5717** | A `from email` handler that faults is now reported to Cloudflare as an exception, as an HTTP, cron or queue fault already was, so `wrangler tail` and a Tail Worker see it. The report has the fault's class and stack, never its message or any of the mail |
