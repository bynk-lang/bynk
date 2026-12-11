---
title: Absence versus failure, and typing None
description: Use Option when a value may be missing, Result when something can go wrong, and keep the reason.
tasks:
  - absence vs failure
  - nullable field
  - none or error
  - error handling
  - null or undefined
  - type none
  - optional field with a default
sidebar:
  order: 7
---

Bynk has no `null` and no `undefined`, and no exceptions to catch. Two types say what TypeScript leaves
to convention:

- **`Option[T]`** is a value that may be *absent*, and absence is a normal answer: a lookup that finds
  nothing. It is `Some(x)` or `None`.
- **`Result[T, E]`** is an operation that may *fail*, and the failure has a reason the caller can use:
  `Ok(x)` or `Err(reason)`.

```bynk
commons shop.lookup

type Item = { sku: String, qty: Int }

type Search = {
	sku: String,
	limit: Option[Int] = None,
}

fn find(items: List[Item], sku: String) -> Option[Item] {
	items.find((i) => i.sku == sku)
}

fn parseQty(text: String) -> Result[Int, String] {
	match Int.parse(text) {
		Some(n) => Ok(n),
		None => Err("not a whole number: \(text)"),
	}
}

fn total(a: String, b: String) -> Result[Int, String] {
	let x = parseQty(a)?
	let y = parseQty(b)?
	Ok(x + y)
}

fn nothing() -> Option[Int] {
	let none: Option[Int] = None
	none
}

fn qtyOrZero(text: String) -> Int {
	parseQty(text).getOrElse(0)
}

fn describe(items: List[Item], sku: String) -> String {
	match find(items, sku) {
		Some(i) => "\(i.sku): \(i.qty)",
		None => "not stocked",
	}
}
```

- **An optional field** (TypeScript's `x?: T`) is an `Option` field. Write `= None` to make it optional
  in a literal: `limit: Option[Int] = None` above. On the wire an absent key already decodes as `None`.
- **A bare `None` needs a type** to give it one: `let none: Option[Int] = None`, or the declared return
  type of a function. There is no `None[Int]`.
- **`?` stops at the first `Err`** and returns it, so `total` fails with the reason `parseQty` gave. It
  works on a `Result`, in a function that returns a `Result`.
- **Don't turn a failure into an absence.** `Err(_) => None` throws the reason away, and the caller can no
  longer tell "nothing there" from "it broke": the compiler warns about it (`bynk.option.error_discarded`).
  Keep the `Result`, or write `.ok()` where dropping the reason is the intent.
