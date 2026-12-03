#!/usr/bin/env bash
# Count what a run's `bynk` shim and MCP wrapper logged. A cross-check on the agent's
# own counts in its friction log, not a replacement for them.
#
#   summarise-log.sh RUN_DIR
set -euo pipefail
log="${1:?usage: summarise-log.sh RUN_DIR}/harness.log"
[ -f "$log" ] || { echo "summarise-log: no $log" >&2; exit 2; }

count() { grep -cE "$1" "$log" || true; }
echo "check cycles (bynk check|build, bynk_check, bynk_get_diagnostics): $(count ' (bynk (check|build)( |$)|mcp tools/call bynk_(check|get_diagnostics) )')"
echo "test runs (bynk test):                                             $(count ' bynk test( |$)')"
echo "book searches (bynk book --search, bynk_search_book):              $(count ' (bynk book .*--search|mcp tools/call bynk_search_book )')"
echo "explain lookups (bynk explain, bynk_explain_diagnostic):           $(count ' (bynk explain |mcp tools/call bynk_explain_diagnostic )')"
echo "other MCP calls (describe, architecture, wire contract, docs):     $(count ' mcp tools/call bynk_(describe_symbol|get_architecture|get_wire_contract|get_documentation) ')"
echo "all bynk invocations:                                              $(count ' bynk ')"
echo "all MCP calls:                                                     $(count ' mcp ')"
