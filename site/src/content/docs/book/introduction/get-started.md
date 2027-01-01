---
title: Get started
---
On this page you build a small service that collects product reviews, and run it on your own
machine. Each step adds one idea that is particular to Bynk, and ends with something you can see
working. It takes about 15 minutes, and you don't need a Cloudflare account.

You need `bynk` ([one command installs it](/book/introduction/install/)) and Node 22 or newer. Make
a project and start it:

```sh
bynk new reviews
cd reviews
rm tests/reviews.test.bynk
bynk dev
```

The test you removed checks a greeting that you are about to replace. `bynk dev` serves the project on `http://localhost:8787` and rebuilds it whenever you save. Leave
it running, and use a second terminal in the same directory for the other commands.

> [!NOTE]
> The commands are written for a macOS or Linux shell. On Windows, run them in
> [WSL](https://learn.microsoft.com/windows/wsl/install), with `bynk` installed there too. `curl --json`
> needs curl 7.82 or newer: with an older one, write `-H 'Content-Type: application/json' -d` in place
> of `--json`.

## 1. Put the rules in the types

Replace everything in `src/reviews.bynk` with this:

```bynk
context reviews

type Rating = Int where InRange(1, 5)

type Review = {
	message: String,
	rating: Rating,
}

service api from http {
	on POST("/reviews") (body: Review) -> Effect[HttpResult[Review]] by Visitor {
		Created(body)
	}
}
```

Save it and send a review:

```sh
curl http://localhost:8787/reviews --json '{"message": "Lovely", "rating": 5}'
```

The answer is the review you sent. Now try a rating of 9. The answer is a `400`, which says what was
wrong and where (laid out here to be easier to read):

```json
{
  "kind": "RefinementViolation",
  "path": "$.rating",
  "violation": {
    "field": "Rating",
    "message": "must be in range [1, 5]",
    "rule": {
      "kind": "InRange",
      "lo": { "kind": "IntBound", "value": 1 },
      "hi": { "kind": "IntBound", "value": 5 }
    }
  }
}
```

You didn't write that check. `Rating` is a **refined type**: an `Int` with a rule attached. Bynk
applies the rule where data comes in, so a `Rating` anywhere in your program is already known to be
from 1 to 5, and nothing after that point has to check it again.

`HttpResult` is the other type to notice. It is an HTTP answer as a value: `Created` is a `201`,
`Ok` a `200` and `NotFound` a `404`.

More: [the thinking behind the type system](/book/concepts/type-system/philosophy/).

## 2. Say who may call

Every HTTP handler says who it answers, with `by`. That is its **actor**. `Visitor` is built in, and
means anyone, with no sign-in. There is no default, so a route can't be public because somebody
forgot to protect it.

To see the difference, let only the shop's owner post. Add these two declarations above the service,
and change `by Visitor` to `by Owner`:

```bynk,fragment
type OwnerId = String where NonEmpty

actor Owner { auth = Bearer(secret = "REVIEWS_KEY"), identity = OwnerId }
```

`Owner` is a caller with a token signed with the secret `REVIEWS_KEY`. Stop `bynk dev` with Ctrl-C,
and start it again with a secret to use locally:

```sh
bynk dev -- --var REVIEWS_KEY:dev-secret
```

Send the first review again, adding `-i` to see the status. It is now `401 Unauthorized`, and your
handler never ran. `bynk token` makes a token that the route accepts:

```sh
TOKEN=$(REVIEWS_KEY=dev-secret bynk token Owner --sub sam)
curl http://localhost:8787/reviews -H "Authorization: Bearer $TOKEN" \
  --json '{"message": "Lovely", "rating": 5}'
```

Anyone may review a product, so the next step goes back to `Visitor`.

More: [public and signed-in routes](/book/guides/actors/public-and-authenticated/).

## 3. Keep state in an agent

So far nothing is stored. In Bynk, what holds state is an **agent**. It has nothing to do with AI:
it is a small object with its own storage, and there is one for each key. On Cloudflare, each is a
Durable Object.

Replace the file with this version, which has one agent per product:

```bynk
context reviews

consumes bynk { Clock }

type Rating = Int where InRange(1, 5)

type Review = {
	message: String,
	rating: Rating,
}

type Product = String where NonEmpty && MaxLength(40)

type Summary = {
	average: Option[Float],
	reviews: List[Review],
}

agent Reviews {
	key product: Product

	store entries: Log[Review]

	on call add(review: Review) -> Effect[()] given Clock {
		let _ <- entries.append(review)
	}

	on call summary() -> Effect[Summary] {
		let average <- entries.average((entry) => entry.rating)
		let reviews <- entries.collect()
		Summary {
			average: average,
			reviews: reviews,
		}
	}
}

service api from http {
	json {
		options: plain,
	}

	on POST("/reviews/:product") (product: Product, body: Review)
		-> Effect[HttpResult[Review]]
		by Visitor
	{
		let _ <- Reviews(product).add(body)
		Created(body)
	}

	on GET("/reviews/:product") (product: Product) -> Effect[HttpResult[Summary]] by Visitor {
		let summary <- Reviews(product).summary()
		Ok(summary)
	}
}
```

Review two products, then read one back:

```sh
curl http://localhost:8787/reviews/teapot --json '{"message": "Lovely", "rating": 5}'
curl http://localhost:8787/reviews/teapot --json '{"message": "Drips", "rating": 2}'
curl http://localhost:8787/reviews/lamp --json '{"message": "Bright", "rating": 4}'
curl http://localhost:8787/reviews/teapot
```

```json
{
  "average": 3.5,
  "reviews": [
    { "message": "Lovely", "rating": 5 },
    { "message": "Drips", "rating": 2 }
  ]
}
```

The lamp's review isn't there, because `Reviews("lamp")` is a different agent with its own storage.
Stop `bynk dev`, start it again, and the reviews are still there.

Three details in that file are worth knowing:

- **`store entries: Log[Review]`** is a list that you add to, and that is saved for you. There are
  other kinds: a `Cell` holds one value, and a `Map` looks values up by key.
- **`average: Option[Float]`** is there because a product with no reviews has no average. Bynk has
  no `null`: a value that may be missing is an `Option`, either `Some(3.5)` or `None`.
- **`options: plain`** sends that `Option` as `3.5` or `null`. Without it, the client gets
  `{"kind":"Some","value":3.5}`, which suits a client written in Bynk but is rarely what you want
  for anyone else.

More: [the agent model](/book/concepts/agents-and-state/the-agent-model/).

## 4. Ask before reaching outside

You have now seen `Effect[…]` and `<-` several times. An **effect** is work that reaches outside the
function, such as reading storage, telling the time or calling another service. `Effect[Summary]`
is work that produces a `Summary`. `let x <- …` does the work and names the result, much as `await`
does in TypeScript, and a plain `let x = …` names a value you already have.

Some effects also need permission. A `Log` records when each entry was added, so `add` reads the
clock, and it says so with `given Clock`. Take those two words out and save. `bynk dev` refuses the
change, and goes on serving the version that worked:

```text
[bynk.store.log_needs_clock] Error: `Log.append` stamps the current time,
which reads the clock — the handler must declare `given Clock`
```

`Clock` is a **capability**. A handler has only the ones it names, so its signature tells you
everything it can reach, and a test can give it a clock of its own. Put `given Clock` back before
you go on.

More: [the capability model](/book/concepts/effects-and-capabilities/understand-the-capability-model/).

## 5. See what would be deployed

The first line of the file, `context reviews`, names the last idea. A **context** is a part of your
system with a boundary around it, and each one is deployed as a Worker of its own. Ask what
deploying this one would do:

```sh
bynk deploy --dry-run
```

```text
durable object Reviews (sqlite; advisory — Cloudflare reconciles it)
deploy reviews
```

That is one Worker, and one kind of Durable Object for the agent. Both came from the code: there is
no Cloudflare configuration for you to write. A dry run changes nothing and needs no account. When you
want the real thing, [Deploy it](/book/tutorials/deploy/) shows how.

More: [how a Bynk program is shaped](/book/concepts/program-structure/how-a-program-is-shaped/).

## What you have seen

| In the code | The idea |
|---|---|
| `type Rating = Int where …` | Rules belong to types, and are checked where data comes in. |
| `by Visitor` | Every route says who may call it. |
| `agent Reviews { key … }` | State belongs to a named object, one for each key. |
| `Effect[…]`, `<-` and `given Clock` | Reaching outside is visible, and has to be asked for. |
| `context reviews` | The boundaries in your design are the units you deploy. |

## Where next

- [Learn Bynk](/book/tutorials/first-program/) builds a larger service one chapter at a time, and
  covers testing it.
- [Coming from TypeScript](/book/introduction/coming-from-typescript/) matches what you already know
  to what Bynk calls it.
- [Guides](/book/guides/) show how to do one particular task.
