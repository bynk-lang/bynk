---
level: minor
surface: foundations, stable-core
changelog: `+`, `-` and `*` on `Int`, `Duration` and `Instant` [fault](/reference/operators/#int-overflow) when the result is past ±(2^53 − 1), and so does a `sum` whose total is, where the result was rounded to a wrong number; `bynk check --int-overflow` lists the multiplications that can get there, and a generated test sets an overflowing draw aside
breaking: `+`, `-` and `*` on `Int`, `Duration` and `Instant`, and `sum`, now fault with `Int overflow: … is past the safe Int range` when the result is past ±(2^53 − 1), where they silently gave a rounded number. No diagnostic reports this, because it depends on the values: run `bynk check --int-overflow` once after upgrading, which lists every multiplication whose operands' types allow it, your dependencies' included. For each entry that real data could reach, give an operand a bounded type (`Int where InRange(0, 1000)`), take `.mod(m)` after each step of a hash, or use `Decimal` for a number that is really that large. Sums are not listed, so check by eye any total of very many very large values. Most programs need no change. `bynk test` sets aside a generated input that overflows and says so on the test's line, so a contract that holds needs no edit
---

## ADR: int-arithmetic-faults-on-overflow
title: `Int` `+`, `-` and `*` fault past 2^53
summary: The three operators, on `Int`, `Duration` and `Instant`, and `sum` fault rather than round; supersedes decision 9 of ADR 0425

**Context.** ADR 0425 made `Int` the JS safe integers and enforced that at every entry and exit, but
decision 9 left `+`, `-` and `*` to host arithmetic. Past 2^53 they round: with `m` the largest
`Int`, `m + 1 == m + 2`. A rounded product can also come back into range (`a * b / b` is not `a` for
`a = -471157297`, `b = 19136945`), and then no boundary catches it. Every other `Int` operation
already faults. 1.0 fixes documented run-time behaviour, so a fault added later would be a 2.0
change.

The cost, measured on one machine against 7f046b98: a loop that does nothing but add and multiply
goes from 12 ms to 55 ms for ten million items, about 4 ns an item; `sum` from 74 ms to 89 ms; the
median request of the `orders` example from 4.46 ms to 4.53 ms, less than the spread between runs;
and a minified, gzipped Worker grows by about 100 bytes.

**Decision.**
1. `+`, `-` and `*` on `Int` call `__bynkIntAdd`, `__bynkIntSub` and `__bynkIntMul`, which fault when
   the result is not a safe integer. Two safe operands never round to a safe result, so checking the
   result is enough. This supersedes decision 9 of ADR 0425.
2. `Duration` and `Instant` use the same helpers. They are whole milliseconds in the same domain.
   `Float` keeps host arithmetic, and `Decimal` was already exact.
3. `sum` over `Int` or `Duration`, and `average` over `Duration`, check the running total, as the
   fold they stand for does. `average` over `Int` is a `Float`, so its total is host arithmetic.
4. A generated test sets aside a draw that overflows, takes another, and says so. An unrefined `Int`
   is drawn at ±(2^53 − 1), so otherwise `ensures result > n` on `n + 1` would fail, and nearly every
   contract over a plain `Int` with it. A contract speaks of the value a function returns, and a
   fault returns none. A test whose every draw overflows fails. In a `case`, an overflow fails.
   The runner recognises the fault by its error's name, `BynkIntOverflow`, which `pow` and `shl`
   share.
5. `bynk check --int-overflow` lists the products that literals, constants, refinements, `length()`
   and `mod` do not keep in range. It is a listing and not a warning because whether a product
   overflows usually depends on data the compiler does not see, so a warning would fire on correct
   programs for ever. Sums and differences are left out: one leaves the range only when an operand is
   already within a factor of two of the limit.
6. There is no unchecked form. A hash that relied on rounding was already wrong, `mod` at each step
   is exact, and an opt-out can be added later without breaking anything.

**Consequences.** No `Int`, `Duration` or `Instant` in a running program is a rounded value. Emitted
arithmetic reads as calls rather than operators, so the generated TypeScript is a little less
familiar. A program that carried a rounded value now faults where it was made. An adapter can still
return a number that is not a safe integer, and the first operation on it faults.
