# SSE probes (#3521, slice 0)

Local, reproducible probes behind the findings in the SSE ADR
(`design/pending/sse-client-slice0.md`). Nothing here is built, shipped or run in CI.

- `events_parser_edges.mjs`: runs the generated client's `__events` (read from `http_client.ts`) on the
  HTML event-stream edge cases.
- `origin.mjs`: a Node SSE origin that coalesces several events in one write, splits one event across
  two writes, and counts sockets that closed before the stream ended.
- `worker.mjs` + `wrangler.toml`: a Worker run with `wrangler dev --local` (workerd) that reads the
  origin with `fetch` and with `EventSource`.
- `run.sh`: runs all of it. No Cloudflare account, no `wrangler login`, no deploy.
