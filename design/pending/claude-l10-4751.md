---
level: patch
changelog: The deploy plan now says `create`, not `reuse`, for an event queue that `bynk.deploy.lock` records but the account no longer has (deleted out of band); the push already made it again. The redrive guide's clean-up note gives the deletion order Cloudflare enforces (a bound event queue can't be deleted, error 11005)
---
