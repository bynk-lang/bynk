---
level: patch
changelog: The CI sweep now also runs on every push to `main` (S3.3, #4944): `due.yml` looks for open pull requests and queue groups whose `ci.yml` event was dropped, reports them once on the "CI runs missing" issue and points at `/ci`; the scan moves to `scripts/ci/ci-sweep-scan.sh` (the cron stays until S3.5), and a `/ci` dispatched run joins its pull request's concurrency group so a later push cancels it
---
