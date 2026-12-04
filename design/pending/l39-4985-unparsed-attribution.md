---
level: patch
changelog: `bynk check`, `bynk build` and `bynk migrate status` no longer report `bynk.agent.class_removed` for a class that a file which fails to parse could be hiding; the parse error is still reported, and a real removal beside an unrelated parse error is still reported
---
