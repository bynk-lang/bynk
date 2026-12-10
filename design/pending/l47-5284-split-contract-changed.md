---
level: patch
probes: diagnostic_coverage, explained_codes
changelog: `bynk deploy --percentage` refuses a split in which a service contract differs between two versions that can meet across a service binding, even when the change is compatible (`bynk.split.contract_changed`), because the callee checks a caller contract exactly and a split records no accepted hash, so every call across such a pair failed; ship a contract change with an ordinary `bynk deploy` and split changes that leave contracts the same (part of #5284)
breaking: A `bynk deploy --percentage` that changes a contract, even a compatible one such as a new optional response field, is now refused with `bynk.split.contract_changed`. It used to start, and then failed every call between the two versions with a contract mismatch. Ship the contract change with an ordinary `bynk deploy` (`--accept-compatible-skew` if callers lag behind), then split changes that leave every contract the same.
---
