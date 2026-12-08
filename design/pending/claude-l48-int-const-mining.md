---
level: patch
changelog: A named `Int` constant now counts as the integer literal it denotes when a contract attack or a property looks for edges (one below, at and one above it), whether it is declared in the unit or imported, so an off-by-one at `LIMIT` is found
---

Part of #5227. The language does not change; only the inputs a contract attack and a property try. A property or contract that names a constant and passed before can fail now.
