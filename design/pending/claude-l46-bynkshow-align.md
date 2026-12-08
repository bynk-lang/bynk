---
level: patch
changelog: A failed `expect` or a property counterexample in `bynk test` prints a `Result` as `Ok(x)` / `Err(x)`, a variant without a payload as its bare name (`Declined`), and a variant with one in Bynk syntax with named fields (`Circle(radius: 5)`), the same format a contract failure's message uses, instead of the value's JSON, and `bynk test --format json`'s `actual` changes the same way (tools that parse it will notice). A contract failure's message tells a `Result` from a record with a stray `tag` field more strictly
---
