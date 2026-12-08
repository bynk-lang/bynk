---
level: patch
changelog: At `unit` and `integration`, a WebSocket test connection reads `closed()` false after the client closes it, even when `on close` removes the held connection, as it does at `system` (#5201)
---
