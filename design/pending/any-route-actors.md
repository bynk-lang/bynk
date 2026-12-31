---
level: patch
surface: experimental
changelog: An `on ANY(…)` pass-through route answers `401` or `403` when its actor refuses the caller, where it answered `500`, and its generated Worker type-checks. A `SignedCookie` actor on such a route no longer applies its cross-site check to `GET`, `HEAD` and `OPTIONS`; every other method is still checked
---
