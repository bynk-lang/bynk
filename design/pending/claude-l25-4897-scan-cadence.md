---
level: patch
changelog: CodeQL runs daily and Scorecard weekly instead of on every commit, the `macos-tsc` workflow is retired, and a merge starts one docs deploy run instead of two (#4897)
---

## ADR: docs-deploy-one-trigger
title: The docs site deploys from one trigger, the merge's push
summary: deploy-site.yml drops its workflow_run trigger; a commit the queue did not test ships with the next merge's range

**Context.** ADR 0884 gave `deploy-site.yml` two triggers: a `push` fast path that deploys a queue-merged commit at once, and a `workflow_run` backstop that deploys a commit when its own push run on `main` passes (the stamp's commit, a direct push, a retry of a failed fast path). A merge then produced two runs of the workflow, and the backstop's run mostly found the fast path had already deployed: 2,087 runs in 22 days, 648 of them skipped (the CI/CD audit, #4808).

**Decision.** The `push` trigger stays and `workflow_run` goes. The fast path is the one that fixes the latency 0884 was written for: the queue has passed the commit when it lands, whereas `main`'s own run is replaceable by a newer push (one pending run per concurrency group, which D6 keeps), and on 22 November 2026 that left the site stale for 65 minutes. Dropping the backstop also removes the workflow's only `workflow_run` checkout of a SHA named by another run (the shape Scorecard reports as Dangerous-Workflow). `decide` keeps its rule that a commit is deployed only if the queue passed it, and it judges every change since the previous *queue-passed* commit. Only those commits get a judging run of their own now, so only they bound a range: bounding it by `main`'s own green push runs (as before) would let a green stamp commit drop out of every range, so its changelog row would stay unpublished.

**Consequences.** A merge produces one run that deploys. A commit the queue did not test (the stamp's, an admin's direct push) is judged by its own `push` run, which finds no passed queue run and ends in about ten seconds; its changes ship with the next merge's deploy, because the next `decide` judges the whole range since the previous queue-passed commit, the stamp's commit included. A deploy that failed (a build or Cloudflare error) has no automatic second chance: re-run it, or dispatch the workflow. This replaces the backstop part of 0884; its fast path, its range rule and its newest-green-commit rule stand.
