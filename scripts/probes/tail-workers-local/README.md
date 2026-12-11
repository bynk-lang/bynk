# Tail Workers, local probe (#3517 slice 0)

Reproduces the local half of the slice 0 probe: does a producer's `[[tail_consumers]]` deliver events
to a second local Worker under `wrangler dev`, and what does a `TailItem` look like. No account is
used and nothing is deployed.

```sh
scripts/probes/tail-workers-local/run.sh            # wrangler@4
scripts/probes/tail-workers-local/run.sh wrangler@4.171.0
```

`producer/` is a Worker with `tail_consumers = probe-tail` that logs, warns, errors, throws, rejects a
`waitUntil`, and has a `scheduled` handler. `tail/` is the consumer: it prints each batch it receives.
`run.sh` starts them as two separate `wrangler dev` processes (the topology `bynk dev` uses,
ADR 0192), drives the producer, and `summarise.mjs` prints the shape of each event. The findings are
in the ADR `tail-workers-from-tail-and-tail-consumers`.
