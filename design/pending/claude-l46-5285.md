---
level: patch
changelog: A `bynk deploy` that sets a secret (`--secret`, `--secrets-file` or `--force`) while a Worker it would deploy has an open gradual deployment is now refused with `bynk.split.secrets` as well as `bynk.split.open`, so the message names the secret and not only the split; nothing is pushed or written, as before. `bynk deploy --plan` shows both as warnings
---
