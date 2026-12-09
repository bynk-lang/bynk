---
level: minor
changelog: `bynk.property.restates_refinement` now flags a property that restates an `InRange`, `AtLeast`, `AtMost`, `MinLength`, `MaxLength`, `Length` or `NonEmpty` refinement (an end of it, or the `&&` of its ends), not only `Positive` and `NonNegative`, so a property the old check let through can now fail to compile
---
