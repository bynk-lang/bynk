---
level: patch
changelog: The deploy plan's and `bynk build --format json`'s bundle `size` now documents `limit_bytes`. No release sets it, so it is always absent and means "no limit is claimed". Cloudflare's 64 MiB Worker size limit is on the uncompressed bundle, the same on the Free and Paid plans, with no compressed limit, so a check compares `raw_bytes`; `raw_bytes` and `gzip_bytes` are defined, and a test pins both
---
