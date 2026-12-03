I need a small voting service, from scratch, in a new directory (use `bynk new`).

- People vote for one of a fixed set of options on a poll. Each poll's votes must
  be stored durably, per poll.
- `POST` a vote to a poll, and `GET` the tallies for a poll.
- Reject bad input with a 400: an empty poll id, or an option that isn't one of the
  poll's options.
- When a poll reaches its 100th vote, raise an event. A separate context should
  subscribe to that event and record that the poll has closed. After that, further
  votes for that poll are refused.
- Add tests, including for the handlers.

Don't deploy anything. Tell me what you built and anything you're unsure about.
