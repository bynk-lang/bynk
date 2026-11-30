---
level: patch
changelog: An emitting agent's handler no longer waits for its post-commit flush: it replies at once and the flush of the rows it just committed runs after the reply, with the Durable Object's alarm completing any flush the platform cut short (about 30 to 46 ms off the reply at one emission)
---

## ADR: an-agents-outbox-flush-runs-after-its-reply
title: An agent handler replies before its outbox flush runs
summary: Slice 5b's handler waited for the flush after its commit; the flush now runs on a later turn after the reply, which the committed rows and alarm make safe

**Context.** #4750, found by the live check L3 of #4734: the handler waited for the post-commit flush (the send, plus each row's conditional settle transaction), which added about 30 to 46 ms p50 per emitting request at one emission against the release before the outbox, where the handler waited for the send alone.

**Decision.** After its commit an emitting agent handler calls `__bynkFlushAfterReply(this.state, this.__env, __events)` and does not await it. The call schedules the flush of the rows the handler just committed on a later turn of the event loop and registers it with the state's `waitUntil`, so the reply is not held for the send or for the settles. Safety does not depend on the flush finishing: the rows and the alarm were committed with the state, so a flush that was cut short (an eviction, a crash, a failed send) is completed by the alarm, which flushes the whole outbox. A flush that fails is reported and never rejects. In the test doubles `waitUntil` collects the task, and the in-memory Durable Object namespace waits for it before a call returns to the test, so a case that reads what an emission caused still sees it, deterministically; on Workers nothing waits for it.

**What is promised after the reply.** Delivery is best-effort-immediate: the flush normally runs a moment after the reply (the pending timer and promise keep the object running, and `waitUntil` on a real Durable Object is documented as a no-op, so nothing is promised of it). If it did not finish, the alarm, set with the rows in the commit, retries what is left: normally within about 30 seconds of the commit, later while an earlier send is failing and the alarm is backed off (up to an hour, because a commit only sets an alarm when none is set), and a retry while a queue is down is an attempt, not a delivery. The burst line of the live check tests the normal case. The flush's alarm cleanup is one transaction that looks for rows and deletes the alarm only if there are none, because the object now takes the next request while a flush runs: a row another request committed meanwhile sees the alarm still set and sets none.

**Consequences.** The reply no longer includes the queue send, so the time from request to the subscriber's invocation is unchanged (queue latency dominates it) and the reply is faster. An event can reach its queue slightly after the caller has its reply, which a caller could not rely on before either (the subscriber runs later, in another Worker). The handler that erases the agent is unchanged until 5c.
