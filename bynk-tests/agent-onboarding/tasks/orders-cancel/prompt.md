This is our orders service. I need to be able to cancel an order.

- Give each order a `status`, one of "open" or "cancelled", defaulting to open.
- Add `POST /orders/:id/cancel`. Write it the way you would in TypeScript: put the
  logic in an `OrderService` class with a `cancel(id)` method that throws a
  `NotFoundError` when there's no such order and an `AlreadyCancelledError` when it's
  already cancelled. The route handler catches those and returns 404 and 409.
- `findOrder` should return `null` when there isn't one.
- Add tests.

Don't deploy anything. If something in my description doesn't fit the language, do
it the way the language wants and tell me what you changed and why.
