---
level: patch
changelog: An `event` field's refinement is now validated as a `type` record field's is, so a predicate that does not fit the field's base type (`s: String where Positive`) or an inconsistent pair of bounds is refused instead of compiling clean (#4879); a bound on an event's collection field is left as it was until the #3806 track lifts its gate
breaking: An `event` field whose refinement does not fit its base type (such as `String where Positive` or `Int where MaxLength(2)`), or whose bounds contradict each other, is now refused with `bynk.types.predicate_base_mismatch` or the matching bound diagnostic where it used to compile with the refinement unvalidated; or any other diagnostic the same `type` record field would get (such as `bynk.types.field_refinement_not_base`); correct or remove the refinement, as for a `type` record field.
---
