#!/usr/bin/env bash
# Prepare one benchmark run: a scratch directory holding the task's start project, a
# `bynk` shim that logs every invocation, and the MCP wrapper.
#
#   setup-run.sh TASK RUN_DIR BYNK_BINARY
#
# RUN_DIR must not exist, and should sit outside any checkout (for example under
# /tmp). The agent works in RUN_DIR/work, with RUN_DIR/bin first on its PATH. Prints
# what to give the agent. After the run, `summarise-log.sh RUN_DIR` counts
# what the shim and wrapper saw.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
task="${1:?usage: setup-run.sh TASK RUN_DIR BYNK_BINARY}"
run="${2:?usage: setup-run.sh TASK RUN_DIR BYNK_BINARY}"
real="${3:?usage: setup-run.sh TASK RUN_DIR BYNK_BINARY}"
start="$here/../tasks/$task/start"

[ -d "$start" ] || { echo "setup-run: no task '$task' (looked in $start)" >&2; exit 2; }
[ -x "$real" ] || { echo "setup-run: $real is not an executable" >&2; exit 2; }
[ ! -e "$run" ] || { echo "setup-run: $run already exists" >&2; exit 2; }

# `bynk test` compiles to TypeScript and runs it under Node, so without Node and a TypeScript
# toolchain (`tsc`, or `tsx`) it cannot run at all: every agent would stop at a green `check` with
# its tests never run. Refuse before building anything, so no run directory is left half-made.
command -v node >/dev/null 2>&1 \
  || { echo "setup-run: node is not on PATH; \`bynk test\` needs Node 20+ (see harness/README.md)" >&2; exit 2; }
node_major="$(node --version | sed -E 's/^v([0-9]+).*/\1/')"
[ "${node_major:-0}" -ge 20 ] 2>/dev/null \
  || { echo "setup-run: node $(node --version) is too old; \`bynk test\` needs Node 20+ (see harness/README.md)" >&2; exit 2; }
if ! command -v tsc >/dev/null 2>&1 && ! command -v tsx >/dev/null 2>&1; then
  echo "setup-run: neither tsc nor tsx is on PATH; \`bynk test\` needs a TypeScript toolchain (see harness/README.md)" >&2
  exit 2
fi

real="$(cd "$(dirname "$real")" && pwd)/$(basename "$real")"
mkdir -p "$run/work" "$run/bin"
run="$(cd "$run" && pwd)"
cp -R "$start/." "$run/work/"
rm -f "$run/work/.gitkeep"
cp "$here/bin/bynk-mcp" "$run/bin/bynk-mcp"
: > "$run/harness.log"

cat > "$run/bin/bynk" <<SHIM
#!/usr/bin/env bash
printf '%s bynk %s\n' "\$(date -u +%Y-%m-%dT%H:%M:%SZ)" "\$*" >> "$run/harness.log"
exec "$real" "\$@"
SHIM
chmod +x "$run/bin/bynk"

cat > "$run/env.sh" <<ENV
export PATH="$run/bin:\$PATH"
export BYNK_REAL="$real"
export BYNK_HARNESS_LOG="$run/harness.log"
cd "$run/work"
ENV

cp "$here/brief.md" "$run/brief.md"
cp "$here/friction-log-template.md" "$run/friction-log.md"
cp "$here/../tasks/$task/prompt.md" "$run/prompt.md"

cat <<OUT
Run directory:  $run
Working dir:    $run/work
PATH prefix:    $run/bin
Environment:    . $run/env.sh   (puts the shim on PATH, sets the log, enters work/)
Give the agent: $run/brief.md, $run/prompt.md and $run/friction-log.md
OUT
