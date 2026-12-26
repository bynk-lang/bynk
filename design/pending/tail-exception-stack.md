---
level: minor
surface: experimental
changelog: A `from tail` handler reads the stack of each exception, as `TraceException.stack`; Cloudflare maps a handler's own frame to its `.bynk` line when the producer's source maps are uploaded, as `bynk deploy` does by default (#3517)
---

## ADR: tail-exception-stack
title: A `from tail` handler reads an exception's stack as text
summary: `TraceException.stack` is the platform's text, already mapped by Cloudflare, not typed frames

**Context.** ADR 1238 left the stack out of `TraceException` because it named the bundled file, not a
`.bynk` line. That was read from a local run. On a deployed Worker, Cloudflare applies the uploaded
source maps before it delivers the event to a Tail Worker, and since Wrangler 4.150.0 a deploy uploads
them by default, which is below the floor `bynk` requires. Without the stack, a Bynk program cannot
say where a fault happened, which is the first thing an error monitor has to show.

**Decision.** `TraceException` gains `stack: Option[String] = None`: the platform's text, capped at
16,384 UTF-16 units, or `None` when the platform sends none. The cap is larger than a message's because
the stack opens with the message. The text is not parsed into frames: its format belongs to the
engine, Cloudflare maps it line by line and leaves a line it cannot map as it was, and a library can
parse it without a promise from the language.

**Consequences.** The field has a default, so a `TraceEvent` built by a test still compiles. The stack
repeats the message, so it is as sensitive as the message, which the type already carried; the handler's
own fault log still names only an error type. A local run still gives generated frames. Whether the frames
arrive mapped at a deployed Tail Worker rests on Cloudflare's documentation until the live check on
#3517, which needs an account on Workers Paid. Everything here is behind `bynk.tail`.
