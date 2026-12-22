---
level: patch
surface: tooling
changelog: `bynk migrate sweep` sweeps each environment on its own Cloudflare account, which `bynk deploy` now records in `bynk.deploy.lock` and `--account ENV=ID` can name. It no longer raises a class's floor over an environment whose account isn't known, and it stops before changing anything when an account has no Worker of the expected name (#5575)
---

## ADR: migrate-sweep-per-account
title: `bynk migrate sweep` sweeps each environment on its own account, and raises no floor over an unknown one
summary: The ledger records the account each Worker was pushed to; a floor rises only when every environment's account is recorded or given

**Context.** ADR 0558 lets a class's floor rise after one run that completed every
environment the ledger records. The run read and changed one account, the one in
`CLOUDFLARE_ACCOUNT_ID`, but a project's environments can be on different accounts
(#5575). Reproduced against fakes:

- When the run's account still held an old Worker with the other environment's
  name, the sweep took it for the live one and raised the floor over instances it
  had never listed. The next build would then drop steps those instances need.
- When the account had no such Worker and `--url` gave its host, no floor rose,
  because the deployment time could not be read. The run still went on to set its
  key there.

**Decision.**

1. **The ledger records the account.** Each push writes the `CLOUDFLARE_ACCOUNT_ID`
   it ran under to the Worker's record, as `account`. With the variable unset,
   wrangler's login picks the account and bynk doesn't see which, so the push
   records none and clears any earlier one. An account id is an identifier, not a
   credential, so it may be committed (ADR 0195 D1).
2. **Each environment is swept on its own account**, with the run's one token: the
   REST calls and wrangler's secret changes both go there. One run over a project on
   several accounts can therefore raise its floors, if the token reaches them all.
3. **`--account ENV=ID` names an account the ledger lacks**, such as one deployed
   only from CI, whose ledger isn't committed back. One that contradicts the ledger
   is refused.
4. **An unknown account holds the floor.** The environment is still swept, on
   `CLOUDFLARE_ACCOUNT_ID`, and the output gives the option that would settle it.
   This holds for a project with one environment too: a Worker's name does not prove
   which account it belongs to.
5. **A missing Worker refuses the run** before it sets any key.

**Rejected.** Recording per environment which version was fully swept, so that
separate runs add up to a floor rise. A build deployed between two such runs could
store older instances behind the first, and ADR 0558 keeps the sweep's results out
of the ledger because a recorded copy goes stale.

**Consequences.** Until its next deploy with `CLOUDFLARE_ACCOUNT_ID` set, a project
with an existing ledger passes `--account` to raise a floor. A project whose tokens
each reach one account can migrate with `--env`, and can't raise a floor.
