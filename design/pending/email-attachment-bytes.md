---
level: patch
surface: experimental
changelog: An `Email` attachment reaches the recipient as its own bytes; it was delivered as base64 text, so an image or a PDF could not be opened
---

## ADR: email-attachment-bytes
title: An email attachment goes to the platform as bytes
summary: The platform delivers a string attachment undecoded, so `WorkersEmail` passes the bytes; amends ADR 0804

**Context.** ADR 0804 sends an attachment's `content` to `send_email` as a base64
string, because the local simulator could not then serialise an `ArrayBuffer`, and
Cloudflare documents both forms. Delivered mail shows otherwise: a string
attachment arrives as that string. A PNG sent this way came as
`Content-Transfer-Encoding: quoted-printable` with the base64 text as its body, so
a mail app decoded it to base64 text and drew a broken image. The simulator
accepted the send, so no test saw it.

**Decision.** `WorkersEmail` passes `content` as the `Uint8Array` it already is.
This amends the "Attachments" point of ADR 0804 and its rejection of buffers; the
limits, the content id and the disposition stay as they were. The simulator of
Wrangler 4.162.0 (the oldest supported) and 4.176.0 (the pinned one) saves the
exact bytes of either binary form.

**Consequences.** An image or a PDF arrives as the file it is. Cloudflare has
been reported to append a line break to a `text/*` attachment, which Bynk does
not work around. The size check still counts an attachment as base64, which is
how mail carries it. The workerd smoke now reads back the file the simulator
saves, so a send that is accepted with the wrong content fails.
