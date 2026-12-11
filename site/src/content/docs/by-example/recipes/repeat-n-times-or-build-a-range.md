---
title: Repeat N times, or build a range of integers
description: Make a list of N items, or run something N times, with List.range.
tasks:
  - repeat n times
  - loop n times
  - range of numbers
  - for loop with a counter
  - list of n items
  - generate n rows
sidebar:
  order: 1
---

There is no `for (let i = 0; i < n; i++)`, and no `mapIndexed`. `List.range(start, end)` is the list of
integers from `start` up to, but **not including**, `end`, and you work on it with the list methods.
`List.range(0, 3)` is `[0, 1, 2]`, and `List.range(1, n + 1)` runs `1` to `n`.

Build N values with `map`. Use `(i) => …` when each item depends on its position and `(_) => …` when it
does not.

```bynk
commons shop.seeds

type Row = { id: Int, label: String }

fn rows(n: Int) -> List[Row] {
	List.range(0, n).map((i) => Row { id: i, label: "row \(i)" })
}

fn squares(n: Int) -> List[Int] {
	List.range(1, n + 1).map((i) => i * i)
}

fn blanks(n: Int) -> List[String] {
	List.range(0, n).map((_) => "-")
}
```

Run an effect N times with `forEach`, which runs the closure once per item, in order, waiting for each.

```bynk
context shop.polls

consumes bynk { Logger }

service polls from cron {
	on schedule("*/5 * * * *") (at: Instant) -> Effect[Result[(), String]] given Logger {
		do List.range(0, 3).forEach((i) => Logger.info("attempt \(i + 1) of 3"))
		Ok(())
	}
}
```

- The end is exclusive and there is no step. For every second number, `map` over a range and scale it
  (`List.range(0, n).map((i) => i * 2)`).
- `start >= end` gives `[]`, not an error.
- A range of more than a million elements is a runtime fault with a message, so a wrong `n` does not
  exhaust memory.
- The elements are `Int`. To get a refined or other type, build it in the `map`.
