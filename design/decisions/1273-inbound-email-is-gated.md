# 1273 — Inbound email is behind the `bynk.email` gate

- **Status:** Accepted (#5619)

**Context.** The Book has called inbound email experimental since it shipped, but the
compiler asked for no opt-in, so 1.0.0 accepts a `from email` service in a project that never
agreed to an unstable feature. Every other experimental feature is refused until
`[unstable] allow` names it. A program could therefore come to depend on inbound email believing
that the 1.x promise covers it, and the longer that lasts the more programs a later change breaks.

**Decision.** One gate, `bynk.email`, covers the `from email` service header (checked under the
synthetic path `bynk.email.service`, as `from tail` is) and the `bynk.cloudflare` types only
inbound email uses: `InboundEmail`, `InboundAttachment`, `EmailHeader`, `EmailReply`,
`EmailActions`, `EmailVerdict`, `DmarcVerdict` and `SenderIdentity`. They are promoted together.
The types of the outbound `Email` capability are not part of it.

This breaks programs that compile on 1.0.0. The promise allows it, because the documentation
never offered inbound email as stable, and it is done in the first release after 1.0.0 so that
as few programs as possible are affected. The release's upgrade notes name the one line to add.

**Consequences.** A project that receives email adds one entry to `bynk.toml` and changes no
source. A dependency's `from email` service needs the entry in the root project, as any gated
feature does. A 1.0.0 compiler does not know the name and refuses it as an unknown entry, so a
project adds it when it moves to the new release, not before.
