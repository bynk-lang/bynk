# Tail Workers, local probe (#3517 slice 0)

Reproduces the local half of the slice 0 probe and checks it: does a producer's `[[tail_consumers]]`
deliver events to a second local Worker under `wrangler dev`, and what does a `TailItem` look like. No
account is used and nothing is deployed. Needs node, npx, curl and `setsid` (util-linux: Linux only) and
network access to the npm registry.

```sh
scripts/probes/tail-workers-local/run.sh                      # --mode separate, wrangler@4
scripts/probes/tail-workers-local/run.sh --mode single
scripts/probes/tail-workers-local/run.sh --mode self wrangler@4.171.0
```

| Mode | Setup | Facts checked |
|---|---|---|
| `separate` | consumer and producer as two `wrangler dev` processes (the `bynk dev` topology, ADR 0192) | delivery; `TailItem` keys; `scriptName` null; `REDACTED` headers; the query kept; a throw reads as `ok` with a `500`; exceptions carry a `stack`; the cron event shape |
| `single` | one `wrangler dev -c producer -c tail` process | delivery; the first log message prefixed `[probe-producer]` |
| `self` | the consumer, in its own process, names itself (`tail/wrangler.self.toml`) | each delivery is itself traced as an `{ rpcMethod }` item, with no request, and the count stays bounded |

`run.sh` exits non-zero when the consumer never connects or a fact no longer holds, so it is the
regression check for these facts when wrangler is updated. `producer/` logs, warns, errors, throws,
rejects a `waitUntil` and has a `scheduled` handler; `tail/` prints each batch it receives;
`summarise.mjs` prints each item's shape and checks the facts. The findings are in the ADR
`tail-workers-from-tail-and-tail-consumers`.
