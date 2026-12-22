# shop

A small online shop in Bynk, split into four bounded contexts that talk over
Service Bindings and events, with one adapter that takes payments from a
payment processor's HTTP API. It is a showcase and a test: the
[org canary](https://github.com/bynk-lang/.github/blob/main/canary/README.md)
re-runs its checks, including end-to-end scenarios against the running Workers,
on every new Bynk release.

## The shape

```mermaid
flowchart LR
  customer(["customer / admin<br/>(bearer token)"]) -- HTTP --> orders
  orders["<b>shop.orders</b><br/>Order agent: a state machine<br/>HTTP API"] -- "reserve / commit / release / restock / level<br/>(Service Binding)" --> inventory["<b>shop.inventory</b><br/>Inventory agent: holds, invariant<br/>cron: release stale holds<br/>queue: warehouse deliveries"]
  orders -- "authorise<br/>(Service Binding)" --> payments["<b>shop.payments</b><br/>Processor capability<br/>Payment agent, webhook"]
  payments -- "given Gateway<br/>(in process)" --> gateway["<b>shop.gateway</b><br/>adapter: TypeScript binding<br/>given Fetch, Secrets"]
  gateway -- "HTTPS" --> processor(["payment processor"])
  processor -- "signed webhook" --> payments
  orders -. "OrderPlaced / OrderCancelled<br/>(events)" .-> ledger["<b>shop.ledger</b><br/>Books agent, migrated<br/>Sales read model (D1)<br/>idempotent subscribers"]
```

| Context | Shows | Source |
| --- | --- | --- |
| `shop.orders` | an agent as a **state machine** (`Pending → Opened → Placed / Rejected → Cancelled`) with **transitions** that keep final states final; a service that coordinates other contexts; **authentication and authorisation** (a `Customer`, and an `Admin` refined by a token claim: `401` vs `403`); emitting **events**; a pure function with **`ensures` contracts** (`total`) | [`orders.bynk`](src/shop/orders.bynk) |
| `shop.inventory` | an agent with an **invariant** (`available >= 0`) enforced at every commit; a **`Map`** of holds stamped with the **`Clock`**, read back with a **`Query`**; a **cron** entry point that releases stale holds; a **queue** consumer for the warehouse's deliveries, deduped by id in a **`Log`**, with a **dead-letter queue**; `on call` services with the **`Caller`** identity | [`inventory.bynk`](src/shop/inventory.bynk) |
| `shop.payments` | a **capability** (`Processor`) whose provider is composed from an adapter's capability and `Secrets`, with a fake for tests and local runs whose behaviour is a **contract** (`requires`, `ensures`); a processor call bounded by **`within`**; a `Payment` agent whose history is a **`Log`** with **`@retain`**; a webhook authenticated by a **`Signature`** actor | [`payments.bynk`](src/shop/payments.bynk) |
| `shop.gateway` | an **adapter**: the `Gateway` capability declared in Bynk, implemented in a **TypeScript binding** against a payment processor's HTTP API, with `Fetch` and `Secrets` as capability dependencies | [`gateway.bynk`](src/shop/gateway.bynk), [`gateway.binding.ts`](src/shop/gateway.binding.ts) |
| `shop.ledger` | **event subscribers** (`from Events(…)`), made safe for at-least-once delivery with `Idempotency`; an agent whose stored shape changed, carried forward by a **`migrate`** step; a **read model in D1** (`Sales`), with its schema in [`migrations/`](migrations/shop-ledger-sales) and its SQL checked against it | [`ledger.bynk`](src/shop/ledger.bynk) |
| `shop.values` | the **refined and opaque types** every context shares: a `Sku` with a format (`Matches`, with an **`@example`** for tests), an `OrderId`, a `Quantity` and `Cents`; **doc examples** that `bynk test` runs | [`values.bynk`](src/shop/values.bynk) |

The agent owns an order's state and the rules for moving it. The service around
it does the cross-context work: reserve stock, take payment, commit the stock
if the payment is authorised or release it if not, emit the event.

That compensation is by hand, so it is not crash-safe: a Worker that dies
between reserving the stock and settling the payment leaves the stock held.
Each hold records when it was made, and a cron job in `shop.inventory` releases
holds older than fifteen minutes every five. If it releases one whose request
was only slow, the order's `commit` finds no hold and the order is rejected
rather than overselling.

## Payments

`shop.payments` charges through its `Processor` capability. A context has one
provider per capability, so the provider, `CardProcessor`, chooses from
configuration:

- `PAYMENTS_PROCESSOR=fake` uses the fake processor, a pure function: charges
  over 1,000.00 (`cents > 100000`) are declined, and the authorisation id is
  `fake_<order id>`. Tests and `bynk dev` use it.
- Anything else, including unset, goes to the real processor through the
  `shop.gateway` adapter, which reads `PAYMENTS_API_KEY` (and optionally
  `PAYMENTS_API_URL`) from `Secrets`. Without a key it fails closed: the charge
  is `Unavailable` and the order is a `503`. A processor that has not
  answered within ten seconds is `Unavailable` too: orders waits on the
  charge with stock held, so a hung processor must not hold the order.

The processor is generic but real-shaped:
`POST /v1/authorisations` with a bearer key, an `Idempotency-Key` (the order
id), and `{"amount", "currency", "reference"}`; `201 {"id", "status":
"authorised"}` or `402` for a declined card.

It calls back with webhooks, `POST /webhooks/processor` on `shop.payments`,
signed with HMAC-SHA256 over `<timestamp>.<body>` using
`PAYMENTS_WEBHOOK_SECRET`, in `X-Processor-Signature` and
`X-Processor-Timestamp`. A missing, forged or more than five-minute-old
signature is a `401` before the body is read. The body is
`{"id", "event", "payment"}`, where `event` is `payment.captured`,
`payment.failed` or `payment.refunded`. Each payment keeps its notices in a
`Log` for 90 days, which is also how a retried notice is recognised and
answered without being applied twice. A notice that does not follow from the
payment's status is a `409`, and the processor retries it.

## The API

Every route but the stock ones needs a bearer token (HS256, signed with
`AUTH_JWT_SECRET`) whose `sub` is the caller. The stock routes and the ledger
need a token with the claim `"admin": true` (a JSON boolean).

| Route | Who | What |
| --- | --- | --- |
| `PUT /orders/:id` | customer | Place order `:id`: `{"sku":"WDG-0001","qty":3,"cents":2500}`. `201` placed, `400` if a field fails its type (a zero `qty`, a `sku` that isn't a sku code such as `WDG-0001`), `409` out of stock or already decided, `422` payment declined. The id is the customer's, so placing it twice cannot place it twice. |
| `GET /orders/:id` | the order's customer | The order. Someone else's is a `404`. |
| `POST /orders/:id/cancel` | the order's customer | Cancel a placed order and return its stock. |
| `PUT /stock/:sku` | admin | Add `{"qty":10}` to a product's stock. |
| `GET /stock/:sku` | anyone | Whether a product is in stock: `{"kind":"InStock"}` or `{"kind":"SoldOut"}`. A customer sees how many are left: `{"kind":"Left","count":10}`. |
| `GET /totals` (on `shop.ledger`) | admin | Standing orders, units and cents, as the ledger saw them in events. |
| `GET /sales/:sku` (on `shop.ledger`) | admin | What one sku has sold among the standing orders, from the read model: `{"sku":"WDG-0001","orders":2,"units":5,"cents":12500}`. |
| `POST /webhooks/processor` (on `shop.payments`) | the payment processor (signed) | A notice about a payment: `{"id":"evt_1","event":"payment.captured","payment":"auth_123"}`. `200` with the payment's new status, `409` if it does not follow, `401` unsigned or stale. |

`PUT /orders/:id` is `422` when the card is declined and `503` when the
processor cannot be asked or does not answer in time.

A sku is three capital letters, a hyphen and four digits, such as `WDG-0001`.
Anything else, in a path or a body, is a `400` before a handler runs.

## Run it

```sh
bynk test .                                       # every suite, contract and doc example
bynk test . --update-snapshots                    # after reviewing a changed snapshot
node --test tests/bindings/*.test.cjs              # the adapter's binding, after bynk test
bynk test . --smoke                               # every route, with fabricated arguments
bynk test . --coverage                            # which lines of src/ ran
bynk test . --mutate                              # would the tests notice a change?
bynk dev -- --var AUTH_JWT_SECRET:dev-secret \
  --var PAYMENTS_PROCESSOR:fake --var PAYMENTS_WEBHOOK_SECRET:dev-hook \
  --test-scheduled                                 # all four contexts, wired
```

`--test-scheduled` lets you run the sweeper on demand:
`curl "http://localhost:8787/__scheduled?cron=*/5+*+*+*+*"`.

`bynk dev` prints each context's port. They are assigned in name order, so
`shop-inventory` is first and `shop-orders` is on the third.

## Tests

The suites climb the same ladder the testing book does: a case, a contract, a
property, a step rule, a history. Each claim sits on the lowest rung that can
state it.

- **Unit tests** ([`tests/shop`](tests/shop)) drive the agents and services
  in process: stock arithmetic and the refusal that keeps it non-negative
  (`violates available_non_negative`, from a seeded record no handler could
  reach), holds and the sweeper (on the harness clock, moved with `advance Clock`,
  and a scheduled time), every transition of the order's state machine, the fake
  processor's limit, the real path with `Gateway` stubbed, the adapter's binding with `Fetch`
  stubbed (what it makes of each answer the processor's API can give, as the
  binding tests below check in TypeScript), a processor that
  answers late or never (`after`, `never`, on virtual time), a gateway that
  faults (`faults`), and the payment's webhook transitions and replay guard,
  read from a real notice in [`fixtures/`](fixtures/processor). The orders
  `api` runs at unit with inventory and payments stubbed at their seams
  (`stub Stock.reserve(…)`, `stub Pay.authorise(…)`), so each answer from
  them can be chosen and the calls observed: their order (`before`), their
  arguments (`called once with`, `trace`), and the calls never made. A busy
  `Order` agent is stubbed `unreachable`. The warehouse's deliveries are tested
  with `deliveries.message(…)`: `stock-deliveries` is fed by the warehouse's own
  Worker, so nothing in this repository sends to it.
- **Contracts** (`ensures` on `total` and `fakeCharge`) are checked at every
  call in a test build, and `bynk test` also generates inputs and attacks
  both, drawing whole `OrderLine`s for `total`.
- **Properties** (`property … for all`) state claims over every order line: a
  smaller order is accepted whenever a larger one is, and the sku does not
  change the total.
- **Transitions** on `Order` refuse any commit that moves an order out of a
  final state, cancels one that was never placed, or changes an opened
  order's owner or line. Every case inherits them.
- **History properties** (`for all run: History[…]`) drive random runs of the
  `Inventory` agent's real handlers: only a reservation takes stock out of
  what is available, and across a run, stock is never made from nothing.
- **Snapshots** ([`snapshots/`](snapshots/tests/shop)) pin a placed order's view
  and the ledger's totals whole. A changed one fails until it is reviewed and
  recorded with `--update-snapshots`.
- **Stored state** is tested from records an earlier build wrote (`seed`): the
  books as three `Cell`s load through the `migrate` step, and a record from a
  newer build faults rather than be guessed at.
- **`system` suites** (`*_system.bynk`) stand the contexts up as the Workers
  they deploy as and test across the wire: the whole order flow from orders
  through inventory and payments, the payments context with and without the
  fake processor, the webhook's refusal of an unsigned, forged or stale
  notice, the customer routes' refusal of a missing, forged or expired token,
  the inventory's delivery queue and sweeper through their real entry points,
  an event through the ledger's queue into its D1 read model (`D1.peek`), and
  the sales report over seeded rows (`D1.seed`).
- **Doc examples** in [`values.bynk`](src/shop/values.bynk)'s `---` docs are
  run as cases, so the examples cannot go stale.
- **Binding tests** ([`tests/bindings`](tests/bindings)) test the adapter's
  TypeScript binding as TypeScript, with Node's test runner, against fake
  `Fetch` and `Secrets`: the request it sends, and how it reads each answer.
- **Smoke tests** (`bynk test --smoke`) call every HTTP route with arguments
  `Val` fabricates, and check it answers without a 5xx, refuses a malformed
  body and refuses no credential. The `Sku`'s `@example` is what lets `Val`
  fill a sku.
- **Coverage** (`bynk test --coverage`) reports which lines of `src/` the
  suites ran. CI publishes it on every pull request, as a report.
- **Mutation testing** (`bynk test --mutate`) changes `src/` one operator or
  condition at a time and reports the changes no suite noticed. CI publishes
  the report on every pull request; it is a report, not a gate. No mutant
  survives.
- **End-to-end scenarios** ([`e2e/scenarios.sh`](e2e/scenarios.sh)) run against
  the four Workers served by `bynk dev`, through
  [`bynk-dev`](https://github.com/bynk-lang/bynk-dev). They place, refuse,
  decline and cancel orders and check the stock after each; check that
  authentication fails as `401` and authorisation as `403`; poll the ledger
  until its events have been counted; send the payment webhook signed, forged,
  stale and twice; and run the sweeper.

  ```sh
  bynk dev -- --var AUTH_JWT_SECRET:dev-secret --var PAYMENTS_PROCESSOR:fake \
    --var PAYMENTS_WEBHOOK_SECRET:dev-hook --test-scheduled &
  AUTH_JWT_SECRET=dev-secret PAYMENTS_WEBHOOK_SECRET=dev-hook \
  BYNK_DEV_URL_SHOP_INVENTORY=http://localhost:8787 BYNK_DEV_URL_SHOP_LEDGER=http://localhost:8788 \
  BYNK_DEV_URL_SHOP_ORDERS=http://localhost:8789 BYNK_DEV_URL_SHOP_PAYMENTS=http://localhost:8790 \
    ./e2e/scenarios.sh
  ```

CI runs them all on every push and pull request at the Bynk version in
[`BYNK_VERSION`](BYNK_VERSION), so a red build means a change broke something.
The canary runs them at each new release. When a release breaks the shop it
opens a `canary` issue here; when a newer release passes, it opens a pull
request moving `BYNK_VERSION` to it.

## What Bynk can't do for this yet

Where this example works around the language, or the toolchain falls short, it
is written down here rather than hidden. (The shop was first written against
Bynk 0.330.4 and worked around a dozen more; all were fixed by 0.371.3, and the
history has them.)

- **A subscriber can't ask for a retry of a value.** Events reach the ledger
  through a queue, at least once, and a handler that faults is retried. But
  `on event` returns `Effect[()]` and a `SqlError` is a value, not a fault, so
  a read-model write that fails can only be logged: the totals count the order
  and the `Sales` row is missing.
- **One provider per capability.** There is no way to pick a provider per
  environment, so `CardProcessor` reads `PAYMENTS_PROCESSOR` and chooses at
  run time. The fake is a pure function rather than a provider of its own.
- **The gateway can't void an authorisation yet.** If the sweeper releases a
  hold while its payment is being taken, or the processor answers after the
  ten seconds `within` gives it, the order is rejected but the authorisation
  stands until the processor lets it lapse.
- **The sweeper visits every sku.** Durable Objects can't be listed, so a
  `Catalogue` agent records each sku that has been stocked, and every run asks
  each one for its stale holds. That is fine at this size; a large catalogue
  would want an index of skus with open holds.

The testing surface has one rough edge the tests work around:

- **A history sees only `Cell` fields.** A `History[Inventory]` step carries
  `available` but not the `Map` of holds, so the inventory's history
  properties are about which handlers move `available`, not about the stock
  on hand being conserved.

## Deploying

[`deploy.yml`](.github/workflows/deploy.yml) runs a dry run on every pull
request, and deploys on a push to `main` once these repository secrets exist
(until then it warns and skips):

| Secret | Value |
| --- | --- |
| `CLOUDFLARE_API_TOKEN` | A Cloudflare API token with Workers deploy scope. |
| `CLOUDFLARE_ACCOUNT_ID` | The Cloudflare account ID. |
| `AUTH_JWT_SECRET` | The key tokens are verified with. |
| `PAYMENTS_API_KEY` | The payment processor's API key. |
| `PAYMENTS_WEBHOOK_SECRET` | The key the processor signs its webhooks with. |

`bynk deploy` also creates what the code declares: the ledger's D1 database
(`shop-ledger-sales`, with the migrations in [`migrations/`](migrations)
applied before the new code is uploaded) and the deliveries' dead-letter
queue (`stock-deliveries-dlq`).

Leave `PAYMENTS_PROCESSOR` unset in a deployment, so the real processor is
used (the plan lists it as a `read` secret and warns that it has no value).
Set `PAYMENTS_API_URL` to point the gateway at a sandbox.

`bynk deploy` can't see the gateway binding's reads, `PAYMENTS_API_KEY` and
`PAYMENTS_API_URL`, because the binding is TypeScript; its plan says payments'
secrets are incomplete. `deploy.yml` checks the required key itself. If it is
missing anyway, every order is a `503` and payments logs `processor
unavailable for <order>`.

`deploy.yml` sets `PAYMENTS_API_KEY` in a second run, for `shop.payments`
alone. A name passed to `bynk deploy` with `--secrets-file` or `--secret` is
set on every context in the run, and the processor's key has no business on
inventory or orders. The actors' secrets come from the environment instead,
which `bynk deploy` sets only on the context that declares them. The keys that
sign the calls between contexts are minted and set by `bynk deploy` itself.

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at
your option.
