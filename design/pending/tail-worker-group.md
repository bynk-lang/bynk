---
level: patch
surface: experimental
changelog: A `from tail` service in a `[deploy.workers]` group is deployed with its handler; the group's Worker had no `tail()` export, so it received nothing. A `system` suite over a group with a `from cron` service type-checks again (#3517)
---
