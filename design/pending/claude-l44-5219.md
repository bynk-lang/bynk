---
level: minor
changelog: `bynk test` keeps each case's Worker logs with the case, so they no longer land between result lines. A passing case prints none, a failing case prints them under its failure, and the new `--logs` flag prints every case's. The JSON document and the ndjson stream carry each case's `logs`, and lines no case can claim are printed at the end of the suite
---
