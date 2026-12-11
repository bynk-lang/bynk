---
level: patch
probes: diagnostic_coverage, explained_codes
changelog: A promoted caller keeps the version override it was uploaded with, so a later split of its callee now warns (`bynk.split.pin_baked`) when that pin names the version the callee serves, and says to redeploy the caller; `bynk revert --worker` of a callee a split candidate caller is pinned to is refused (`bynk.revert.split_pinned`), naming the caller to revert first; a candidate callee built before a stable caller expected a contract is refused for that caller (`bynk.split.contract_not_accepted`); and the plan reports the share of the project's own calls a pinned callee's candidate serves, `N(2 − N)`, as `effective_share`, labelled as calculated (part of #5284)
---
