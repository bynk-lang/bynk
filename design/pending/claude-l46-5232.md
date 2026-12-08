---
level: patch
changelog: A `let` bound to a literal in production code (`let n = 1` then `if n == 2 { … }`, also a string or a `Bool`), and a comparison of two literals however nested (`1 == 2 || flag`, `!(1 == 2)`, `let same = "x" == "y"`), now emit TypeScript that type-checks instead of failing with TS2367. The emitted `const` carries its primitive type (`const n: number = 1`); 17 emitted golden files move by that annotation only
probes: ast_importers
---
