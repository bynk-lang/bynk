---
title: "Forecast your Cloudflare costs"
---
`bynk forecast` works out what a project will cost on Cloudflare in a month. The
compiler already knows what each route and schedule calls. You supply the numbers
the code can't give, such as how many visits you expect, in a file called
`forecast.toml`. Change those numbers to see what growth would cost.

It needs no Cloudflare account, and makes no request to Cloudflare.

## A first forecast

From the project root:

```sh
bynk forecast --init                # write forecast.toml, with every value to fill in
bynk forecast                       # the month's cost
bynk forecast --scenario launch     # the same, with other numbers
```

For the [rate limiter](https://github.com/bynk-lang/bynk/tree/main/examples/rate-limiter),
a filled-in file could be:

```toml
[usage]
clients = 1000

[defaults]
cpu_ms = [1, 3]
agent_ms = 5
log_bytes = 500

[routes."GET /check/:client"]
per_month = "clients * 30 * 200"

[storage]
agent_storage_gb = 1

[scenarios.launch]
clients = 20_000
```

`bynk forecast --scenario launch` then prints:

```text
Cloudflare, a month, scenario `launch`: $130.55 to $135.35
US dollars before tax, Workers Paid plan ($5.00 of it), prices read 2026-12-27.

  Product                                         Use  Of allowance            Cost
  Agent active time, GB-s                      76,800           19%           $0.00
  Agent calls                             120 million     120 times          $17.85
  Agent rows written                      120 million          240%          $70.00
  Agent storage, GB                                 1           20%           $0.00
  Logs written, GB                                 60          120%           $2.50
  Logs stored, GB                                  14          140%           $0.40
  Worker CPU, ms           120 million to 360 million      12 times  $1.80 to $6.60
  Worker requests                         120 million      12 times          $33.00
Next allowance to run out: Agent storage, GB, at 5 times this use.

  Started by                 Runs          List price                Cost
  GET /check/:client  120 million  $192.36 to $197.16  $125.15 to $129.95
"List price" is what its use would cost with nothing included.

Assumed:
  clients: 20000
  CPU time a run, ms: 1 to 3
  time an agent is active a call, ms: 5
  logs a run, bytes: 500
  a range covers every branch the code could take, and each `?` succeeds
```

The project must check clean first.

## What it reads from the code

- Each route, schedule, and handler for events, queues, email and WebSockets.
- The calls each one makes to agents and platform capabilities, through functions,
  providers and other contexts.
- How often a `from cron` schedule runs.
- The rows that a write to an agent's `store` fields costs, indexes included.

A branch gives a range: the low figure takes the cheapest side of every branch, and
the high figure the dearest. Each `?` is taken to succeed. A call inside a loop over
a list is counted once for each item.

## What you supply

A value is a number, a range of two (`[5, 15]`), or an expression over the names in
`[usage]` (`"20 * clients"`), with `+`, `-`, `*`, `/` and brackets. A value that is
left out is listed as missing and not counted, and the total then reads "at least".

| Section | Values |
|---|---|
| `[usage]` | Your own names, such as `clients`, for the expressions to use. |
| `[defaults]` | For each run: `cpu_ms`, and `log_bytes`. For each agent call: `agent_ms`, how long the agent is active. `per_month` and `list_size` stand in for each route and list that has no number of its own. `service_binding = true` says that another of your Workers calls the routes. |
| `[routes."GET /path"]` | `per_month`, how often it is called. Also `cpu_ms`, `log_bytes` and `service_binding`, in place of the defaults. |
| `[handlers.name]` | `per_month`, `cpu_ms` and `log_bytes`, for handlers of events, queues, email and WebSockets. |
| `[schedules]` | Nothing is required. `name = "0 6 * * *"` tries another schedule. |
| `[loops."handler.list"]` | `size`, the average number of items in the list. |
| `[capabilities.Name]` | For D1, `rows_read` and `rows_written` for an average statement. For any platform capability, `per_month` is the month's calls, and replaces the count from the code. A key can name one operation: `[capabilities."Pages.put"]`. |
| `[storage]` | `agent_storage_gb`, `d1_storage_gb` and `kv_storage_gb`, on average over the month. |
| `[account]` | What the account's other projects use, by product (`workers_requests = 2_000_000`). They share Cloudflare's monthly allowances. |
| `[scenarios.name]` | Values to change: a `[usage]` name on its own, or any other value by its full name, such as `defaults.cpu_ms`. |

Set `service_binding = true` when a front end's Worker calls the project through a
[service binding](https://developers.cloudflare.com/workers/runtime-apis/bindings/service-bindings/).
Cloudflare bills the CPU time of those calls, but not a request. The front end's own
requests and CPU time go in `[account]`.

Use `per_month` on a capability when a call sits in a branch that seldom runs. An
email sent on a rare path otherwise makes the range very wide.

Cloudflare's dashboard has the real figures for a project that is already deployed:
CPU time and requests for each Worker, and rows read for each D1 database.

## What it prices

Workers requests and CPU time, agents (Durable Objects), D1, KV, email sending, and
Workers Logs, at list prices on the Workers Paid plan, in US dollars before tax. An
agent's rows read are not counted: Cloudflare includes 25 billion a month, then
charges $0.001 for each million. Any other paid product the project uses, such as
Queues or R2, is named under "Used and not priced here".

The prices ship with `bynk`, and the report gives the day they were read. It warns
when they are more than 90 days old. `--prices FILE` uses a table of your own, in
the form of [the shipped one](https://github.com/bynk-lang/bynk/blob/main/bynk-ide/src/forecast/prices.toml).

## Limits

- The forecast is only as good as the numbers you give it. The report repeats them.
- It does not read your real use, so it can't tell you what you have spent so far.
- `cpu_ms`, `agent_ms` and `log_bytes` are averages that you measure or estimate.
- Free plan limits, discounts and tax are not modelled.

`--format json` prints the cost model, your values and the prices with the result,
for a script or a chart. The options are in the
[command reference](/reference/tooling/bynk-cli/#bynk-forecast).
