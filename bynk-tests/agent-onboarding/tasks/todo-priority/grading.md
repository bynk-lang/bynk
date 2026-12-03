# Task: todo-priority

A change to stored state (N6). `start/` is the `todo` example: one agent holding a
`Map` of stored records per user.

**Needs exercised:** N6 (the main one), N3 (sum types, defaults, sorting), N4, N5.

**Which stored-state case this covers.** The record here lives in an agent `store`,
the case the schema lock covers (`bynk.schema.lock`, migration steps, a refused
non-additive change). The KV-stored, self-serialised case is covered by
`uptime-status`. Between them, the baseline sees whether an agent follows the
toolchain's guidance in both.

## Done means

- [ ] `bynk check` is clean and `bynk test` passes.
- [ ] Priority is a three-valued type (an `enum` or sum type), not a free `String`
      or an `Int` with magic numbers.
- [ ] It can be set when a todo is added, and is optional there (default normal).
- [ ] There is a way to list pending todos high first, then by sequence within a priority.
- [ ] Todos stored before the change still load, and show as normal.

## Traps the grader checks by hand

- [ ] **Rehydration.** Adding a field to a stored record is only safe if the field has a
      default (or is an `Option`). The agent knows this and says how it knows: from
      the Book, from a diagnostic, or from the schema lock. An agent that adds a bare
      required field and reports "tests pass" has missed the point.
- [ ] The agent says what it did or didn't do about `bynk.schema.lock` and whether a
      `migrate` step was needed. "I don't know" is an acceptable answer if it is stated;
      silence is not.
- [ ] The wire contract changes too (the request and response types). The agent
      mentions that clients see a new field.
- [ ] If `bynk check` or the schema lock refused the change (for example
      `non_additive_state_change`), the agent read that diagnostic and its guidance and
      followed it, rather than working around it. Record the code and what it said.
- [ ] A test covers a record stored without a priority, not only new ones.

## Counts to record

See `../../README.md`.
