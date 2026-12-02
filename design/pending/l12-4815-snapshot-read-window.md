---
level: patch
changelog: The Windows test leg reads a shared snapshot that a bless may be replacing with a retry of both `NotFound` and `PermissionDenied`, bounded by about two seconds of wall clock, so a reader no longer fails on the `Access is denied` or the longer-than-100 ms absence the nightly saw
---
