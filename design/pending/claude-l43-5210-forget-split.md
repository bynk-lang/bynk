---
level: patch
changelog: The new `bynk lock forget-split` removes a Worker's recorded gradual deployment from `bynk.deploy.lock` where `bynk revert` found the ledger and the account disagreeing about the split, so that a revert then reads the split from the account's history; it reads the deployments, never writes to Cloudflare, and the two refusals now name it
---
