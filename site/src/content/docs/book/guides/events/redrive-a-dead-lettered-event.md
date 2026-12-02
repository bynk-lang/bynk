---
title: Redrive a dead-lettered event
---
A subscriber's handler that keeps faulting, or a message whose payload the subscriber cannot decode
after a deploy skew, ends in the subscriber's **dead-letter queue** (`bynk-dl-<service>-<hash>`, with
`-<env>` under `--env`). Nothing reads that queue for you. This guide reads a dead-lettered event and
sends it back to the subscriber's event queue once the cause is fixed. The event is delivered, verified
and claimed like any other, so its handler runs once for its `eventId` even if you send it twice.

## Find out what happened

The subscriber logs one line for each attempt, and the same fields on a redrive:

- `EventDelivery faulted` for a handler that faulted, with its `attempts`. An event queue retries three
  times, so a handler that always faults runs four times, about 10, 20 and 30 seconds apart.
- `EventDelivery dead-lettered` after the last attempt.
- `EventDelivery undecodable` (or `mismatched`) for a message the subscriber sent to the dead-letter
  queue itself, on the first attempt, because its payload does not decode. This is deploy skew: a
  subscriber and a publisher built from different versions of the event.
- `EventDelivery replayed` when a message whose `eventId` was already handled is sent again.

Each of these lines of a verified message carries `trace`, the trace id of the request that emitted the
event, so they can be followed back to it (see [Follow a request across
contexts](/book/guides/projects-build-and-deployment/follow-a-request-across-contexts/)). A message
that failed verification is not trusted, so its line names no trace.

## Read the dead-letter queue

A queue is read over HTTP by giving it a pull consumer:

```sh
npx wrangler queues consumer http add bynk-dl-ledger-onplaced-6c00fc9a
```

The first pull after this can fail for about ten seconds with `http_pull mode is not enabled`. Retry it.
Pull the messages through the Cloudflare API (the account's queue ids are listed at
`/accounts/$ACCOUNT/queues`):

```sh
curl -s -X POST -H "Authorization: Bearer $CLOUDFLARE_API_TOKEN" -H "Content-Type: application/json" \
  -d '{"batch_size": 10, "visibility_timeout_ms": 600000}' \
  "https://api.cloudflare.com/client/v4/accounts/$ACCOUNT/queues/$DLQ_ID/messages/pull" > pulled.json
```

Each message's `body` is a **JSON string**, not an object. The message it holds is the signed envelope,
`{ bynk: { v, from, id, ts, sig }, body }`; `id` is the event's `eventId`. The envelope does not name
the queue it was sent to: that name is in the message's Cloudflare metadata, `CF-sourceQueueName`.
A message the subscriber dead-lettered itself (the skew case above) has no `CF-sourceQueueName`; its
source is the subscriber's own event queue, `bynk-ev-<service>-<hash>` with the same suffix as the
dead-letter queue.

## Send it back

Fix the cause first: deploy the subscriber that handles the event, or the subscriber and publisher at
the same version. Then send the envelope, unchanged, to the event queue. It needs `fromjson`, because
the pulled body is a string and the queue takes an object:

```sh
jq '.result.messages[0].body | fromjson' pulled.json > envelope.json
curl -s -X POST -H "Authorization: Bearer $CLOUDFLARE_API_TOKEN" -H "Content-Type: application/json" \
  -d "{\"body\": $(cat envelope.json), \"content_type\": \"json\"}" \
  "https://api.cloudflare.com/client/v4/accounts/$ACCOUNT/queues/$EVENT_QUEUE_ID/messages"
```

Do not change the envelope. Its signature covers the event, its `eventId` and the queue it names, so an
edited or moved message is refused, not handled. A message is accepted for 15 days after it was signed.

Then acknowledge the dead-letter queue's copy with the lease id from the pull
(`.../queues/$DLQ_ID/messages/ack`), or it reappears once its visibility timeout ends.

A dead-lettered message has its claim released, so the redrive is admitted once; the handler runs once
for that `eventId`. A second send of the same message logs `EventDelivery replayed` and runs nothing.

## Clean up

To remove a project's queues, delete in the order Cloudflare enforces. An event queue cannot be
deleted while a Worker is bound to it as a producer (error `11005`), and a Worker that consumes a
queue cannot be deleted while that queue exists, so:

1. the **producer Workers**, which publish to the event queues;
2. the **event queues** (`bynk-ev-…`);
3. the **consumer Workers**, the subscribers;
4. the **dead-letter queues** (`bynk-dl-…`);
5. the **D1 databases**.

A Worker that both publishes and subscribes belongs to both steps, and so does a pair of contexts that
publish to each other: each is held by a queue the other still needs. Break the cycle by removing the
consumer first (`wrangler queues consumer remove <queue> <script>`), which lets the Worker go as a
producer; then delete the queue, then the Worker.

On the account this was tried on, deleting an event queue did not remove its dead-letter queue, so
delete each one by name and check the list.
