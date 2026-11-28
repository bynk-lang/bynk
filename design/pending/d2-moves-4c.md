---
level: patch
changelog: An end-to-end test now runs a whole `bynk deploy --move-agent` against a fake wrangler and a fake Cloudflare REST API, covering a move from receive to go-live, a resume after an interrupted commit, and a commit the namespace listing does not confirm, which is never pushed live (#3565)
---
