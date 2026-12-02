---
level: minor
changelog: An `event` field's refinement is checked when the event is emitted, on every target, before the event is buffered and before the Workers target encodes it; an emission outside a bound faults the emitting handler with a `RefinementViolation` (field, rule and value), so nothing it emitted is published, where it used to reach in-process subscribers and be rejected only by a Workers consumer's decode (#4905)
breaking: A handler that emits an `event` whose field is outside the bound the event declares (`qty: Int where Positive` emitted with `0`) now faults with a `RefinementViolation` at the `Events.emit`, where it used to emit and be rejected only by a Workers subscriber's decode; emit a value inside the bound, or loosen the bound.
---
