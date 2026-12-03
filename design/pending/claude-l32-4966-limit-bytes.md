---
level: patch
changelog: `limit_bytes` in a bundle `size` is never set: Cloudflare's 64 MiB Worker size limit is on the uncompressed size, so compare `raw_bytes`, not `gzip_bytes`
---
