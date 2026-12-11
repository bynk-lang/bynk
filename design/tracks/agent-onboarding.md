# Agent onboarding — working in a Bynk project with no prior knowledge

- **Status:** Settling (under review). The maintainer ruled the draft's §10 questions on
  3 December 2026 (§5.1); this doc closes the four that remained (§5.2:
  D1–D4). Spine issue: #4990, which carries the live slice status.
- **Realises:** [ADR 0633](../decisions/0633-book-from-the-installed-toolchain.md)
  (the Book comes from the installed toolchain) and
  [ADR 0637](../decisions/0637-bynk-mcp.md) (`bynk mcp`: read-only, and a tool
  contract shared with the VS Code tools), extended from "the answers exist" to
  "an agent finds them". Also builds on #4123 (`bynk check --format json`).
- **Posture:** Feature track per
  [ADR 0076](../decisions/0076-feature-track-posture.md), run per
  [ADR 0167](../decisions/0167-feature-tracks-run-github-native.md). It
  qualifies on two axes (§1.1).
- **Not slices of this track:** #4991 (the expected type flows into lambda
  bodies) and #4992 (keeping `Option` honest). Both come out of §5.1 Q5 and are
  decided on their own merits as language work.
- **Checked against:** `main` at `7135b15e` (workspace version 0.884.8). The
  friction logs in §2 were taken against the released 0.884.8; every claim
  marked "today" was re-run on a build of `main`.

## 1. The theme

An AI coding agent that opens a Bynk project knows almost nothing reliable about
Bynk. The language is young, pre-1.0, and changes faster than any model's
training data. Whatever the agent "remembers" is either missing or wrong, and its
instinct is to fill the gap with TypeScript, Rust or Scala. This track makes the
toolchain an effective teacher for that agent. It should be able to:

- find out that it is in a Bynk project, and where the truth lives;
- learn the project;
- learn the language at the point of need, in its own words;
- write code that compiles;
- check that the code behaves;
- avoid breaking anything already deployed.

It should do all of this from sources that match the installed `bynk` binary.

The end state, when the track retires: a fresh agent given a typical task in an
existing or new Bynk project finishes it with few wrong guesses. It finds every
answer it needs through the toolchain, and is never sent down a dead end by a
suggestion that doesn't compile. A repeatable benchmark (§9) shows this.

This is about onboarding, not about MCP. `bynk mcp` is one channel; the CLI
(`bynk book`, `bynk explain`, `bynk check`, `bynk eval`) is another, and the
agents in §2 used the CLI more. Both channels sit on the same content: the Book,
the diagnostics and the project model. Most of the work is in that content.

### 1.1 Why a track (the ADR 0076 trigger)

- [x] **Multi-increment.** The work spans the Book bundle and its search, new
  Book content, diagnostic hints and a CI check over them, the scaffold, the MCP
  and CLI surfaces, and a benchmark. No single proposal carries it.
- [x] **Surface not yet settled.** A new CLI group (`bynk ai setup`), new search
  options, a generated `AGENTS.md`, and a ranking policy that changes what
  `bynk book --search` returns for everyone.
- [ ] **Security or safety boundary.** No. The track keeps ADR 0637's read-only
  rule and adds no execution, network or write path to `bynk mcp` (§7). The one
  file-writing command, `bynk ai setup`, is user-invoked and won't overwrite
  without `--force`.

## 2. What an agent actually needs: evidence

On 3 December 2026 two fresh agents (Claude Sonnet, told to assume no Bynk
knowledge) were each given a task. Their only tools were the released `bynk`
0.884.8, with its embedded Book, and `bynk mcp`. They had no repository, no
website and no internet. Each kept a friction log.

- **Existing project.** Extend the `uptime-monitor` example, with its explanatory
  comments stripped so that it reads like ordinary code. The agent had to time
  each probe, add `GET /status` for every target, warn on a change from healthy
  to unhealthy, and test the pure logic.
- **New project.** Build a polling service. Each poll's state is held durably in
  an agent, input is validated with 400 responses, an event fires at the 100th
  vote, a separate context subscribes to it, and the service has tests.

Both agents finished: `check` was clean and the tests passed. The
existing-project agent needed about 6 check cycles, hit 7 errors and made 12
lookups. The new-project agent needed about 12 cycles, hit 17 errors and made 12
lookups. The logs point to six needs. Under each need, **Today** describes the
current state, with every specific claim checked by hand.

### N1. Know it is Bynk, and where the truth is

The agent has to learn, before it writes anything, that its memory is unreliable
and which tools hold the answers.

**Today:**
- `bynk mcp` sends good `instructions` at `initialize`, but only once a user has
  configured it.
- `bynk new` scaffolds a project with no `AGENTS.md`, no MCP configuration, and
  no pointer to `bynk book` or `bynk explain`. Its closing message names only
  `bynk test`, `bynk dev` and `bynk doctor` (`bynk/src/new.rs`,
  `next_steps_message`).
- Every MCP tool description repeats the same "young language" preamble (the
  `tool()` helper in `bynk/src/mcp/tools.rs` prepends it), which the new-project
  agent called noise.
- Neither agent called `bynk_describe_symbol`, `bynk_get_architecture`,
  `bynk_get_wire_contract` or `bynk_explain_diagnostic`. The `instructions` text
  does already name the first three and says to use them "to learn a project
  before changing it"; what it doesn't say is *when* each earns its call.

### N2. Learn the project

**Today:** both projects were small, so `cat` was enough, and the architecture
tool went unused. This need grows with project size, and the probes don't test
it. The existing tools probably cover it. What's missing is a reason to use them.

### N3. Learn the language at the point of need, in the agent's own words

This was the biggest cost. Agents ask "how do I get the current time?", not
"Instant". **Today:**

- The embedded Book is about 4.7 MB (4,670,774 bytes for a release-shaped build
  of `main`: the Book, the Reference, and the diagnostic index that
  `build-diagnostics-index.mjs` assembles first). Search ranks by matching words.
  The Reference sidebar is bundled whole, and that includes 96 release-note pages
  (about 945 KB, a fifth of the bundle). Each release note is one long section,
  so it can match a query's words many times over.
  - "current time" returns three release notes (v0.97.0, v0.492.1, v0.290.0), a
    cost table from "Bynk compared to the alternatives", and the `vscode-bynk`
    feature list.
  - "Kv list keys" returns three release notes in its top five.
  - "test case expect" puts fault, snapshot and refused-commit assertions ahead of
    a plain `expect`.
- A query in Bynk's own vocabulary works well ("Instant now" finds the `Instant`
  section), but a newcomer doesn't know that vocabulary.
- Each result set runs to about 100–150 lines and 8–9 KB (five excerpts of up to
  1,800 characters), and there is no "titles first" mode.
