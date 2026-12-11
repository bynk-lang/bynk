---
level: patch
probes: diagnostic_coverage, explained_codes
changelog: A `bynk deploy --percentage` of a callee alone (`--worker` or `--context`) whose contract changed compatibly now goes ahead: the candidate is built answering the older contracts its stable callers were compiled against, recorded in `bynk.contracts.lock` (commit it), in the ledger's split entry and in the plan's `lock_changed`; a promote leaves the lock alone and `bynk revert` removes exactly what the split added. A split that also moves the caller's candidate is still refused as `bynk.split.contract_changed` until the candidate caller can be pinned (part of #5284)
---
