---
level: patch
probes: ts_raw_sites_emit
changelog: On `workers`, a Worker's `queue` entry now routes a batch from one of its own queues by the queue's exact name in the environment `bynk deploy` writes into `__BYNK_ENVIRONMENT`, so `jobs` and `jobs-high` stay apart in every environment without #4643's longest-prefix guess; a batch no consumer takes, from an event queue or the project's own, is logged as `queue <name> unrouted`, reported as a fault and retried instead of being acknowledged unhandled, so after its retries it goes to the queue's dead-letter queue if it has one; a group Worker routes its members' event queues by the names the deploy gives them, so a long-named subscriber's events reach it under `--env` (#4652)
---
