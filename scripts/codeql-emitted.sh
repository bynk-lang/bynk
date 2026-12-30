#!/usr/bin/env bash
# CodeQL over the TypeScript the compiler EMITS (#255).
#
# Stages three bodies of emitted code: every `examples/*` project and (with
# SHOWCASE set) every showcase project, compiled for the `workers` target, and
# the Workers of the compiler's positive fixtures, from their checked-in
# `expected/` trees. With the canaries under
# `.github/codeql/bynk-emitted/canaries/` beside them, it builds one
# JavaScript/TypeScript CodeQL database, and runs the default
# `javascript-code-scanning` suite plus the Bynk query pack
# (`.github/codeql/bynk-emitted/`): the stock SSRF and open-redirect queries
# re-run with models of the emitted Workers runtime in scope, and queries for
# Bynk's own rules.
#
# The canaries are deliberately vulnerable. Each must be flagged by the query
# `canaries/expected.tsv` names, at a location inside its own emitted tree; if
# one is not, the models have stopped seeing Bynk's runtime and a clean scan of
# the rest means nothing, so this exits 1. A canary whose fault the compiler
# refuses to write has an `unfix.sed`, applied to its `*compose.ts`.
#
# Out of band only: run nightly by codeql-emitted.yml, never on a PR, the merge
# queue or a release.
#
# Usage: scripts/codeql-emitted.sh [OUT_DIR]
#   OUT_DIR  where to write stage/, db/ and the SARIF (default: a fresh temp dir)
# Env:
#   CODEQL   the codeql CLI (default: codeql on PATH)
#   BYNK     the bynk driver (default: bynk on PATH)
#   SHOWCASE a bynk-lang/showcase checkout to scan too (default: none)
#   THREADS  evaluator threads (default: 0 = one per core)
#
# Outputs, in OUT_DIR:
#   results.sarif           everything, canaries included
#   results-upload.sarif    canary results removed: what gets uploaded, so the
#                           deliberate bugs never become open alerts
#   summary.md              per-canary verdict, and what was scanned. Safe to
#                           publish: it does not say what was found
#   findings.md             per-query counts outside the canaries. NOT for a
#                           public log: a finding may be an unfixed vulnerability
set -euo pipefail

cd "$(dirname "$0")/.."
repo=$PWD
pack_root=.github/codeql/bynk-emitted
canaries=$pack_root/canaries
CODEQL=${CODEQL:-codeql}
BYNK=${BYNK:-bynk}
THREADS=${THREADS:-0}
SHOWCASE=${SHOWCASE:-}
fixtures=bynk-tests/tests/fixtures/positive

out=${1:-$(mktemp -d "${TMPDIR:-/tmp}/codeql-emitted.XXXXXX")}
mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$out/stage
db=$out/db
rm -rf "$stage" "$db"
mkdir -p "$stage/examples" "$stage/canaries" "$stage/showcase" "$stage/fixtures"

compile() { # compile <project dir> <dest>
  "$BYNK" compile "$1" -o "$2" --target workers >/dev/null
}

echo "== compiling (workers target) into $stage"
for ex in examples/*/; do
  ex=${ex%/}
  [ -f "$ex/bynk.toml" ] || continue
  compile "$ex" "$stage/examples/$(basename "$ex")"
done
while IFS=$'\t' read -r name _; do
  case $name in '' | '#'*) continue ;; esac
  compile "$canaries/$name" "$stage/canaries/$name"
  if [ -f "$canaries/$name/unfix.sed" ]; then
    before=$(find "$stage/canaries/$name" -name '*compose.ts' -exec cat {} + | wc -l)
    find "$stage/canaries/$name" -name '*compose.ts' -exec sed -i.bak -f "$canaries/$name/unfix.sed" {} +
    find "$stage/canaries/$name" -name '*.bak' -delete
    after=$(find "$stage/canaries/$name" -name '*compose.ts' -exec cat {} + | wc -l)
    if [ "$after" -ge "$before" ]; then
      echo "codeql-emitted: canary $name: unfix.sed removed nothing; the check it takes out is not where it was" >&2
      exit 1
    fi
  fi
done <"$canaries/expected.tsv"

# Showcase is pinned to a released Bynk, so this compiler may refuse a project
# (its own canary is where that is reported), and one builds only as a bundle.
skipped=()
if [ -n "$SHOWCASE" ]; then
  for project in "$SHOWCASE"/*/; do
    project=${project%/}
    [ -f "$project/bynk.toml" ] || continue
    name=$(basename "$project")
    if ! compile "$project" "$stage/showcase/$name" 2>/dev/null; then
      rm -rf "${stage:?}/showcase/$name"
      if ! "$BYNK" compile "$project" -o "$stage/showcase/$name" >/dev/null 2>&1; then
        rm -rf "${stage:?}/showcase/$name"
        skipped+=("$name")
      fi
    fi
  done
  if [ -z "$(ls -A "$stage/showcase")" ]; then
    echo "codeql-emitted: no showcase project under $SHOWCASE compiled" >&2
    exit 1
  fi
