---
level: patch
changelog: The gradual-deployments guide and the CLI reference now carry the whole contract-across-versions story: a worked example (split, commit the contracts lock, read both error streams by `version`, adjust, promote, revert), the callee's share `(100 − M)·N/100 + M`, the four warnings and the refusal-versus-warning rule, and that a different Worker deployed while a split is open is reported as `bynk.deploy.contract_skew`; `bynk explain bynk.split.contract_not_accepted` covers both pairs it refuses (part of #5318)
---
