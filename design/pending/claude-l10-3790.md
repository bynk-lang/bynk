---
level: minor
changelog: A deployed Worker can record a sample of its requests (#3790) — `[deploy.environments.<env>] trace_sample = 0.01` makes `bynk deploy --env <env>` build it with the request recorder, off by default and unchanged without it; `bynk deploy --plan` reports the rate, and `bynk tail --format json` writes each sampled request as a `request` event in `bynk dev --trace-events`' shape, with its route as the declared pattern
---