fi

# The fixtures' `expected/` trees are the compiler's output (CI holds them to
# it), without the runtime modules, so rules about the shape of a Worker see
# them and flows through the runtime do not. Compiling them instead would add a
# copy of the runtime for each. Generated tests are left out: they have holes
# (`<<bynk-shared: …>>`) that don't parse.
for workers in "$fixtures"/*/expected/workers; do
  [ -d "$workers" ] || continue
  name=$(basename "$(dirname "$(dirname "$workers")")")
  mkdir -p "$stage/fixtures/$name"
  cp -R "$workers" "$stage/fixtures/$name/workers"
done
# Source maps and debug sidecars are noise to the extractor.
find "$stage" \( -name '*.map' -o -name '*.bynkdbg.json' \) -delete

echo "== building the database"
"$CODEQL" database create "$db" --language=javascript-typescript \
  --source-root="$stage" --build-mode=none --threads="$THREADS" --overwrite >/dev/null

echo "== analysing"
"$CODEQL" database analyze "$db" \
  codeql/javascript-queries:codeql-suites/javascript-code-scanning.qls \
  "$repo/$pack_root/queries" \
  --format=sarif-latest --sarif-category=emitted-ts \
  --output="$out/results.sarif" --threads="$THREADS" >/dev/null

# Uploaded copy: drop results located in the canaries' trees.
jq '.runs |= map(.results |= map(select(
      (.locations[0].physicalLocation.artifactLocation.uri // "") | startswith("canaries/") | not)))' \
  "$out/results.sarif" >"$out/results-upload.sarif"

# Verdict. Not `{ … } | tee`: a pipeline runs the block in a subshell, which
# would swallow `fail=1`.
fail=0
{
  echo "## Canaries"
  echo
  echo "| canary | expected query | flagged |"
  echo "|---|---|---|"
  while IFS=$'\t' read -r name rule; do
    case $name in '' | '#'*) continue ;; esac
    hits=$(jq --arg r "$rule" --arg p "canaries/$name/" '[.runs[].results[]
        | select(.ruleId == $r)
        | select(.locations[0].physicalLocation.artifactLocation.uri | startswith($p))] | length' \
      "$out/results.sarif")
    if [ "$hits" -gt 0 ]; then
      echo "| \`$name\` | \`$rule\` | yes ($hits) |"
    else
      echo "| \`$name\` | \`$rule\` | **NO** |"
      fail=1
    fi
  done <"$canaries/expected.tsv"
  echo
  echo "## Scanned"
  echo
  for corpus in examples showcase fixtures; do
    echo "- \`$corpus\`: $(find "$stage/$corpus" -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ') projects"
  done
  if [ "${#skipped[@]}" -gt 0 ]; then
    echo "- not compiled, so not scanned: ${skipped[*]}"
  fi
} >"$out/summary.md"
cat "$out/summary.md"

{
  echo "## Findings (canaries excluded)"
  echo
  if [ "$(jq '[.runs[].results[]] | length' "$out/results-upload.sarif")" -eq 0 ]; then
    echo "None."
  else
    echo "| corpus | query | count |"
    echo "|---|---|---|"
    jq -r '[.runs[].results[]
        | {q: .ruleId, c: (.locations[0].physicalLocation.artifactLocation.uri | split("/")[0])}]
        | group_by([.c, .q]) | .[] | "| `\(.[0].c)` | `\(.[0].q)` | \(length) |"' \
      "$out/results-upload.sarif"
  fi
} >"$out/findings.md"
if [ -n "${GITHUB_ACTIONS:-}" ]; then
  echo "Findings, if any, are in the repository's code-scanning alerts (category emitted-ts)."
else
  cat "$out/findings.md"
fi

if [ "$fail" -ne 0 ]; then
  echo "codeql-emitted: a canary was not flagged; the models no longer see Bynk's runtime (see $out/summary.md)" >&2
  exit 1
fi
echo "codeql-emitted: every canary flagged. Output in $out"
