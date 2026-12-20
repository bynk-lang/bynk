---
title: Effects & capabilities
---
Effects are explicit and capability-gated: a handler declares what it needs via
`given`, providers supply implementations, and adapters wrap the host boundary.

**Understand**
- [Understand the capability model](/book/concepts/effects-and-capabilities/understand-the-capability-model/)
- [Synchronous and asynchronous sends](/book/concepts/effects-and-capabilities/synchronous-and-asynchronous-sends/)
- [What a join guarantees on failure](/book/concepts/effects-and-capabilities/what-a-join-guarantees-on-failure/)
- [What a timeout stops](/book/concepts/effects-and-capabilities/what-a-timeout-stops/)

**Do**
- [Run independent calls at the same time](/book/guides/effects-and-capabilities/run-independent-calls-at-the-same-time/)
- [Bound how long a call may take](/book/guides/effects-and-capabilities/bound-how-long-a-call-may-take/)
- [Ask two sources and take the first answer](/book/guides/effects-and-capabilities/ask-two-sources-and-take-the-first-answer/)
- [Share a handler step that logs or queries](/book/guides/effects-and-capabilities/share-a-handler-step/)
- [Compose a provider from other capabilities](/book/guides/effects-and-capabilities/compose-a-provider/)
- [Share a capability across contexts](/book/guides/effects-and-capabilities/share-across-contexts/)
- [Wrap a library as an adapter](/book/guides/effects-and-capabilities/wrap-a-library/)
- [Use more than one KV namespace](/book/guides/effects-and-capabilities/use-several-kv-namespaces/)
- [Write a library that uses a capability](/book/guides/effects-and-capabilities/write-a-library-that-uses-a-capability/)
- [Call a Worker outside the project](/book/guides/effects-and-capabilities/call-a-foreign-worker/)
- [Call an mTLS origin](/book/guides/effects-and-capabilities/call-an-mtls-origin/)
- [Talk to a TCP service](/book/guides/effects-and-capabilities/talk-to-a-tcp-service/)
- [Read your analytics in the Worker](/book/guides/effects-and-capabilities/read-your-analytics-in-the-worker/)
- [Query rows into a record without repeating the columns](/book/guides/effects-and-capabilities/query-rows-into-a-record/)
- [Writing SQL statements](/book/guides/effects-and-capabilities/write-sql-statements/)
- [Connect an existing Postgres database](/book/guides/effects-and-capabilities/connect-an-existing-postgres-database/)
- [Connect an existing MySQL database](/book/guides/effects-and-capabilities/connect-an-existing-mysql-database/)
- [Apply webhook events that arrive late, twice or out of order](/book/guides/effects-and-capabilities/apply-webhook-events-out-of-order/)
- [Cache responses at Cloudflare's edge](/book/guides/effects-and-capabilities/cache-at-the-edge/)
- [Run a model from a Worker](/book/guides/effects-and-capabilities/run-a-model-from-a-worker/)
- [Run a container from a Worker](/book/guides/effects-and-capabilities/run-a-container-from-a-worker/)
- [Answer questions from your documents with AI Search](/book/guides/effects-and-capabilities/answer-questions-from-your-documents/)
- [Call Workers AI through an adapter](/book/guides/effects-and-capabilities/call-workers-ai-through-an-adapter/)
- [Search by meaning with Vectorize and Workers AI](/book/guides/effects-and-capabilities/search-by-meaning-with-vectorize/)
- [Sign and verify data](/book/guides/effects-and-capabilities/sign-and-verify-data/)
- [Store a password](/book/guides/effects-and-capabilities/store-a-password/)

**See also:** [Reference — Capabilities & providers](/reference/capabilities/),
[Adapters](/reference/adapters/).
