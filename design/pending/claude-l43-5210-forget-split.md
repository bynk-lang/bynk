---
level: patch
probes: deploy_ledger_writes
raises: deploy_ledger_writes — `bynk lock forget-split` (#5210) removes one split record from bynk.deploy.lock by hand: a second ledger write beside apply's and revert's, which cannot go through apply's LedgerWriter because the command holds no plan and writes nothing to the account
changelog: The new `bynk lock forget-split` removes a Worker's recorded gradual deployment from `bynk.deploy.lock` where `bynk revert` found the ledger and the account disagreeing about the split, so that a revert then reads the split from the account's history; it reads the deployments, never writes to Cloudflare, and the two refusals now name it
---
