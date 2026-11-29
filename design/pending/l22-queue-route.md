---
level: patch
probes: ts_raw_sites_emit
changelog: On `workers`, a Worker's `queue` entry now routes a batch from one of its own queues by the queue's exact name in the environment `bynk deploy` writes into `__BYNK_ENVIRONMENT`, so `jobs` and `jobs-high` stay apart in every environment without #4643's longest-prefix guess; a batch no consumer takes, from an event queue or the project's own, is logged as `queue <name> unrouted`, reported as a fault and retried to its dead-letter queue instead of being acknowledged unhandled (#4652)
---
