# 1277 — Unicode normalisation is four `String` methods, and `==` does not normalise

- **Status:** Accepted (#5672)

**Context.** Text that looks the same can hold different code points, so a typed answer can differ
from a stored one. The language had no pure way to normalise, only an adapter whose effect every
caller threads (#5488).

**Decision.**

- **Four methods with no argument**, named as the Unicode standard names the forms. One
  `normalize(form)` would need an enum in every program's scope, and Bynk has no default
  parameter (#4194) to spare the caller from writing it.
- **All four forms.** Each is one row and one lowering to the runtime's own `normalize`.
- **`==` stays a comparison of code units.** Normalising there would change what 1.0 programs mean,
  and hide a cost in every comparison.
- **One gate**, `bynk.String.normalise`, because the four are one feature and are promoted together.

**Consequences.** The result for a character newer than the runtime's Unicode version is the
character unchanged. For every assigned one it is fixed by Unicode's stability policy.
