#!/usr/bin/env bash
# Reproduce the #3518 slice-0 local probes. Needs node >= 20 and `npm i wrangler@4.171.0` in this dir.
# Runs entirely on loopback under `wrangler dev` (local workerd). No account, login or deploy.
set -u; cd "$(dirname "$0")"
[ -f cert.pem ] || openssl req -x509 -newkey rsa:2048 -nodes -keyout key.pem -out cert.pem -days 30 -subj /CN=localhost 2>/dev/null
[ -d node_modules ] || npm i --no-save --no-package-lock wrangler@4.171.0 >/dev/null
node servers.mjs & SRV=$!
npx wrangler dev --local --port 8799 >wrangler.log 2>&1 & W=$!
trap 'kill $SRV $W 2>/dev/null' EXIT
for i in $(seq 60); do curl -s -m 20 localhost:8799/ >/dev/null && break; sleep 1; done
for p in $(curl -s -m 20 localhost:8799/); do echo "=== $p"; curl -s -m 20 localhost:8799/$p; echo; done
