---
level: patch
surface: internal
changelog: A `from email` handler that faults is now reported to Cloudflare as an exception, as an HTTP, cron or queue fault already was, so `wrangler tail` and a Tail Worker see it. The report has the fault's class and stack, never its message or any of the mail
---
