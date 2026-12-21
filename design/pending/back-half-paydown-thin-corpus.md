---
level: patch
changelog: Internal only, no change to the compiler. 24 negative fixtures are retired, each replaced by a unit test in the crate that makes the decision (back-half paydown 3.3)
---

A fixture is retired only where a unit test compiles the same program and asserts the same code and
message. Where the unit test asserted the code alone and the fixture also pinned the message, the unit
test now pins it too (`Analysed::assert_says`).
