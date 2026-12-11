#!/usr/bin/env bash
# #3517 slice 0: does a producer's `[[tail_consumers]]` deliver events to a second local Worker under
# `wrangler dev`, and what does a TailItem look like? No account, no deploy: both Workers run locally.
#
# It starts the consumer and the producer as two separate `wrangler dev` processes (the topology
# `bynk dev` uses, ADR 0192), drives the producer, and prints a summary of every event the consumer got.
#
# Usage: scripts/probes/tail-workers-local/run.sh [WRANGLER_SPEC]    (default: wrangler@4)
# Needs node, npx and network access to the npm registry. Leaves nothing running.
set -euo pipefail

spec="${1:-wrangler@4}"
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
pids=()
cleanup() {
	# Stop only what this script started: each Worker runs in its own session, so killing the group
	# takes npx, wrangler and the workerd it spawned, and nothing else.
	for p in "${pids[@]:-}"; do
		kill -TERM -- "-$p" 2>/dev/null || true
	done
	rm -rf "$work"
}
trap cleanup EXIT

echo "wrangler: $(npx -y "$spec" --version 2>/dev/null | tail -1)"

(cd "$here/tail" && exec setsid npx -y "$spec" dev -c wrangler.toml --port 8792 --inspector-port 9332 --persist-to "$work/tail-state" >"$work/tail.log" 2>&1) &
pids+=($!)
(cd "$here/producer" && exec setsid npx -y "$spec" dev -c wrangler.toml --port 8791 --inspector-port 9331 --persist-to "$work/producer-state" --test-scheduled >"$work/producer.log" 2>&1) &
pids+=($!)

# Wait for the producer to report the consumer as connected.
for _ in $(seq 1 60); do
	grep -q "probe-tail \[connected\]" "$work/producer.log" && break
	sleep 1
done
grep "probe-tail \[" "$work/producer.log" | tail -1 || true

# Drive the producer: a normal request with credentials and a query, a thrown error, a rejected
# waitUntil, a handled error, a non-200 status, and a cron tick.
curl -s -o /dev/null -H "authorization: Bearer SECRET123" -H "cookie: sid=abc" "http://localhost:8791/hello?token=xyz"
curl -s -o /dev/null "http://localhost:8791/throw" || true
curl -s -o /dev/null "http://localhost:8791/reject"
curl -s -o /dev/null "http://localhost:8791/catch"
curl -s -o /dev/null "http://localhost:8791/teapot"
curl -s -o /dev/null -X POST "http://localhost:8791/cdn-cgi/local/explorer/api/local/scheduled?worker=probe-producer" \
	-H 'content-type: application/json' -d '{"cron":"* * * * *"}' || true
sleep 5

grep -h "TAIL_EVENT " "$work/tail.log" >"$work/events.txt" || true
node "$here/summarise.mjs" "$work/events.txt"