- **Bynk by Example** (`site/src/content/docs/by-example/`) is exactly the
  problem-first, compiled corpus agents need. However:
  - `build-llms-full.mjs` bundles only the `book` and `reference` sidebars, so
    the toolchain doesn't ship it;
  - it has only six snippets, beside ten whole-project pages.
- Questions the agents could not answer, or answered only by luck:
  - the import for the built-in `Clock`: a search for "Clock" found the Book's
    own `capability Clock` example (`anatomy-of-a-service.md`), a *user-defined*
    capability, not the first-party one. `Clock` has no heading of its own in
    `reference/bynk-capabilities.md`; its row sits in a table under "The portable
    surface — `bynk`";
  - conditionally running an effect;
  - typing a bare `None`;
  - repeating something N times, or building a range (`List` has no `range`: its
    only static is `empty`);
  - reading an agent's own key: it's `self.<key>`, documented in
    `reference/agents.md`, but neither search found it ("agent key self" returns
    other sections, today and with every change in §5.2);
  - driving a route with a path parameter from a test;
  - where `consumes` goes in a test file;
  - giving a list a length constraint in a refined type (not possible today:
    length predicates are `String`-only until
    [`collection-length-refinements.md`](collection-length-refinements.md)
    ships);
  - whether a decoded record can default a new field (`reference/wire-format.md`
    says it can, and the agent didn't find it).
- A reference card for the built-in capabilities, listing every operation on
  `Clock`, `Logger`, `Kv` and `Fetch` with its signature, doesn't exist in any
  compact form.

### N4. Write code that compiles: diagnostics are the main teacher

Both agents called the diagnostics excellent and fixed most errors in one
attempt. Examples were `non_zeroable_state_field`, `record_pattern_without_rest`,
`inconsistent_commons_name`, `store.unknown_op`, and `method_not_found` with its
list of every available method. The friction came from a handful of hints that
point the wrong way. **Today**, re-run on `main`:

| Code | What the agent wrote | What the hint says | What works |
|---|---|---|---|
| `bynk.parse.bare_expression_statement` | `if verbose { do Logger.info("hi") }` as a statement. The Book (`understand-the-capability-model.md`) shows this as the one-armed form. | "bind it: `let _ = if verbose { …`; use `let _ <- ` instead if the value is an effect to run". The parser can't see types and decides by name (`looks_effectful`: a call rooted at a capital-letter name, or `.update`), so an `if` always gets the pure form. The `let _ =` fix is `MaybeIncorrect` (#3537) because on an `Effect` it silently stops the effect running; the `let _ <-` variant gives `bind_on_non_effect`. | `do if c { … } else { Effect.pure(()) }` |
| `bynk.resolve.unknown_name` | `id`, an agent's `key id`, inside a handler | "only parameters, `let` bindings, and functions declared in this commons are in scope". The unit is a context, not a commons, and the hint doesn't mention keys. The note is written at two sites (`checker/expressions.rs`, `resolver.rs`). | `self.id` |
| `bynk.test.service_unknown_route` | `api.GET("/polls/nope")` | "the path must match a declared route". It doesn't say how a path parameter is passed. | `api.GET("/polls/:id", "nope")` |
| `bynk.parse.expected_unit_header` (after "add `consumes …` to this file") | `consumes` as the first line of a test file | "every `.bynk` file begins with either a `commons`, `context`, or `suite` declaration" | `consumes` after the `suite` header (the examples' tests do this; inside the braces for a braced suite) |
| `bynk.types.cannot_infer_option_type_param` | `None` in a lambda's match arm, inside `xs.map(…)` | Suggests `let x: Option[T] = None`, which works, but the agent wanted an inline form, and none exists | Only that `let` (or a helper `fn` with a declared return type). See #4991 |

One of these is a disagreement between the Book and the compiler: the documented
one-armed `if` is refused in statement position.

### N5. Check that the code behaves, not just that it type-checks

Both agents stopped once `check` was clean and the pure logic had tests. Neither
drove a handler from a test, and neither ran `bynk dev`. The existing-project
agent wrote that it "didn't dig" for how to test a cron handler with stubs.
Bynk's test suites can do exactly that, so the gap is knowing about it, not a
missing capability. `bynk test` ran fine from the shell, so the logs show no need
for test execution inside MCP. A clean `bynk check` also prints nothing at all,
so a first-time reader can't tell it ran.

### N6. Don't break what is already deployed

The existing-project agent added a field to a record stored as JSON in KV. It
correctly suspected that old records might no longer decode, but couldn't find
out, and shipped with a caveat. The wire format says a missing field decodes as
its default when it has one, so `durationMs: Int = 0` was a one-line fix. Bynk
also has a schema lock (`bynk.schema.lock`), `replaces`, and agent-state
rehydration rules. An agent changing an existing project needs to be told which
changes are breaking (stored state, wire contracts, events), and the safe way to
make each.

### What the evidence does not support

- **Structured diagnostics.** `bynk check --format json|ndjson` already returns
  the code, range, notes and fixes (#4123). Agents read the rich text without
  trouble.
- **Emitted TypeScript inspection.** No agent wanted it.
- **Test execution inside MCP.** No agent needed it; the shell was enough.
- **Version pinning.** ADR 0633 already pins the Book to the binary.

The one remaining gap is a crates.io or source install, which ships no Book.

**Limits of this evidence.** It comes from two runs, one model, and two small
tasks. It is a starting point; §9 turns it into a repeatable benchmark.

## 3. Goals and non-goals

### Goals

1. An agent learns that it's in a Bynk project, and where the truth lives, from
   the project itself (N1).
2. A question in plain words reaches a compiled answer in one lookup (N3).
3. Every machine-suggested fix in a diagnostic compiles when applied (N4).
4. The common "how do I…" tasks and the idioms that differ from TypeScript each
   have a compiled, searchable recipe (N3, N5, N6).
5. A repeatable benchmark measures all of the above per release (§9).

### Non-goals

- **No separate documentation source for agents.** Recipes and cards are Book
  pages, extracted into the embedded bundle; humans get them too. A parallel
  `docs/agent/` would drift.
- **No new execution or write tools in `bynk mcp` in this track.** ADR 0637's
  read-only rule stands. If the benchmark later shows a need, that is a new
  proposal with its own ADR.
- **No vendor-specific agent files.** The track uses one cross-tool convention
  (`AGENTS.md`), plus MCP configuration where the user opts in; it doesn't add a
  `CLAUDE.md`, `.cursorrules` and so on.
- **No language changes justified only by agents.** Where the evidence suggests
  one (a one-armed `if` as a statement, `List.range`, inline `None` typing), the
  track files it as an ordinary language proposal, which is decided on its merits
  for every user.
- **No re-implementing the compiler.** The tools stay thin layers over
  `bynk-ide`, `bynk-check` and the Book.

## 4. Design

### 4.1 Discovery: from the project to the tools (N1)

- **A generated `AGENTS.md`.** `bynk new` writes it into every new project and
  `bynk ai setup` into an existing one (§5.1 Q1). It is generated from the
  toolchain and stamped with its version, in a marked block (§5.2 D3 has the
  text and the overwrite rules). It is about 30 lines, every one actionable.
- **MCP configuration (opt-in).** `bynk ai setup --client <name>` writes the
  project-level MCP configuration for the clients the tooling docs already cover
  (§5.1 Q2).
- **Tool descriptions.** State the "young language" preamble once, in the server
  `instructions`, instead of repeating it in every tool description. The
  `instructions` already name `bynk_get_architecture` and
  `bynk_get_wire_contract`; add *when*: architecture first, to orient in an
  unfamiliar project, and the wire contract before changing a route or a boundary
  type.
- **`bynk check` on success.** Print one line, such as
  `✓ checked 3 files, no problems`, in rich format only. The `short`, `json` and
  `ndjson` formats are unchanged.

### 4.2 Search that answers task questions (N3)

All of this lives in the ranking code in `bynk::book` (ADR 0633), so
`bynk book --search` and `bynk_search_book` change together. The settled choices
are in §5.2 D1 and D2; in outline:

- **Bundle Bynk by Example,** with its recipes (§4.3) as a new top tier.
- **Tiers, not a strict order.** Recipes are boosted; the specification and the
  diagnostic index are demoted; release notes are excluded unless asked for.
- **Aliases.** A hand-kept table pins a plain-word phrase to the Book section
  that answers it, for the questions the Book answers but doesn't word the way
  an agent does.
- **Titles first.** `detail: "titles"` and `section` (§5.1 Q3, with section
  identifiers in D1).
- **Source and crate installs.** When no Book is bundled, say so in `bynk mcp`'s
  `instructions` too, not only in a search result.

### 4.3 Recipes and reference cards (N3, N5, N6)

- **Recipes.** New pages under Bynk by Example (form and gating in §5.2 D4). Each
  is a single compiled snippet with the task as its title, plus a line or two on
  why it is written that way. The seed list comes straight from the probe gaps:
  - run an effect only when a condition holds;
  - read an agent's own key;
  - repeat N times, or build a range (to be written only with an idiom that
    compiles; if none reads well, the missing `List.range` becomes a language
    proposal and the recipe waits);
  - give `None` (or an empty list) a type;
  - time an operation with `Clock`;
  - read many items from KV;
  - an agent, plus routes with `:id`, plus an event, plus a subscriber context:
    the skeleton most services need;
  - test a route with path parameters;
  - test a cron handler or an event subscriber with stubs;
  - where `consumes` goes in a test;
  - absence versus failure, and states as a sum type, not `Option` fields (the
    teaching half of §5.1 Q5);
  - **change a stored or wire type safely**: field defaults, `replaces`, the
    schema lock, and what `bynk check` will and won't catch (§5.1 Q6).

  And one seed that is **blocked on #3806** (length predicates beyond `String`):
  "constrain a list's length in a refined type". It stays on the list, with a
  pointer to
  [`collection-length-refinements.md`](collection-length-refinements.md), and is
  written when that track's first slice ships; it cannot compile before.
- **"Coming from TypeScript" pairs.** Extend
  `book/introduction/coming-from-typescript.md` with short wrong-versus-right
  pairs for the guesses the probes made: `if` without `else` around effects,
  `mapIndexed`, `x as T` or `(x: T)` ascription, `fail(…)` in tests, and
  `consumes` placement. The wrong half is a ```` ```bynk,fail=<code> ```` block,
  so the gate checks that it really fails with the code the page names.
- **Capability cards.** `bynk_describe_symbol` and `bynk explain <Name>` (§5.1
  Q4) resolve a first-party name such as `Clock`, `Logger`, `Kv` or `Fetch`. They
  return its operations with signatures and the `consumes` line that imports it,
  generated from the same registry the checker uses, so they can't drift. This
  also folds in ADR 0637's known gap: hover-only cases such as `store`
  operations return nothing today, until the hover ladder moves into `bynk-ide`.
  Today `bynk explain Clock` exits non-zero with "`Clock` is not a diagnostic code
  the compiler emits". Diagnostic codes are always lowercase `bynk.<group>.<name>`,
  so a capitalised name is unambiguous.

### 4.4 Diagnostic hints that compile (N4)

- **Fix the five hints in §2 N4** and settle the Book-versus-compiler
  disagreement over the one-armed `if`. Either the compiler accepts the
  documented statement form, which is a language proposal, or the Book changes.
  Where a hint is written at more than one site (`unknown_name`), fix every site.
- **Hints that compile, enforced.** Every machine-applicable fix (`fixes` in the
  JSON output) is applied to its negative fixture and rechecked in CI. The
  diagnostic it targets must go away, and no new error may appear. Free-text
  notes that contain code (backticked snippets) are tested the same way where
  they can be. This makes "the compiler sent me down a dead end" a test failure
  rather than a field report. A `MaybeIncorrect` fix is checked only for "no new
  error", since by definition it may change meaning.
- **Context-aware wording.** Inside an agent, `unknown_name` mentions
  `self.<key>` and the store fields; in a context it doesn't say "commons".

**S3 outcome (#5301).** The gate is `bynk-tests/tests/integration/fix_gate.rs`, run inside
`e2e::negative_fixtures` (so in `cargo xtask ci`, in the job that runs the negative fixtures), which has
already compiled each fixture: only a fixture with a fix is compiled again. Of ~2,260 negative fixtures,
145 carry a fix.

- **Machine-applicable fixes** are applied as `bynk check --fix` applies them (the shared
  `bynk_syntax::fix::select`, in passes to a fixpoint, as `check --fix` does, so a cascade is allowed only
  where the next pass fixes it). For every diagnostic code, the errors after must be no more than those
  before less the fixes taken: the targeted diagnostic is gone and no error is new.
- **`MaybeIncorrect` fixes** are never taken by a batch, so each is applied alone and must add no error. So is a machine-applicable suggestion a batch does not take (a diagnostic that offers a choice of several, or a fix that would delete a `//` comment), since the editor still offers it.
- **Free-text snippets.** The code a note or help quotes in backticks is classified and the tested
  classes must parse: a whole declaration (`capability Mail = Email`), an annotation (`@limit(100)`) and a
  whole `let` or `do` statement. These are about 100 of ~2,250 distinct quoted snippets. **Not tested, by
  class:** a name, keyword, path, flag or command (~1,590, nothing to parse), a snippet with a placeholder
  (`…`, `<name>`, ~240, the author fills it in), and an expression, pattern, type or fragment (~315, which
  cannot be placed at the failing site mechanically). The census is printed by the test. Placing a
  free-text snippet at its site and rechecking, as the fix gate does for fixes, needs a per-note
  placement rule and is not done.
- **Found, listed** (`fix_gate::ALLOWED`, a counted list keyed on fixture, kind and diagnostic code
  that can only shrink, seven entries): the `consumes` fix that clashes with a name already in scope
  (B: `type_not_selected`); the parser's `let _ =` fix, offered for an effectful `if` or `match`
  because it cannot see types (C); and two `MaybeIncorrect` choices that are wrong by design
  (`ambiguous_name`, `refined_pattern_is_range`). Two more were fixed: the `given` fixes that renamed a
  binding but not the body's uses (A: `kind_needs_parameter`, `shared_as_parameter`, #5307: each now
  renames the uses in the same suggestion), and `unused_capability` firing, with a fix that broke the
  body, for a `given` that names a consumed context's service seam (D, #5310: it is no longer reported
  for an entry the body names).
- **Context-aware `unknown_name`:** S2 (#4996) already made both sites say "this unit" rather than
  "this commons" and added the `self.<key>` note for an agent's `key`. Store fields are bare names in a
  handler, so there is nothing to add for them.

**S4 outcome (#5334).** What shipped differs from the text above in three places, each for a reason the
build found:

- **The recipe weight is 1.2, not 1.5.** With the first real recipe in the bundle, `Time an operation
  with Clock` outranked `Types › Instant` for "Instant now", the golden set's known-good vocabulary
  query (the exact case D1 warns of: a recipe stuffed with a term beating the page that defines it). At
  1.2 every golden answer holds and every recipe task phrase still reaches its recipe in the top three
  (`book_golden`). The weight stays a starting value to re-tune as recipes accumulate; the golden set is what
  catches a regression.
- **The alias table is checked in Rust, not in `check-book-aliases.mjs`.** `bynk/tests/book_golden.rs`
  already builds the bundle with `node` and `BYNK_REQUIRE_BOOK=1` makes a missing build a failure in the
  system-tier job, and it uses `book.rs`'s own id rule, so the check cannot disagree with `bynk book
  --section` about what an id is (a Node copy of the slug rule could). It fails an entry whose section is not in
  the bundle, a phrase claimed twice, a phrase that is not lower-case plain words, and an alias phrase that
  does not lead with its section. The recipe checks (a phrase claimed by two recipes or by an alias; the
  front matter) are in `bynk-tests/tests/integration/recipes.rs`, which needs neither `node` nor the bundle.
- **A recipe's suite is run, not anchored.** D4 had a testing recipe name an `anchor:` suite in
  `examples/` and compared text. `recipes.rs` instead writes a recipe's units (its ` ```bynk ` blocks that
  open `context` or `commons`) and its suites (` ```bynk,fragment ` blocks that open `suite`) out as a
  project and runs `bynk test`, so the test code on the page is code that passes, with no example project to
  keep in step and no text comparison to drift. The `anchor` front-matter field is gone.
- **A recipe the Book already answers is not forced to the top.** Two queries (`test cron handler`,
  `change stored record field safely`) now rank their reference sections second and third behind the new
  recipes, as the golden file's own notes recorded; and a task phrase the Book owns under its own words
  (`rename a field`, `state machine`, `option or result`) was dropped from a recipe rather than made to win:
  `a_recipes_task_phrases_find_the_recipe` is what found each. Where an alias and a recipe both claimed a
  phrase, the recipe keeps it and the alias loses it (D2: an alias is for an answer the Book has under
  other words).
- **`doc_surfaces()` scans `by-example/recipes/`**, as D4 said, so each recipe's blocks compile like the
  Book's; a "don't write this" half is a `bynk,fail=<code>` block.

### 4.5 Verification (N5)

Fix this with content, not new tools. Add a recipe for each kind of entry point,
showing a suite that drives it with stubs (HTTP, cron, event, queue). Add one line
to the generated `AGENTS.md` and the MCP `instructions`: "a clean `check` only
proves the types; drive each handler you changed from a test". `bynk test` stays
a CLI command.

### 4.6 Change safety for existing projects (N6)

In this track: the recipe in §4.3, a line in `AGENTS.md`, and a sentence in the
wire-contract tool's description. There is no separate change-safety track (§5.1
Q6).

## 5. Decisions

### 5.1 Settled by the maintainer (3 December 2026)

1. **The command is `bynk ai setup`.** "ai" can't be confused with Bynk's
   `agent`. `bynk new` writes `AGENTS.md` by default (`--no-agents-md` skips it).
   `bynk ai setup` writes it into an existing project, refuses to overwrite
   without `--force`, and prints what it adds.
2. **MCP configuration is never written by default; `--client <name>` writes
   one.** Only the clients documented in `reference/tooling/bynk-mcp.md` are
   supported: `claude-code` (`.mcp.json`), `vscode` (`.vscode/mcp.json`) and
   `cursor` (`.cursor/mcp.json`). It writes project-level files only; user-level
   configuration (Claude Desktop, Codex) gets printed instructions instead. An
   MCP entry makes a client start a process, so it is always the user's explicit
   choice.
3. **Titles-first search uses options on `bynk_search_book`:**
   `detail: "titles"` and `section: "<id>"`. Additive fields under ADR 0637; the
   VS Code tool and `bynk book --search` take the same options.
4. **Capability cards on the CLI come from `bynk explain`** (`bynk explain
   Clock`, `bynk explain Kv.put`).
5. **Typing `None` without letting it become Bynk's `null`: a three-way split.**
   - **Inference.** One language proposal: the expected type flows into lambda
     bodies (#4991). No `None[T]`, and no expression ascription just for `None`.
   - **Meaning.** A design note, "Keeping `Option` honest" (#4992): a warning on
     arms that discard an error into `None`; an audit of the boundary rules that
     can turn a swallowed failure into a quiet `404`; a review of
     `Cell[Option[_]]` lifecycle fields in the design notes.
   - **Teaching.** This track's recipes and "Coming from TypeScript" pairs:
     absence versus failure, states as sum types, and `x?: T` / `| null`.
6. **No change-safety track.** The schema lock already makes `check` and `build`
   catch the breaking changes the language can see: agent stored state (with
   migration steps), non-additive event changes, and cross-context contracts (the
   accepts lock). Data a program serialises itself (for example `Json.encode`
   into KV) is out of the toolchain's sight by design. The §4.3 recipe says what
   the lock covers, that self-serialised data is the author's responsibility, and
   that a field default (`durationMs: Int = 0`) keeps old records decoding.
   Revisit only if the benchmark shows agents still breaking stored data.
7. **The benchmark lives in `bynk-tests/agent-onboarding/`:** task prompts, a
   start-state project per task, and a grading checklist. It is run by hand from a
   Claude Code session against a released binary, three runs per task, using
   medians. Each run's counts go on the spine as a comment with the friction logs
   attached. Nothing runs in CI, and no results are committed.

#### 5.1.1 `None` is not `null`: the evidence behind Q5

**What makes `null` harmful, and where Bynk stands today:**

| Harm | Bynk today |
|---|---|
| Every type silently includes it | No. `None` is only ever an `Option[T]`, and `check_none` refuses an untyped one |
| It can be used without checking | No. `Option`'s methods are `map`, `andThen`, `getOrElse`, `isSome`, `isNone`, `orElse`, `filter` and `okOr`. There is no `unwrap`, so extracting a value means handling `None` |
| It says nothing about *why* a value is absent | **Yes, by use.** An `Err(_) => None` arm turns a failure into an absence |
| It stands in for "not set yet" state | **Possible.** `Cell[Option[T]] = None` lifecycle fields (the design notes' own examples) instead of a sum type of states |

**Seen in the probe.** The existing-project agent hit
`cannot_infer_option_type_param` and worked around it with a helper
(`decodeStored`) that maps `Json.decode`'s `Err(_)` to `None`. Its `GET /status`
then silently drops corrupt records. The original code answered
`ServerError("stored status is corrupt")`. The inference friction pushed the
agent into exactly the null-like pattern. That is why the split keeps inference
(#4991) and meaning (#4992) apart: easing the first without the second would
make the null-like pattern cheaper still.

### 5.2 Closed in this PR

Each decision gives the recommendation, why, and the alternatives rejected. The
code each rests on was read, and the ranking was prototyped on the real bundle
(a port of `bynk::book::search`, checked to give the same top results as the
binary for the baseline queries).

#### D1. The search tiers, and how the ranking implements them

**What the ranking does today** (`bynk/src/book.rs`, `search`). A section is one
heading's text. For each query word: each occurrence in the heading trail counts
6 (at most two), each in the body counts 1 (at most five). The sum is multiplied
by the square of the fraction of query words present, and a verbatim multi-word
phrase in the heading or body adds 10. Ties keep reading order. There is no
notion of where a section comes from: only its URL says whether it is Book,
Reference or a release note.

**Decision.** Tiers are weights on that score, derived from the section's page
URL, plus one exclusion and one pin rule. Nothing about the bundle format
changes for tiers.

| Tier | URL prefix | Rule |
|---|---|---|
| Recipes | `/by-example/recipes/` | score × 1.2 |
| Everything else in the Book and Reference | `/book/`, `/reference/`, `/by-example/` (guides, tutorials, concepts, reference, tooling, the rest of by-example; the longest matching prefix wins, so the rows around it override it) | score × 1.0 |
| Specification and diagnostic index | `/reference/spec/`, `/reference/diagnostics/` | score × 0.7 |
| Release notes | `/reference/releases/` | excluded, unless `releases: true` |

- **`releases` opt-in.** `releases: true` on `bynk_search_book`; `--releases` on
  `bynk book --search`. For "when did X change?" questions. An excluded section
  never appears even when it is the only match.
- **Alias pins** (D2) are applied after scoring: pinned sections come first
  (at most two), and the remaining slots are filled from the ranked list.
- **Titles first** (settled in §5.1 Q3): `detail: "full"` stays the default, so
  existing prompts keep their behaviour; `detail: "titles"` returns up to ten
  ranked lines of `n. Page › Heading — <section id> — first sentence`, about ten
  lines against today's 100–150. `--detail <full|titles>` on the CLI.
- **`section`.** The Book's sections have no identifier today (`parse` drops
  `{#anchor}`). A section's id is `<page path>#<slug>`, for example
  `reference/agents#erasing-an-instance`. The slug is the site's anchor: an
  explicit `{#anchor}` wins, otherwise the heading text slugged as Starlight does,
  with a `-1`, `-2` suffix for a heading repeated on a page. `section` returns that
  section and its sub-headings, capped at `MAX_CHARS` with the usual note.
  `section` replaces `query` (so `query` stops being required, which only widens
  what is accepted under ADR 0637); `--section <ID>` on the CLI. A call with
  neither `query` nor `section` is an error that says so. A call with both is
  refused (one lookup per call), as `--section` with `--search` is on the CLI. An
  unknown id is an error that suggests a `detail: "titles"` search.
- **Where it lives.** `tier(url)` and the ids in `book.rs`; `parse` keeps the
  anchor. `TREES` and `page_url` gain `by-example`.

**Why weights and not a strict order.** The draft ordered recipes, how-to guides,
reference, concepts, specification. On the real bundle that order is not
supported by the evidence. A "how-to" boost of ×1.25 on `/book/guides/` and
`/book/tutorials/` makes "refined types" return the tutorial section "Opaque
types, in one minute" above `Type system › Refined types`, a worse answer for a
query in the Book's own vocabulary. Guides, tutorials, concepts and reference
are all valid homes for an answer; the real loss is at the two ends. Recipes
should win a near-tie (they are the compiled, task-shaped answer), and the
specification and diagnostic index should lose one (they repeat the Reference in
normative prose: 408 sections, and they surface for "loop repeat n times" and
"agent key self").

**What this fixes, and what it doesn't** (prototype, top five, before → after):

Top three, as `Page › Heading` (a port of `bynk::book::search` on the release-shaped
bundle; the "before" rows match the binary's own output):

| Query | Before (today) | After (releases off, recipes ×1.5 as first drawn, spec ×0.7) |
|---|---|---|
| "current time" | 1. release note v0.97.0 · 2. Bynk compared to the alternatives › What Bynk costs at run time · 3. release note v0.492.1 | 1. Bynk compared… › What Bynk costs at run time · 2. `vscode-bynk` › Features · 3. Run independent calls… › Keep the calls independent. No release note, but no answer either |
| "Kv list keys" | 1. release note v0.884.5 · 2. First-party `bynk` capabilities › Metadata, expiry and binary values · 3. release note v0.492.1 | 1. First-party `bynk` capabilities › Metadata, expiry and binary values · 2. Capabilities & providers › Capability parameters in a commons · 3. spec §7.3.6 Adapters |
| "agent key self" | 1. Actors › Minting a key · 2. Keywords › Hard keywords · 3. Agents › Erasing an instance | Unchanged. The `key <name>` row of `Agents` is not in the top five |
| "test case expect" | 1. Testing › Claiming a fault · 2. Testing › Snapshotting a value · 3. Testing › Claiming a refused commit | Unchanged. The plain answer is `Test it › Write a test and assert`, which "write a test" returns first |
| "refined types", with the draft's ×1.25 guide boost | 1. spec §6.1.2 Refined types · 2. Coming from TypeScript › The translation table · 3. Type system › Refined types | 1. Model your data with types › Opaque types, in one minute (a worse answer). With ×1.0 on guides: 1. Coming from TypeScript › The translation table · 2. Type system › Refined types · 3. Opaque types, in one minute |

Excluding release notes and demoting the specification removes noise, but the
answers to "current time" and "agent key self" have to be *added*: that is what
the recipes (D4) and aliases (D2) are for. The tiers are the plumbing that lets
them win.

**The numbers are starting values.** The 1.2 (1.5 as first drawn; see the S4 outcome) and 0.7 are fixed in S1 against a
golden query set drawn from S0's task set, and re-tuned there if S0's baseline
says so; the structure (a recipe band, a spec band, an exclusion, pins) is what
is settled.

**Rejected:**
- **A strict tier order** (every recipe above every guide above every reference
  section). A weak recipe hit would bury an exact reference hit: "Instant now"
  must keep returning `Type system › Instant` first.
- **The draft's graded order** with a guide boost (see above: it regresses
  "refined types").
- **Deleting release notes from the bundle.** `bynk book` prints the whole Book,
  and "when did X change?" is a legitimate question; exclusion by default keeps
  the answer one flag away.
- **A semantic or embedding search.** A model or an index is a new dependency and
  a new binary size, results stop being reproducible across versions, and ADR
  0633's whole point is that the answer is the text, ranked by something a reader
  can understand. Aliases and recipes close the same gap deterministically.
- **Stemming or stop-words.** Not needed for what the evidence shows, and it
  changes every ranking at once. Revisit if S0's numbers ask for it.

#### D2. The alias table: its format, and where it lives

**Decision.** A hand-kept, committed file, `site/src/data/book-aliases.json`
(beside `diagnostic-links.json`), an array of entries:

```json
[
  {
    "phrases": ["loop over a list", "for each", "iterate"],
    "section": "reference/types#list-methods"
  },
  {
    "phrases": ["scheduled time", "time of the run"],
    "section": "book/guides/entry-points/cron#get-the-scheduled-time"
  }
]
```

- **Semantics.** Each phrase is lower-case plain words. A query matches an entry
  when the phrase's words appear in the query, consecutively and whole. A match
  *pins* the section with that id (D1's `<page>#<slug>`, so a heading repeated on
  a page is still unambiguous) to the top of the results. An alias points at an
  existing Book or Reference section, never at a recipe (recipes are reached through their own
  `tasks`, D4). At most two pins per query, longest phrase first.
- **How it reaches the binary.** At build time, not search time: `bynk/build.rs`
  copies the file into `OUT_DIR` beside `book.txt`, and `book.rs` embeds it with
  `include_str!`; the search only reads that embedded copy. It is committed, so
  there is no generation step to forget in `release.yml`; a crate tarball with no
  `site/` embeds an empty table, the same as no Book.
- **Pinned to reality.** `site/scripts/check-book-aliases.mjs`, run in the `site`
  CI job beside `build-llms-full.mjs --check`, fails when an entry's section id is not
  in the generated bundle (the same id lookup `section` uses), and when two
  entries claim the same phrase. (The `bynk` crate's own tests run without the
  bundle, so a Rust test would skip silently; the `site` job has the bundle.)
- **Where it fits.** The two entries above are real targets today. "Current
  time" is deliberately not an alias: `Clock` has no heading of its own to pin, so
  that question is answered by the `Clock` recipe's `tasks` (D4), and by the
  capability card once S6 lands. Aliases are for answers the Book already has
  under other words.
- **The hosted fallback.** ADR 0633 already records a second, TypeScript ranking
  in `vscode-bynk` for when `bynk` is unavailable. It does not get tiers, pins or
  titles for free: that is follow-up work in the extension, tracked on the spine,
  and the fallback may lag the toolchain. The fetched `llms-full.txt` also carries
  every release note, so the fallback keeps its current behaviour until it is
  updated.

**Why pins, not query rewriting.** Rewriting "current time" into "Clock Instant
now" and letting the scorer run still depends on word overlap with the page, and
the evidence is that the page doesn't use the words. A pin is deterministic and
testable: it lands on the named section or the check fails.

**Rejected:**
- **Putting the table inside the bundle text** as a trailing marker block. `bynk
  book` prints the bundle verbatim, so the table would read as Book content, and
  `parse` treats an unknown `# Source:` marker as body text of the previous page.
- **Using recipe front matter as the only source.** It covers recipes but not the
  answers the Book already has under other words. Recipes keep their phrases in
  front matter (D4); this file is for the Book's existing sections.
- **TOML or a Rust table.** Either would be embedded the same way, so a synonym
  change needs a `bynk` release in all three. JSON wins because the Node check in
  the `site` job reads it with no parser, next to the bundle, and it sits beside
  the site's other committed data (`diagnostic-links.json`).
- **Query expansion with a synonym list.** Less predictable than a pin, and
  harder to test.

#### D3. The generated `AGENTS.md`

**Decision.** The file is a *managed block*, written between two marker lines and
stamped with the version, so the command can refresh it without touching anything
else in the file. It is a template in the driver (`include_str!`, like the other
`bynk new` templates, so a standing test can render it, check every command it
names exists, and check its length). `{{version}}` is the toolchain version.
Target: about 30 lines (33 here, with the markers). S6 adds one line when
`bynk explain <Name>` can answer for a capability ("a built-in capability such as
`Clock`: `bynk explain Clock`"), so S5 doesn't promise what S5 hasn't shipped.

```markdown
<!-- bynk:agents:start v{{version}}: generated by bynk; `bynk ai setup --force` refreshes this block -->
# Working in this Bynk project

Bynk is young and pre-1.0, and changes between releases. What you remember about
it is probably out of date, or is really TypeScript, Rust or Scala. The toolchain
installed here (v{{version}}) is the source of truth.

## Find out, don't guess
- A language question: `bynk book --search "<the task, in plain words>"`. Add
  `--detail titles` for a short list, then `--section <id>` for one answer.
- An error code (`bynk.…`): `bynk explain <code>`.
- If the `bynk` MCP server is connected, its tools answer the same questions, and
  describe symbols, the architecture and a handler's wire contract.

## Check your work
- After every edit, `bynk check`. It prints one line when the project is clean;
  `--format json` adds each error's machine-applicable fix.
- A clean `check` only proves the types. Run `bynk test`, and drive each handler
  you changed from a test, with stubs for its capabilities.

## Bynk is not TypeScript
- No `null`, no exceptions: absence is `Option`, failure is `Result`.
- `let x <- Cap.op()` binds an effect's result; `do Cap.op()` runs one.
- An agent reads its own key as `self.<key>`.
- A unit's name is its path: `context a.b` is `src/a/b.bynk`. In a test file,
  `consumes` goes after the `suite` line.

## Before changing stored or wire types
Agent state, events and routes are contracts; `bynk check` reports the breaking
changes it can see (`bynk.schema.lock` keeps the history). Give a new field a
default (`field: Int = 0`) so old records still decode. Data you serialise
yourself, such as `Json.encode` into `Kv`, is outside the compiler's sight.
<!-- bynk:agents:end -->
```

- **Overwrite rules** (inside §5.1 Q1). Text outside the markers is never touched,
  by any mode, and the command always prints what it adds. Three cases:
  1. *No `AGENTS.md`* (`bynk new`, or `bynk ai setup`): write the file.
  2. *An `AGENTS.md` with no block* (the user's own file, no markers): refuse and
     print the block it would add; with `--force`, append the block.
  3. *An `AGENTS.md` with a block*: refuse; with `--force`, replace only what is
     between the markers, which also refreshes the version.
- **Length and drift.** The test fails if the rendered block exceeds 40 lines, so
  it stays short enough to read in full. Every command it names is checked
  against the CLI's own help in the same test, which is how a rename can't leave
  `AGENTS.md` pointing at nothing. The lines about `self.<key>` and `consumes`
  placement come from the evidence (§2 N4) and are removed once the matching
  hint teaches them (S2).
- **What it does not say.** No tour of the language, no style rules, nothing the
  Book already says well: its job is to send the agent to the right tool and to
  name the four traps the evidence found most costly. It also doesn't say
  anything that needs MCP, which `bynk new` doesn't configure.

**Rejected:**
- **A longer file** with a language primer. It would be stale by the next release
  and agents read it every session; the Book is the primer, and `bynk book` is
  the lookup.
- **Overwriting the whole file with `--force`.** Many projects already have a
  human-written `AGENTS.md`; replacing it to refresh one block would lose their
  text.
- **No markers, whole-file ownership.** Simpler, but it forces a choice between
  never refreshing and clobbering.
- **Per-vendor files** (`CLAUDE.md`, `.cursorrules`): a non-goal (§3).

#### D4. The recipe front matter, and how it reaches the embedded bundle

**What the code constrains.**
- The compile gate for Book prose (`bynk-tests/tests/integration/doc_examples.rs`)
  scans only `.md` files under `book/` and `reference/`. The by-example pages are
  `.mdx`, so a recipe written like today's by-example pages would be *outside*
  that gate. The snippet gate (`integration/snippets.rs`) compiles every
  `site/src/snippets/**/*.bynk` as the browser playground does
  (`Platform::Browser`). The examples mark a unit that consumes `bynk.cloudflare`
  as Cloudflare-only and not playground-runnable (`Example.astro`), so that gate
  is the wrong home for a `Kv` recipe.
- `doc_examples` handles ```` ```bynk ````, `,fail=<code>`, `,fragment`,
  `,project=<name>` (several units, compiled together) and `,allow=…`. A suite is
  only *parsed* there (the `fragment` wrappers), never run. Suites that run are in
  `examples/*/tests/`, via `example_tests_behaviour`.
- `build-llms-full.mjs` strips front matter, keeping only `title` (`withTitle`).
  It walks the two sidebar JSON files; by-example is in neither, and its
  multi-line `<Example src={[…]} … />` tags make the inliner throw.

**Decision.**
- **Where.** Recipes are plain `.md` pages in
  `site/src/content/docs/by-example/recipes/`. `doc_surfaces()` gains that path and
  `astro.config.mjs` a "Recipes" group beside Snippets and Projects, so the
  existing gate compiles every ```` ```bynk ```` block in them. The change to the
  gate is named in S4 (the slice that adds the first recipes): `doc_surfaces()`
  scans `by-example/recipes/` as well, and each block is compiled exactly as Book
  blocks are today, for the default Workers platform, so a `Kv` or agent recipe
  compiles. Without that change a recipe is not compile-gated, which would defeat
  the point of one. A recipe that
  needs several units uses `,project=<name>`; a "don't write this" half uses
  `,fail=<code>`.
- **Test recipes are anchored.** A recipe about testing (a route, a cron handler,
  an event subscriber) can't be run by `doc_examples`. Its front matter names an
  `anchor:`, an existing suite in `examples/<project>/tests/` that `bynk test`
  already runs in CI, and a small check in S4 asserts the page's ```` ```bynk,fragment ````
  test code appears verbatim (whitespace-insensitive) in that file. Where no
  example has the shape (a queue consumer, say), S4 adds the test to the example
  first.
- **Front matter.**

  ```yaml
  ---
  title: Time an operation with Clock
  description: Read the current instant and measure how long a call took.
  tasks:
    - current time
    - how long did it take
    - elapsed time
    - measure duration
  sidebar:
    order: 4
  ---
  ```

  A test recipe adds `anchor: examples/sessions/tests/sessions.bynk` (the suite its
  test code is checked against); a timing recipe like this one has none.
  `tasks` is three to eight lower-case plain-word phrases, the way an agent would
  ask. The site's collection schema gains the two fields
  (`docsSchema({ extend: … })` in `site/src/content.config.ts`) so a typo or a
  non-list fails the build.
- **Into the bundle.** `build-llms-full.mjs` is extended to (1) walk
  `by-example/recipes/` in `sidebar.order` (and the rest of by-example, §4.2), (2)
  inline the multi-line and multi-file `<Example>` form, and (3) emit each
  recipe's `tasks` as one line under its title, `Also asked as: current time · how
  long did it take · …`. That puts the phrases into the page's first section, so
  the existing word-and-phrase scoring finds them (including by single words, not
  only the whole phrase) and `detail: "titles"` shows them, with no change to
  `book.rs` for recipes beyond the tier.
- **One check.** `check-book-aliases.mjs` (D2) also fails when two recipes claim
  the same task phrase, or a task phrase is also an alias phrase, so one question
  has one answer.

**Why the front matter feeds the text and not the alias file.** The draft had
recipe phrases feed the alias table. Phrases in the body are matched by word
("how long does a request take" still hits a recipe that lists "how long did it
take"); a pin matches only an exact phrase. Recipes get recall from the text;
hand-kept aliases get precision for the answers the Book already has.

**Rejected:**
- **Recipes as `.mdx` with `<Example>`**, like today's by-example pages. They'd
  need the playground gate or a new one; `doc_examples` wouldn't see them; and
  the multi-file embed is the form the inliner can't read.
- **Recipes as `.bynk` files in `site/src/snippets/`.** They'd be compile-gated
  but for the browser platform only, which excludes `Kv`, agents and the rest of
  what the probes needed.
- **A new "compile every fenced block in by-example" gate over `.mdx`.** Larger
  than moving the recipes to `.md`, for no reader benefit.
- **Front matter keywords as hidden metadata only.** Invisible to a reader of
  `bynk book` and to `titles` output, and no better for ranking than text the
  scorer already reads.

## 6. Interaction with existing decisions

- **ADR 0633:** the Book still comes from the installed toolchain and is
  version-matched by construction. Amended in three small ways (a new ADR, §11,
  records them): the bundle gains the by-example tree; `build.rs` embeds a second
  file (the alias table); and the ADR's "about 2 MB" bundle size is long out of
  date (4.7 MB). The ADR's note that the hosted fallback has its own ranking
  becomes more load-bearing (D2).
- **ADR 0637:**
  - the read-only rule is kept;
  - tool changes are additive: `detail`, `section` and `releases` are new
    optional fields, `query` stops being required when `section` is given, and
    first-party names are accepted by `describe_symbol`;
  - the VS Code language-model tools take the same fields.
- **#4123:** unchanged; the JSON `fixes` feed §4.4's CI check.
- **Collection length refinements:** the "constrain a list's length" recipe waits
  for that track's first slice.

## 7. Security and safety

No new execution, network or write paths in `bynk mcp`. `AGENTS.md` and the MCP
configuration are written by the user's own command, never by `bynk mcp`. `bynk
ai setup` doesn't overwrite without `--force`, edits only inside its own markers,
and shows what it adds. An MCP entry makes a client start a process, so
`--client` is the user's explicit choice and writes only project-level files
(§5.1 Q2). Hints that compile can't loosen anything: they only test the
compiler's existing suggestions. Alias pins and recipe text are static and
bundled; nothing is fetched at search time.

## 8. Candidate slice decomposition

Ordered by evidence and cost. Each slice is an ordinary increment proposal opened
as a sub-issue of the spine.

| Slice | Content | Need | Size |
|---|---|---|---|
| S0 | **The benchmark** (§9): task set, harness, baseline numbers from 0.884.8 | all | S |
| S1 | **Search**: bundle Bynk by Example (sidebar-less walk, multi-line `<Example>`), tiers and `releases` (D1), section ids, `detail: "titles"` and `section` | N3 | M |
| S2 | **The five hints** of §2 N4, plus a ruling on the one-armed `if` | N4 | S |
| S3 | **Hints that compile, in CI** (§4.4): done (#5301) | N4 | M |
| S4 | **Recipes, batch 1** (§4.3, D4), including the `doc_examples` gate scanning `by-example/recipes/`; the alias table and its check (D2) | N3, N5, N6 | M |
| S5 | **Discovery**: generated `AGENTS.md` (D3) from `bynk new` and `bynk ai setup`, `--client`, the `instructions` changes, the `check` success line | N1 | S |
| S6 | **Capability cards** via `describe_symbol` and `bynk explain`, plus moving the hover ladder into `bynk-ide` | N3 | M |
| S7 | **"Coming from TypeScript" pairs** | N3 | S |
| S8 | **Scaffold templates**: `bynk new --template` for agent and events, with the `src/<ns>/<name>.bynk` layout (`bynk new` writes `src/<name>.bynk` today) | N1, N3 | S |

S0 comes first so that every later slice reports a before-and-after number. S1 and
S2 are the cheapest large wins. The language proposals this track may produce (a
one-armed `if` statement, `List.range`, #4991) are filed separately and are not
slices. The `vscode-bynk` fallback ranking (D2) is follow-up work in that
repository, not a slice here.

## 9. Measuring it: the onboarding benchmark

- **Tasks.** About six, versioned in `bynk-tests/agent-onboarding/`, covering:
  - the two tasks in §2;
  - a larger existing project, for N2;
  - a change to stored state, for N6;
  - a task whose correct answer needs a handler test, for N5;
  - a deliberately "TypeScript-shaped" request.
- **Harness.** Runs a fresh agent per task against a released binary, with no
  repository, no website and no network. Its sources are `bynk`, `bynk mcp` and
  the generated `AGENTS.md`. Output is the friction log plus counts: check cycles,
  distinct errors, lookups, unanswered questions, wrong-hint incidents, and
  whether the task was completed.
- **When.** Run by hand before each release that touches onboarding, and once per
  slice for its before-and-after. Not in CI: it costs tokens and isn't
  deterministic (§5.1 Q7).
- **Done when.** Over three runs per task:
  - no task has an unanswered question that a recipe covers;
  - wrong-hint incidents are zero;
  - the median number of lookups per task is at most half the 0.884.8 baseline.
- **The search golden set.** S0 also records a small fixed list of queries with the
  section each should return first (the questions in §2 N3, plus known-good
  vocabulary queries such as "Instant now" and "refined types"). S1 turns it into
  a unit test over the bundle, so a weight change can't regress a good answer.

## 10. Risks

- **Over-fitting to the benchmark.** Use varied tasks, rotate some each release,
  and read the friction logs, not only the counts.
- **Alias rot.** `book_golden` (a Rust test that builds the bundle; see the S4 outcome) pins every alias to a real section (D2).
- **Weight tuning.** 1.2 and 0.7 are starting values (D1); the golden set (§9)
  is what stops a later change regressing a good answer.
- **`AGENTS.md` drift.** It's generated, version-stamped, length-tested and
  command-tested (D3), and `bynk ai setup --force` refreshes it.
- **The fallback ranking lags.** The extension's TypeScript copy won't have tiers
  until it is updated (D2); results from it can differ from the toolchain's.
- **A recipe that can't be compiled.** The seed list has at least one (repeat N
  times) that may have no idiom worth teaching; it waits rather than ships
  something that doesn't compile (§4.3).
- **Noise in agent runs.** Agents are non-deterministic. Use several runs per
  task, report medians, and don't gate CI on them.
- **Language pressure.** A wish-list item such as `Effect.when` arrives as a
  language proposal, not a quiet addition (§3).

## 11. Front-loaded ADRs

Named here, not written (they land in slice 0 of their own slices, after this doc
is accepted):

1. **Search tiers, section identifiers and the default exclusion of release
   notes** (S1). It changes what `bynk book --search` returns for everyone, and
   records the amendments to ADR 0633 (§6): the by-example tree, the second
   embedded file, and the aliases' pin semantics (D1, D2).
2. **Hints must compile** (S3). This is a standing rule for every diagnostic: a
   suggestion that doesn't compile is a bug.
3. **The generated `AGENTS.md`** (S5): what it contains, that it is a managed
   block, and its overwrite rules (D3).

## 12. Done when

S0–S8 have landed, or been ruled out with a reason on the spine, and the §9
benchmark meets its bar on the current release. The track then retires; the
benchmark and the "hints compile" CI check outlive it.
