---
level: minor
changelog: `bynk deploy --dry-run --format json` reports a Worker's static assets: each context of a Worker that serves `asset` files carries `assets` with the `directory` (relative to the build output), the `files` and `bytes` it uploads, and an `action` of `create` for a Worker not yet deployed in the environment (left out for a deployed one, since the plan cannot tell an update from no change); a Worker with no assets has no entry (#4965)
---
