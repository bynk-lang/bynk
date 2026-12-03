---
level: patch
changelog: The hover on a field's `replaces` clause no longer says a `Map`, `Set`, `Cache` or `Log` store field cannot use it: it can (a `Map` or `Set` from v0.798.0, a `Cache`, a `Log` and an indexed `Map` from v0.803.0), and the hover now says any store kind can; the editor now also offers `replaces` after a `Map[K, V]` or `Cache[K, V]` store field and after a store field's annotations such as `@ttl(5.minutes)` or `@indexed(by: …)` (#4969)
---
