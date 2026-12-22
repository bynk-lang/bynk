---
level: patch
surface: internal
changelog: Internal only, no change to the compiler. Each crate has a floor on its own unit tests, unit-test coverage is re-measured per crate, and 24 negative fixtures are retired, each replaced by a unit test (back-half paydown 3.2 to 3.4)
---

`cargo xtask unit-test-floors` prints each product crate's own test functions per 1,000 production
lines against the floors in `xtask/unit-test-floors.txt`; `--apply` raises them. A crate that falls
below its floor fails `xtask/tests/unit_test_floors_ratchet.rs`, which says how many tests to add.

A fixture is retired only where a unit test compiles the same program and asserts the same code and
message. Where the unit test asserted the code alone and the fixture also pinned the message, the unit
test now pins it too (`Analysed::assert_says`).
