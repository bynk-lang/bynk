---
level: patch
changelog: Two flaky workerd system tests are fixed at their cause (#4578). `dev_inspect_agents` now releases each round of concurrent adds as an inspect read begins and waits for it to finish, so reads overlap every round instead of failing `answered >= 2` on a loaded runner (5 retried runs in two days). The streamed-body R2 overrun ends where the cap trips, which avoids, without fixing, the Windows early-response reset in `wrangler dev`'s proxy that failed it twice
---
