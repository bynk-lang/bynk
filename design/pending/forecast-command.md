---
level: minor
surface: tooling
changelog: `bynk forecast` works out what a project will cost on Cloudflare in a month. It reads the routes, schedules and calls from the code, and the numbers the code can't give (visits, list sizes, CPU time) from a `forecast.toml` that `--init` writes. `--scenario` tries other numbers, such as ten times the users. It reads no Cloudflare account
---

## ADR: forecast-from-the-call-map
title: A cost forecast joins the call map to stated assumptions
summary: What `bynk forecast` reads, what it asks for, and what it never guesses

**Context.** Cloudflare reports what an account has used, by product. It can't say
which route caused it, or what a change in use would do. The compiler knows what
each route and schedule calls, how often each schedule runs, and how many rows an
agent's write touches, because the storage layout is fixed (ADR 0785). It does not
know how often a route is called, how long a list is, which branch runs, or how
much CPU time is used.

**Decision.** `bynk forecast` multiplies the call map by numbers the project
states in `forecast.toml`, and prices the result.

- The calculation is a module of `bynk-ide` that does no I/O, beside the call map
  it reads. It takes the model, the assumptions and the prices as plain data, and
  `--format json` prints all three, so another program can repeat it.
- A branch gives a range, from its cheapest side to its dearest, and each `?` is
  taken to succeed. A range is honest about what the code can't say. A
  capability's `per_month` replaces the count from the code where the real number
  is known, such as the emails sent.
- A value that is missing is listed and left out, and the total then reads "at
  least". Nothing is filled in with a guess.
- The prices ship with the toolchain, with the day they were read and the page
  each came from. The command warns when they are over 90 days old, and `--prices`
  replaces them.
- It prices Workers, agents, D1, KV, email and logs on the Workers Paid plan. Any
  other paid product the project uses is named as not priced.
- It needs no Cloudflare credentials and makes no request to Cloudflare.

It is part of the tooling, so it needs no `[unstable]` entry.

**Consequences.** A project can compare its costs at another size, or before and
after a change to its code, without deploying it. The figures are only as good as
the numbers in `forecast.toml`, so the report repeats them. The shipped prices need
checking against Cloudflare's pages, and a new priced product needs both a price and
a count in the cost model. Reading real use, to fill in the file or to check a
forecast against a bill, is left for later.
