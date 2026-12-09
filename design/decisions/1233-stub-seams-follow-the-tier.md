# 1233 — A stub accepts the seams observation accepts at unit, and reaches an adapter's binding at integration

- **Status:** Accepted (v0.922)

**Context.** A `stub` of a capability reached through a consumed adapter (`Fetch` behind a gateway
adapter, or `Random` under a plain `consumes bynk`) was accepted at every tier and silently ignored, while
`expect … called` of the same capability was `bynk.observe.not_a_seam`. At `unit` with no case stubbing an
adapter's capability, the call crashed as a `TypeError` that named neither the capability nor the fix.

**Decision.** At `unit` the seams of a context are what it declares and what it names in a `consumes`
list, for `stub` and for `expect … called` alike (`unit_seam_decl`, `flattened_adapter_decls`); any other
`stub` is `bynk.stub.not_a_seam`, and its note points at the adapter's own suite. A platform capability the
context consumes without naming is refused the same way (the note says to list it). At every case tier above `unit`
(`case_effective_tier` is not `Unit`) the adapter's real binding runs, so a `stub` of a first-party platform capability one of its
providers is `given` overlays the test double the binding is built over, and reaches it; a capability another user adapter
declares has no such double, so it stays a refusal. A capability with
no provider and no stub is built over the `__bynkOverlay` of an empty stub, so a call throws the existing
"not stubbed" error.

**Consequences.** One seam set holds at `unit`; above it `expect … called` still observes only the target's own seams, so a stubbed
`Clock` behind an adapter reaches the binding but is not observable. A suite that stubbed an adapter's dependency at `unit`, to no effect, now fails to
compile; the stub moves to the adapter's own suite or into an `integration` case. A suite-level `stub` is
treated as `integration` only when every case of its suite is above `unit`.
