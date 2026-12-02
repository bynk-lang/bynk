#!/usr/bin/env sh
# Seed the fuzz corpora from the fixture corpus (#516): every `.bynk` source
# in the test fixtures, the examples, and the compiled doc surfaces. Real
# programs let the fuzzer start from deep in the grammar instead of
# rediscovering `commons` one byte at a time.
set -eu
cd "$(dirname "$0")"

for target in parse compile; do
  mkdir -p "corpus/$target"
done

i=0
find ../bynk-tests/tests/fixtures ../examples -name '*.bynk' -type f | while read -r f; do
  i=$((i + 1))
  for target in parse compile; do
    cp "$f" "corpus/$target/seed-$i.bynk"
  done
done

# #3927: the template target starts from the template files in the fixtures.
mkdir -p corpus/template
j=0
find ../bynk-tests/tests/fixtures -path '*/embeds/*.html' -type f | while read -r f; do
  j=$((j + 1))
  cp "$f" "corpus/template/seed-$j.html"
done

# #4809: reproducers of past template-target crashes, kept in tree (the corpus directory is not).
for f in seeds/template/*; do
  [ -f "$f" ] && cp "$f" "corpus/template/repro-$(basename "$f")"
done

echo "seeded: $(ls corpus/parse | wc -l) inputs per target, $(ls corpus/template | wc -l) templates"
