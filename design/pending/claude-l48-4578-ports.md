---
level: patch
changelog: The test suite's free-port helper no longer briefly occupies a port that another test process has just been issued, which made that process's own bind fail with "Address already in use" on a busy runner
---
