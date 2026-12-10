---
level: patch
changelog: A live `bynk deploy --percentage` or `--promote` run now prints its split warnings in the text output (for example `bynk: warning: bynk.split.cron_both_versions: …`), as the JSON plan always carried them, and a plain deploy refused for an open split prints `bynk.split.open` with its message
---
