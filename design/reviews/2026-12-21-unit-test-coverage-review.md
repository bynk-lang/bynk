# Unit-test coverage per crate, re-measured

**Reviewed at:** v1.0.0-rc.26, 21 December 2026 (`7f046b98`, plus the pure test move of #5571)
**Question:** what does each crate's own unit tests reach now, compared with the
[9 October review](2026-10-09-unit-test-coverage-review.md)? Is own coverage cheap enough to gate?
**For:** slices 3.2 and 3.4 of [`../tracks/back-half-paydown.md`](../tracks/back-half-paydown.md).

---

## How this was measured

- `cargo-llvm-cov` 0.9.1's instrumentation on the pinned toolchain (1.98.0), on Linux with four
  cores, Node 22.24 and the pinned TypeScript 7.1.2.
- **Own:** the crate's own `--lib` test binary alone, counting only that crate's `src/`.
- **Full:** `cargo nextest run --workspace --exclude xtask`, counting the same files. 8,605 tests
  passed, none failed and 2 were skipped. The `workerd`, browser and MySQL tests were not required to
  run, so some may have passed by skipping. The full figures are a floor for that reason.
- Each is given twice. **As October counted** includes each file's own test code, which inflates
  the own figure. **Production lines** leaves out `#[cfg(test)]` modules and test files, and is the
  better number. October has no equivalent, so only the first is comparable.
- Not done: mutation testing. Line coverage says a line ran, not that a test would notice it change.

---

## 1. The reading

| Crate | Production lines (instr.) | Own, October | Own, as October counted | Full, as October counted | Own, production lines | Full, production lines |
|---|---:|---:|---:|---:|---:|---:|
| `bynk` | 37,558 | 58.6% | 83.5% | 93.9% | 69.7% | 90.4% |
| `bynk-check` | 86,629 | 24.9% | 60.8% | 93.3% | **54.7%** | 92.7% |
| `bynk-driver` | 14,520 | 36.3% | 73.5% | 94.3% | 64.3% | 93.5% |
| `bynk-emit` | 57,830 | 38.6% | 36.8% | 97.3% | **27.7%** | 97.2% |
| `bynk-fmt` | 2,906 | 60.3% | 72.3% | 97.2% | 66.0% | 96.9% |
| `bynk-ide` | 18,105 | 91.6% | 83.2% | 94.8% | 78.2% | 94.2% |
| `bynk-lsp` | 10,014 | 74.2% | 82.8% | 89.9% | 68.2% | 82.2% |
| `bynk-model` | 1,985 | — | 71.8% | 95.8% | 72.4% | 96.5% |
| `bynk-project` | 5,850 | 66.5% | 66.8% | 94.9% | 53.1% | 93.9% |
| `bynk-registry-core` | 626 | — | 71.9% | 95.2% | 66.3% | 95.7% |
| `bynk-std` | 221 | — | 89.2% | 98.3% | 71.5% | 96.4% |
| `bynk-strip` | 109 | — | 85.6% | 97.0% | 75.2% | 96.3% |
| `bynk-syntax` | 13,796 | 46.0% | 65.1% | 93.8% | 57.6% | 93.9% |
| `bynk-ts` | 4,948 | 95.0% | 92.0% | 98.7% | 81.9% | 97.7% |
| `bynk-wasm` | 616 | — | 92.8% | 92.9% | 89.3% | 89.4% |

Nothing is close to untested: every crate reads 82% or more under the full suite. The question is
only where the tests that reach the code live.

- **`bynk-check` is no longer the problem.** Its own tests went from a quarter of the crate to
  about three fifths while the crate more than tripled in size. October's R3 harness (`testkit`) is what made that
  possible: 1,096 unit tests now, against 183.
- **`bynk-driver` and `bynk-syntax`** were "thin" in October and have moved the same way.
- **`bynk-emit` has not moved.** Its own tests reach 27.7% of its production lines, and the corpus
  reaches 97.2%. It is the one crate still tested almost wholly from outside.
- **`bynk-ide`** fell by eight points while the crate more than quadrupled. It is still well covered.

## 2. Where `bynk-emit`'s gap is

44 files of 150 lines or more are reached for under a tenth by the crate's own tests. Together they
hold 23,796 of its 57,830 production lines. The largest:

| File | Production lines | Own | Full |
|---|---:|---:|---:|
| `testgen/system_support.rs` | 1,355 | 0.9% | 98.7% |
| `emitter/workers.rs` | 1,320 | 0.0% | 98.7% |
| `emitter/workers_entry/http.rs` | 1,251 | 0.0% | 97.8% |
| `emitter/emit/agent_state.rs` | 1,138 | 0.5% | 98.9% |
| `testgen/test_module.rs` | 1,136 | 4.5% | 98.4% |
| `emitter/emit/websocket.rs` | 995 | 3.7% | 99.2% |
| `testgen/test_deps.rs` | 868 | 1.6% | 97.2% |
| `testgen/test_cases.rs` | 822 | 0.0% | 98.2% |

The cause is structural. These emitters take a checked, multi-unit project. The crate's own test
helper compiles one file, and `bynk-emit` no longer depends on `bynk-driver`, which builds projects
(1B.2b). So their node-level tests live in `bynk-tests` (the `*_nodes.rs` and `*_pipeline.rs`
files), where they count towards full and not own. Moving them needs a project harness inside
`bynk-emit`, as October's R3 built for `bynk-check`.

**This is a trade, not a defect.** The code is exercised, and by assertions on real programs. What is
missing is a fast test beside the code that names the decision.

## 3. Is own coverage cheap enough to gate? No

| Measure | Cost here |
|---|---|
| Own coverage | an instrumented build of the library tests (3.5 minutes) and a 35-second run |
| Full coverage | an instrumented build of every test (4.6 minutes) and an 18-minute run |
| Own-unit-test density | about a second, with no build of the product |

Own coverage would add a second build of the workspace, with different flags, to every pull request.
So 3.4 gates **density**: test functions under a crate's `src/` per 1,000 production lines. The
floors are in `xtask/unit-test-floors.txt`, each set 5% under today's reading, and
`cargo xtask unit-test-floors` prints the readings.

| Crate | Density at v0.639.1 (17 November) | Today | Floor |
|---|---:|---:|---:|
| `bynk` | 17.9 | 22.1 | 20.9 |
| `bynk-check` | 6.8 | 8.0 | 7.6 |
| `bynk-driver` | 9.4 | 16.3 | 15.4 |
| `bynk-emit` | 5.0 | 5.8 | 5.5 |
| `bynk-fmt` | 19.0 | 20.6 | 19.5 |
| `bynk-ide` | 19.1 | 21.9 | 20.8 |
| `bynk-lsp` | 19.0 | 19.1 | 18.1 |
| `bynk-model` | 10.4 | 15.8 | 15.0 |
| `bynk-project` | 17.1 | 17.1 | 16.2 |
| `bynk-registry-core` | 8.1 | 9.7 | 9.2 |
| `bynk-std` | 11.8 | 11.4 | 10.8 |
| `bynk-strip` | 43.5 | 42.6 | 40.4 |
| `bynk-syntax` | 7.4 | 7.6 | 7.2 |
| `bynk-ts` | 28.7 | 32.2 | 30.5 |
| `bynk-wasm` | 46.2 | 44.4 | 42.1 |

The November column was read with a script that counts the same things and agrees with the gate to
within about one test per 1,000 lines where both were run. The track's §8 gives `bynk-emit` 7.1 at
v0.639.1, which used another definition; read this way it was 5.0.

A density floor stops a crate getting worse. It says nothing about which code the tests reach, so it
is no reason to skip the next measurement like this one.

## 4. How far the corpus can be thinned

Slice 3.3 compared all 2,406 negative fixtures with every unit test that asserts the same
diagnostic code. It retired 24. The low number is a finding:

- **1,580** fixtures assert codes that no unit test names.
- **Parse and lex fixtures cannot be retired on a unit test alone.** The tree-sitter conformance
  suite uses each one to check that the grammar rejects the source too.
- **A fixture whose diagnostic carries a fix** also feeds the gate that applies the fix and checks the result.
- Most of the rest are siblings of a unit test's program, not copies: another position for the same
  mistake, which is what a negative corpus is for.

So the corpus is large, but it is not largely duplicated.

## 5. Recommendation

One piece of follow-up is worth having, after 1.0: a project harness for `bynk-emit`'s own tests, then a move
of the `*_nodes.rs` tests from `bynk-tests` into the crate. That would raise its own coverage
without writing a new assertion. Nothing here blocks 1.0.
