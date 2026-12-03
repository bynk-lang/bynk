---
level: patch
changelog: CI gets a `/ci` command (S3.3, #4944): a repository writer comments `/ci` on a same-repository pull request whose CI event GitHub dropped, and `ci.yml` is started on its head by `workflow_dispatch`, which refuses to run for any other commit; no empty commit and no close and reopen
---
