---
level: patch
changelog: `Tcp` (experimental): a workerd conformance test pins the runtime's reads and failures against the real platform, and the guide, the `bynk dev` note, the hover text and the docs link follow (refs #3518)
---

## ADR: tcp-slice-1-closes-without-doctor
title: Slice 1 of outbound TCP checks its runtime on workerd, and leaves `bynk doctor` out
summary: What slice 1 tests against the real platform, what its docs say, and why `bynk doctor` has no `Tcp` row

**Context.** The surface ADR and the runtime ADR fixed what a program can write and what a connection
does. The runtime is tested against a scripted socket that follows what the slice-0 probes measured, which
proves nothing unless the script and the platform agree.

**Decision.**

- *A conformance test on workerd.* `binding_workerd.rs` runs compiled Bynk handlers through the real
  `connect()` against loopback servers, and compares what the platform does with what the scripted socket
  models: a server answering in tiny pieces reads whole, an unfinished line closed by the peer is `Closed`,
  a peer that resets with the request unread is `Reset`, a silent peer is `Timeout` (the instance's
  `@timeout`), and a closed port is `Other`. It runs under the same toolchain skip and
  `BYNK_REQUIRE_WORKERD` gate as the other workerd tests. Port 25 and the refused addresses are compile
  errors and are not run; `startTls()` needs a TLS server this test does not start, so its success case is
  covered by the scripted socket only.
- *Docs.* A guide, "Talk to a TCP service", and a section of the `bynk dev` reference say what a local run
  does and does not enforce: `wrangler dev` reaches loopback and does not refuse port 25 or the private
  ranges, so a local pass does not prove a deployed Worker can reach the service. The hover text for a
  `Tcp` instance and the docs link for `withConnection` follow.
- *`bynk doctor` has no `Tcp` row in this slice.* Doctor reports the tools a capability of the CLI needs
  (Node, `wrangler`, Docker), not what a project declares, so there is nothing about a `Tcp` instance for it
  to check. What a doctor warning would have said (the local run does not enforce the platform's refusals)
  is in the `bynk dev` reference and the guide, where a project that declares an instance reads it.

**Consequences.** Slice 1 is complete: the surface and checks, the runtime, the conformance test and the
docs. Deferred, with the issues that carry them: the scripted-closure test double (#5419), and
effect capture-set tracking for the one case the checker cannot see (#5400). A `Tcp` row in `bynk doctor`
waits for there to be project-level checks in doctor to put it beside.
