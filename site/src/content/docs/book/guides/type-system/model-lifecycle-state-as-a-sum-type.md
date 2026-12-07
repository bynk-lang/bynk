---
title: "Model lifecycle state as a sum type, not an Option"
---
**Goal:** keep an agent's "not set yet" state honest, so that the pieces of a
lifecycle cannot disagree, and keep `Option` for things that really are
optional.

`Option[T]` means *legitimately absent*. It is easy to let it stand in for
something else: a `store` field that starts as `None` and is filled in as the
agent moves through its life. That works, but each field says only "present or
not", and nothing ties the fields together.

## The `Option` version

```bynk
context shop

type Cart = {
	items: List[String],
}

agent OrderWithOptions {
	key id: String

	store paymentRef: Cell[Option[String]] = None
	store cart: Cell[Option[Cart]] = None

	on call isPaid() -> Effect[Bool] {
		let p = paymentRef
		p.isSome()
	}
}
```

Which combinations are legal? A paid order has a cart, but nothing in the types
says so: `paymentRef` can be `Some` while `cart` is still `None`. You end up
writing an `invariant` to say what the shape should have said.

## The sum type version

Name the states, and give each one exactly the data it has:

```bynk
context shop

type Cart = {
	items: List[String],
}

type Lifecycle =
	| Draft
	| Paid(cart: Cart, paymentRef: String)
	| Cancelled

agent Order {
	key id: String

	store state: Cell[Lifecycle] = Draft

	on call pay(cart: Cart, paymentRef: String) -> Effect[()] {
		state := Paid(cart, paymentRef)
	}

	on call isPaid() -> Effect[Bool] {
		match state {
			Paid(_, _) => true,
			_ => false,
		}
	}
}
```

A paid order carries its cart and its payment reference, and a draft carries
neither, so the combination that the `Option` version had to forbid cannot be
written. Every `match` on `state` must say what happens in each state, which an
`isSome()` check never asked of you.

## When `Option` is the right answer

Use `Option` when the thing is *optional*, not *unfinished*: a customer's
middle name, a delivery note, an optional header. If every value of the field
means the same kind of record, with one extra fact that may be missing, an
`Option` says that exactly.

Reach for a sum type when:

- two or more fields are `Some` and `None` together, or one implies another;
- the field's `None` means "it has not happened yet" and a later step fills it in;
- you find yourself writing `isSome()` checks, or an `invariant`, to keep the
  fields consistent.

## Do not use `None` for a failure

`None` also does not mean "it went wrong". A `match` arm like `Err(_) => None`
turns a failure into an absence, and the caller can no longer tell a missing
value from a corrupt one. If you want the value and do not care why it failed,
say so with `.ok()`; if the failure matters, keep the `Result`:

```bynk
fn parse(raw: String) -> Result[Int, String] {
	Int.parse(raw).okOr("not a number")
}

fn lenient(raw: String) -> Option[Int] {
	parse(raw).ok()
}
```

## Coming from TypeScript

`x?: T`, `T | null` and `T | undefined` all map to `Option[T]` only when the
value is *optional*. A field that is `null` until something happens is a state,
and wants a sum type of the states, as above. A function that returns `null` on
failure wants a `Result`.

**See also:** [Work with `Result` and optional values](/book/guides/type-system/result-and-optionals/),
[Define sum, record, and opaque types](/book/guides/type-system/define-types/),
[Pattern-match with `match`](/book/guides/type-system/match/).
