---
level: patch
probes: diagnostic_coverage, explained_codes
changelog: A project-wide `bynk deploy --percentage` that changes a contract now goes ahead: the callee's candidate answers its stable callers (D11-1), and the caller's candidate is uploaded pinned to it with a `BYNK_SPLIT_PINS` variable, which the emitted runtime turns into `Cloudflare-Workers-Version-Overrides` on its calls, so it never reaches the callee's stable; only an edge whose contract changed is pinned, the ledger's split entry records the pins, and the candidate callee serves about `N(2 − N)` of the project's own calls. `bynk.split.contract_changed` is replaced by `bynk.split.contract_callee_fixed` (a candidate caller whose callee is not split), `bynk.split.contract_not_accepted`, `bynk.split.pin_stale` and `bynk.split.pins_too_large` (part of #5284)
---
