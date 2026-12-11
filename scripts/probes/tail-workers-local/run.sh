#!/usr/bin/env bash
# #3517 slice 0: does a producer's `[[tail_consumers]]` deliver events to a second local Worker under
# `wrangler dev`, and what does a TailItem look like? No account, no deploy: both Workers run locally.
#
# Modes (each one checks the facts the ADR `tail-workers-from-tail-and-tail-consumers` records for it,
# and exits non-zero when one no longer holds, so it is the regression check when wrangler is updated):
#   separate  (default) the consumer and the producer as two `wrangler dev` processes, the topology
#             `bynk dev` uses (ADR 0192): delivery, TailItem shape, redaction, outcomes, cron.
#   single    both Workers in ONE process, `wrangler dev -c producer -c tail`: delivery works, and the
#             first log message of an invocation carries a `[probe-producer]` prefix.
#   self      the consumer (a separate process) names itself as its own tail consumer: what a self-tailing
#             Worker does locally.
#
# Usage: scripts/probes/tail-workers-local/run.sh [--mode separate|single|self] [WRANGLER_SPEC]
#        (WRANGLER_SPEC defaults to wrangler@4)
# Needs node, npx, curl and setsid (util-linux, so Linux: macOS has no setsid by default) and network
# access to the npm registry. Leaves nothing running.
set -euo pipefail

mode=separate
if [ "${1:-}" = "--mode" ]; then
	mode="${2:?--mode needs separate, single or self}"
	shift 2
fi
case "$mode" in separate | single | self) ;; *)
	echo "unknown mode: $mode" >&2
	exit 2
	;;
esac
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
	rm -rf "$here"/producer/.wrangler "$here"/tail/.wrangler "$work"
}
trap cleanup EXIT

echo "wrangler: $(npx -y "$spec" --version 2>/dev/null | tail -1)  mode: $mode"

start() { # start <dir> <config> <port> <inspector-port> <log> [extra wrangler args...]
	local dir="$1" config="$2" port="$3" inspector="$4" log="$5"
	shift 5
	(cd "$dir" && exec setsid npx -y "$spec" dev $config --port "$port" --inspector-port "$inspector" \
		--persist-to "$work/state-$port" "$@" >"$log" 2>&1) &
	pids+=($!)
}

producer_log="$work/producer.log"
case "$mode" in
separate | self)
	consumer_config="-c wrangler.toml"
	[ "$mode" = self ] && consumer_config="-c wrangler.self.toml"
	start "$here/tail" "$consumer_config" 8792 9332 "$work/tail.log"
	start "$here/producer" "-c wrangler.toml" 8791 9331 "$producer_log" --test-scheduled
	events_log="$work/tail.log"
	;;
single)
	# Both configs in one process; `--test-scheduled` enables the producer's /__scheduled route.
	start "$here" "-c producer/wrangler.toml -c tail/wrangler.toml" 8791 9331 "$producer_log" --test-scheduled
	events_log="$producer_log"
	;;
esac

# Wait for the producer to report the consumer as connected (the dev registry link).
connected=
for _ in $(seq 1 60); do
	if grep -q "probe-tail \[connected\]" "$producer_log" || { [ "$mode" = single ] && grep -q "Ready on" "$producer_log"; }; then
		connected=1
		break
	fi
	sleep 1
done
grep "probe-tail \[" "$producer_log" | tail -1 || true
if [ -z "$connected" ]; then
	echo "probe-tail never connected; producer log follows" >&2
	cat "$producer_log" >&2
	exit 1
fi
sleep 2

# Drive the producer: a normal request with credentials and a query, a thrown error (a 500), a rejected
# waitUntil, a handled error, a non-200 status, and a cron tick.
curl -fsS -o /dev/null -H "authorization: Bearer SECRET123" -H "cookie: sid=abc" "http://localhost:8791/hello?token=xyz"
curl -sS -o /dev/null "http://localhost:8791/throw" # a 500 is the point
curl -fsS -o /dev/null "http://localhost:8791/reject"
curl -fsS -o /dev/null "http://localhost:8791/catch"
curl -sS -o /dev/null "http://localhost:8791/teapot" # a 418 is the point
# The cron tick goes through the local explorer's scheduled route, not `--test-scheduled`'s `/__scheduled`:
# that route is itself an HTTP request, so the tail event it produces is a fetch event for `/__scheduled`
# and not a `scheduled` one. `curl -f` makes a moved route fail the probe instead of dropping the finding.
curl -fsS -o /dev/null -X POST "http://localhost:8791/cdn-cgi/local/explorer/api/local/scheduled?worker=probe-producer" \
	-H 'content-type: application/json' -d '{"cron":"* * * * *"}'
sleep 8

grep -h "TAIL_EVENT " "$events_log" >"$work/events.txt" || true
node "$here/summarise.mjs" "$work/events.txt" "$mode"
