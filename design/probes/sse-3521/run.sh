#!/usr/bin/env bash
# #3521 slice 0 probes. Local only: `wrangler dev --local` (workerd) and a Node origin.
# No Cloudflare account, no login, no deploy. Needs node and npx; wrangler is the repo's pin.
set -euo pipefail
cd "$(dirname "$0")"
WR=$(node -p "require('../../../bynk-tests/tests/wrangler/package.json').devDependencies.wrangler")
node events_parser_edges.mjs
node origin.mjs & ORIGIN=$!
npx --yes "wrangler@$WR" dev --local --port 8799 >/tmp/sse-probe-dev.log 2>&1 & DEV=$!
trap 'kill $ORIGIN $DEV 2>/dev/null || true' EXIT
for _ in $(seq 60); do curl -sf localhost:8799/ >/dev/null && break; sleep 1; done
for p in chunks bytes cancel unread es from; do echo "-- /$p"; curl -s -m 20 "localhost:8799/$p"; echo; done
