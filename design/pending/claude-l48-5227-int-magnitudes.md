---
level: patch
changelog: Contract attacks and properties now try the integer literals their clauses name (one below, at and one above each), so they can find edge violations they missed before and `bynk test` may fail where it passed
---

Eight existing generative goldens move by one line each (a property or attack whose body names an integer gains a boundary such as `2n`); nothing language-visible changes, so this stays a patch.
