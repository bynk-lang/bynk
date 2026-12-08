---
level: patch
changelog: A contract failure's message prints a `Decimal` as its literal (`1.20d`, `-0.005d`) and a `Bytes` as `Bytes.fromHex("00ff07")`, as a failed `expect` already does, instead of `{"coefficient":120,"scale":2}` and `0,255,7`; the `actual` in `bynk test --format json` is unchanged for them
---
