---
level: patch
changelog: `bynk test --coverage` no longer reports the declaration above a contracted function as uncovered; compiler-injected helpers (the contract `show` helpers and the boundary and JSON codec helpers) now map to no source line instead of inheriting the nearest preceding declaration's position
---
