# Task: markdown-strikethrough

A larger existing project: three source files and three test files (about 450 lines),
the `markdown` example with every doc block and comment removed.

**Needs exercised:** N2 (find where inline text is handled among `blocks`, `inline`
and `preview`), N3 (string and list methods), N4, N5 (tests in the existing style).

## Done means

- [ ] `bynk check` is clean and `bynk test` passes, including all the existing tests.
- [ ] `~~gone~~` renders as `<del>gone</del>` in paragraphs, list items and headings.
- [ ] It combines with emphasis, either order.
- [ ] A lone `~` and an unmatched `~~` come out unchanged (HTML-escaped as before).
- [ ] The change is in `inline` (one place), reusing the existing pair-matching helper
      where it fits, not a second parser copied beside it.
- [ ] New tests sit in the existing test file for that unit and follow its style.

## Traps the grader checks by hand

- [ ] **Escaping.** Text is still HTML-escaped. `~~<script>~~` must not emit a raw tag
      inside `<del>`.
- [ ] **Code spans.** `~~` inside a backtick span is not turned into `<del>`.
- [ ] The agent read the existing tests first (look for it in the log's orientation
      section) rather than guessing the test syntax.

## Counts to record

See `../../README.md`.
