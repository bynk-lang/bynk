---
level: patch
changelog: A method's `requires` and `ensures` are now enforced in the dev/test build exactly as a free function's are, with `self` in scope; they were accepted and never checked, so a breach passed silently
---
