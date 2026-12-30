---
level: patch
surface: stable-core
changelog: **Security:** on a route shared by several actors (`by who: Hook | User`), a `Signature` actor that declares a `timestamp` now refuses a request without it, as on a route of its own. Before, a captured delivery could be sent again after its `tolerance` by moving the old timestamp into the body, where the body still parsed (a `@raw` route, or a JSON number)
---
