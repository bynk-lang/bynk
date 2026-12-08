---
level: patch
changelog: A plain `Int` is now drawn across every power of ten from 10 to 10⁹ (it was almost never between 1,000 and 100,000), and contract attacks and properties also try the integer literals their clauses name, one below, at and one above each, so either can find edge violations they missed before and `bynk test` may fail where it passed
---

Eight existing generative goldens move by one line each (a property or attack whose body names an integer gains a boundary such as `2n`); nothing language-visible changes, so this stays a patch.
