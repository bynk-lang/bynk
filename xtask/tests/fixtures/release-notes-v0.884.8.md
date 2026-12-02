## What's Changed
* Agents: `AgentBusy` answers `503` with `Retry-After`, and `@busyAfter(d)` lowers the 30-second wait by @accuser in https://github.com/bynk-lang/bynk/pull/4230
* List: filterMap, zipWith, takeWhile, skipWhile and count(p) by @accuser in https://github.com/bynk-lang/bynk/pull/4257
* fix(check): a selected consumed type wins over an unselected bynk export of the same name by @accuser in https://github.com/bynk-lang/bynk/pull/4273
* A 400 RefinementViolation body no longer echoes the rejected value by @accuser in https://github.com/bynk-lang/bynk/pull/4282
* fix(check): a suite sees its target's function signatures under declared type names by @accuser in https://github.com/bynk-lang/bynk/pull/4274
* HTTP: authenticated responses are Cache-Control private by default, with @cache(noStore: true) by @accuser in https://github.com/bynk-lang/bynk/pull/4285
* Route any/all over an @indexed equality filter through the posting list (#4300) by @accuser in https://github.com/bynk-lang/bynk/pull/4358
* Add @unique(by:) for store Maps (#4038) by @accuser in https://github.com/bynk-lang/bynk/pull/4370
* HTTP: @rateLimit(Limiter, key: clientIp) refuses a request before its body is read (#3926, part 1) by @accuser in https://github.com/bynk-lang/bynk/pull/4407
* HTTP: @rateLimit key: identity verifies the caller before the body is read (#3926, part 2) by @accuser in https://github.com/bynk-lang/bynk/pull/4422
* OpenAPI and client: list the 429 (RateLimited, Retry-After) of an @rateLimit route (#4434) by @accuser in https://github.com/bynk-lang/bynk/pull/4447
* Storage: migrate sweep reports existing @unique(by: …) duplicates by @accuser in https://github.com/bynk-lang/bynk/pull/4478
* Agents: @jurisdiction pins an agent's Durable Object ids, and a change is destructive in the deploy plan by @accuser in https://github.com/bynk-lang/bynk/pull/4492
* D1: @jurisdiction pins a database at creation; a change on a provisioned database is refused (#3820) by @accuser in https://github.com/bynk-lang/bynk/pull/4499
* Wire names: @name on any field, variant and payload field, and @discriminator on a sum (#3975) by @accuser in https://github.com/bynk-lang/bynk/pull/4508
* site: highlight a field's `replaces` clause (take @bynk-lang/site-theme 0.4.1) by @accuser in https://github.com/bynk-lang/bynk/pull/4530
* Container: type an instance's names with @instances(by: K) (#4112) by @accuser in https://github.com/bynk-lang/bynk/pull/4580
* Container: a typed @instances key no longer suppresses unbounded_instances on an open route (#4584) by @accuser in https://github.com/bynk-lang/bynk/pull/4591
* http: one clientIp and one identity @rateLimit on a route, in a fixed order by @accuser in https://github.com/bynk-lang/bynk/pull/4656
* site: take @bynk-lang/site-theme 0.4.2 and its typed HTML grammar (Closes #4717) by @accuser in https://github.com/bynk-lang/bynk/pull/4728
* build(deps-dev): bump @types/node from 26.6.6 to 26.6.11 in /bynk-emit/runtime by @dependabot[bot] in https://github.com/bynk-lang/bynk/pull/4747

## New Contributors
* @bynk-stamp[bot] made their first contribution in https://github.com/bynk-lang/bynk/pull/4366

**Full Changelog**: https://github.com/bynk-lang/bynk/compare/v0.661.1...v0.884.8
