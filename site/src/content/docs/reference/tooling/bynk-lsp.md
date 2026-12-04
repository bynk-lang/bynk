---
title: "`bynk-lsp`"
---
The Bynk language server, the `bynk-lsp` binary, a
[tower-lsp](https://github.com/ebkalderon/tower-lsp) server that communicates
over **stdio**. Editors talk to it; most users reach it through the
[VS Code extension](/reference/tooling/vscode-bynk/) rather than directly. See the
[Set up editor support](/reference/tooling/editor-and-tooling/editor-support/) how-to for
wiring it into an editor, and [Set up Neovim, Helix or
Zed](/reference/tooling/editor-and-tooling/other-editors/) for configs for those editors.

Text is synchronised in full: on every change the whole document is re-sent
(`TextDocumentSyncKind::FULL`), and the server holds the current buffer in
memory. When a project root with a `bynk.toml` is found, the server enables
cross-file features; otherwise it operates in single-file mode. Project
discovery and the analysis model that underpins these features are described in
[Architecture](#architecture) and [Project discovery and performance](#project-discovery-and-performance).

## Capabilities

Every capability below is advertised in the server's `ServerCapabilities` and
backed by a request handler.

| Capability | What it does |
|---|---|
| Diagnostics | Recovering compilation surfaced as squiggles — live by default (debounced at the configured `diagnostics_debounce_ms`, default 300 ms) and re-run when watched files change. With a project root diagnostics are project-wide: the whole bundle is analysed, open buffers overlaid on disk, so an error in one file shows on the file that owns it. Each diagnostic carries its `bynk.*` code; for the curated, highest-traffic codes the code is rendered as a **clickable link** (`codeDescription`) to its explanation in the Book — the same explanation `bynk explain <code>` prints. Codes without a curated explanation carry no link (graceful fallback, not an error). The server also publishes one LSP-only code, `bynk.doc.unresolved_link`, as a **hint** (or a warning) on a `[Name]` doc link that resolves to nothing, with a did-you-mean quick fix to the closest in-scope name; set `bynk.docLinks.reportUnresolved` to `off`, `hint` (default) or `warning`, and escape intentional brackets as `\[TODO]` or in a code span. Names in first-party units are never flagged, nor are lowercase single words with no close match (`[x]`, `[i]`), which read as prose. The hint is part of the project round, so a buffer with no project root does not get it. `bynk check` never reports it. `bynk.agent.non_additive_state_change` carries structured `data`, so a client need not parse the message: `{ agent, lockedVersion, removed: [{ name, kind, type }], retyped: [{ name, oldType, newType, detail }], rekinded: [{ name, oldKind, newKind }], renameHints: [{ from, to }], renameAmbiguous }`. |
| Hover | Type signatures and doc blocks for the symbol under the cursor, resolved through the binding index so the description matches the actual definition — a name-match fallback answers only where the index does not resolve. Works on a name's *uses*, not just its declaration: inside an agent handler body, a `store`/`key` field reference describes the field, a record-construction label (`Stored { title: … }`) describes the type's field, and a store operation (`items.put(…)`) describes the operation over the field's declared kind. Every kind the index carries is described: an actor (`by u: User`), a method — the one the call *binds* to, so `g.bump()` describes `Gauge.bump` and not a same-named `Counter.bump` — and a capability operation, attributed to the capability that declares it, including where a project declares one whose name a built-in shares. A `[Name]`/`[Owner.member]` intra-doc link inside the rendered doc comment becomes a clickable link to the declaration when it resolves the same way document links do (the declaration's own fields, operations, handlers, methods and parameters first); unresolved names render as plain text. Hovering the `[Name]` link itself in a doc comment previews its target — signature and doc, as hovering the name in code would — resolving exactly as the link does (the declaration's own fields and parameters first, then the unit scope, then unit-qualified names); an ambiguous link is reported as ambiguous and an unresolved one lists the scope searched. Hovering a single-handler service also appends its **wire contract** — the request envelope, the cross-context contract form + hash (`on call` only), and reachable HTTP responses — and hovering a handler's own header (`on GET(...)`, `on call`) answers with that same wire contract standalone, a rung no earlier hover behaviour ever occupied. Hovering a field of a record a plain-JSON route (`json { options: plain }` or `@json(options: plain)`) answers with, directly or through the fields it reaches, also names those routes and the shape the field takes there (an `enum` as a bare string, a `String`-keyed `Map` as an object, an `Instant` as RFC 3339 text, inside an `Option` or `List` too); a field of a type only tagged routes answer with is unchanged. A unit name — the file's own header name, a `uses`/`consumes` target, or a context named in `IsContext(…)` — shows the unit's kind, the file it is declared in and its module doc, found in whichever of the unit's files carries it. On a `given` entry it also answers *why does this need `Logger`?*: below the capability's description, the **shortest** chain of agent-handler calls from the declaration to the capability's use, each step a link to source (a direct use is a one-step chain). The chain is the checker's own — recorded beside the requirement ledger, never re-derived by the server. |
| Go-to-definition | Jumps to the declaration of types, functions, capabilities, services, agents, providers, and actors (a handler's `by u: User` clause) — cross-file, via the project index. Local bindings resolve scope-correctly; a context or commons name (any segment of it, in a `uses`, a `consumes`, a suite's target or an `IsContext(…)`; an adapter is not one) jumps to the name in the unit's `context …`/`commons …` header, the first file's for a unit split across files. |
| Go-to-type-definition | From a value to the declaration of its inferred type. Reads the value's type from the round's expression types and lands on the named type's declaration. |
| Find references | Project-wide occurrences from the binding index, including clause lists and test units, plus every doc-comment mention (`[Name]`) that resolves to the symbol, always included whatever `includeDeclaration` says (a client shows the doc line in the preview). Plain prose and unresolved links never count. A context or commons name returns its header, the other files' headers of a unit split across files, and every `uses`, `consumes`, suite target and `IsContext(…)` that names it. Local bindings return their definition plus uses within the file. |
| Rename | Project-wide rename; `prepareRename` validates that the symbol is in scope and refuses out-of-scope kinds. An agent's `store` fields rename like record fields, from the declaration or any use (a read, a `:=` write, a call on a collection field, an invariant or a transition); the edit does not add a `replaces` clause, which a client that wants one writes itself (see `bynk/lockedSymbol`). A store field's name is the key its value is persisted under, so on a deployed agent a rename without `replaces` starts the field afresh: the stored value is not carried over. Emits versioned edits, and re-analyses with the edits applied to reject collisions and silent re-bindings before returning. Doc links (`[Limiter]`, `[Limiter.decide]`) that resolved to the renamed symbol are rewritten with it, across the project: only the target changes, so display text and backticks are kept, and a same-named link that resolves to another definition is left alone. A rename that would make a doc link resolve differently is refused like any other re-binding. A name a braced `uses` list selects (`uses lib.y { Status }`) is rewritten with it, and in an aliased item (`{ Status as S }`) only the source name changes: the alias is the unit's own spelling, and so are its uses, so a rename started on one of those uses (`S`) is refused with the reason rather than renaming the declaration under the cursor. The item is an indexed reference, so go to definition and find references reach it too. A context or commons name renames as one dotted name (`shop.pay` to `shop.billing`, each segment an identifier), in every place it is written: the header of each file of the unit, a `consumes`, a `uses`, a suite's target, an `IsContext(…)` and the prefix of a cross-context call (`shop.pay.charge(…)`). An alias is the unit's own spelling and keeps its name (`consumes shop.pay as P` becomes `consumes shop.billing as P`). The rename edits names, not files: a file whose path no longer matches the new name is named in a warning, with where it belongs, and the project reports `bynk.project.inconsistent_commons_name` until it is moved. A context's name is also its deployment identity (its Worker is named from it), so renaming a deployed context makes the next deploy a new Worker and leaves the old one, and its state, in place. A rename onto another unit's name, or one that leaves the old name written somewhere the editor does not reach, is refused by the re-analysis. Renaming a store or event field that `bynk.schema.lock` records warns that its stored value is lost on deploy unless the renamed field is written with `replaces <old>`: for a client that declares `workspace.workspaceEdit.changeAnnotationSupport` the warning is a change annotation on the edit that asks for confirmation, and for any other client a `window/showMessage` warning. It never blocks the rename, and nothing is said when there is no lock, the lock does not read, or it does not record the field. Only a top-level store or event field is checked: renaming a record field inside a stored value (the lock records it as a nested path) gets no warning, so silence there does not mean the stored value is safe. A client that writes the `replaces` clause itself sets the initialization option `contractAwareRename: true` (`{ "bynk": { "contractAwareRename": true } }`) and gets neither. |
| Formatting | Whole-document formatting via the shared [`bynk-fmt`](/reference/tooling/bynk-fmt/); a parse error yields no edits (the diagnostic flow reports it). |
| Range formatting | Partial-document formatting. Per spec it may return edits wider than the requested range. |
| Document symbols | The file outline for the editor's symbol view and quick-open. |
| Completion | Scope- and context-aware: units after `consumes `, capabilities inside `consumes U { … }` and after `given `, in-scope locals at keyword and expression positions, and members after `.` on a typed value receiver. Inside a doc comment, `[` (and typing after it) offers the names a doc link would resolve, in resolution order: first the attached declaration's own parts (a record's fields, a capability's ops, an agent's handlers, a type's methods, a fn's parameters), then the unit itself, its `uses` targets and its `consumes` targets. `[Owner.` offers that owner's members, and when the text before the `.` is also the name of a project unit (`[window.`, `[a.b.`) it then offers that unit's top-level types, fns, capabilities, services, agents, providers, actors, assets and embeds, whether or not the unit is in scope — each one a name `[unit.Name]` resolves. An item inserts `Name]`, closing the bracket when absent. A name that the bare form would not reach (shadowed by an own part or an earlier unit) is offered as `unit.Name`; a name ambiguous within its unit, which no form resolves, is not offered. Outside a doc comment, `[` offers nothing. Documentation is resolved lazily on the focused item so the initial list stays cheap. Where the text names the type a value is expected to have — the right of `lhs ==`/`!=`, an annotated `let x: T =`, or a call argument whose callee's parameter type is declared — that type's variants (a sum's, or `Result`'s/`Option`'s) are offered first, bare. The same variants are not offered twice; a call argument counts when it is only a partial word, on its own line too. A record field's value (`Order { level: ‸`, the field's declared type) and the tail of a function's or handler's body (the declared return type, inside a handler's `Effect`) are ranked too; Bynk has no `return` statement, so the tail is the return position. A bare `{ ...base, f: ‸` update has no type name to look the field up by and is not ranked, and a body is found only when the declarations before it parse. After `where` on a `List`, `Set`, `Map` or `Bytes` base, in a type declaration or on a record field (`type Lines = List[Line] where `, `blob: Bytes where `), only the four length predicates are offered (`NonEmpty`, `MinLength`, `MaxLength`, `Length`), each saying what it counts (elements, entries or octets); after any other base the whole predicate vocabulary is offered, as before. |
| Signature help | The active parameter of the call being typed, triggered on `(` and `,`. Covers named callees and value-receiver methods. |
| Code lens | A reference-count lens above each top-level definition, clickable to peek the references, plus a "Show Sequence" lens above every handler and a "Show State" lens on every agent. |
| Locked symbol | `bynk/lockedSymbol { textDocument, position?, symbol? } → { lock, recorded, kind?, name?, renamedFrom } \| null` — a custom request (advertised as `experimental.lockedSymbol`) that says whether `bynk.schema.lock` records an agent class, an event or one of their fields, so a client that writes `name: T replaces old` can check that the lock records `old` without reading the lock's file format. `symbol` is a qualified name (`shop.cart.Cart`, `shop.cart.Cart.total`, `commerce.order.Paid.orderId`, or `unit.Agent.field.inner` for a position inside a stored or carried value), answered from the lock alone, so the old name a clause would name need not be in the source; or a `position` the index resolves to an agent, an event or a field, and a name wins when both are given. `lock` is `read`, `absent` or `unreadable`, and the last two are never `recorded`. `recorded` means the lock records the name as a live one: a field is recorded when the class's current recorded shape (or the event's entry) holds it, and a position inside a value when some recorded path has those names (list, option, map, result, sum and numbered-kind markers in the lock's paths are not names). A `replaces` the lock has already applied is accepted by the checker, but its old name is history, not live: ask the new name and read `renamedFrom`. A position answers `null` unless a recorded agent or event owns it, and an event field declared with `@name(...)` is recorded under its wire name, so ask it by `symbol`. `name` is the name the lock records, which `replaces` must say, and `renamedFrom` the history it keeps, most recent first. Read on the request, read-only, nothing cached. |
| Agent shape | `bynk/agentShape { textDocument, position?, agent? } → { agent, lock, declared, locked? } \| null` — a custom request (advertised as `experimental.agentShape`) that returns an agent's declared `store` fields as `bynk.schema.lock` would record them now (`declared`: per field its `name`, storage `kind`, `type` as the lock records it with a record's or sum's names erased, `refinement`, `renamedFrom` (its rename history: its `replaces` and the names before that, aligned with the lock's) and the `paths` inside the stored value) beside the lock's own shape for the agent at its current version (`locked`: `{ version, floor, fields }` in the same form, so the two compare like for like), so a client can show what a `migrate from N` step must carry without reading the lock or re-deriving the shape. The agent is named by `agent` (`unit.Agent`) or by a position anywhere in its declaration; a name wins. `lock` is `read`, `absent` or `unreadable`; `locked` is absent for the last two and for a class the lock does not yet record. The lock is read on the request and never written. |
| Language-feature flags | Beside the requests, `ServerCapabilities.experimental` carries a flag for each language feature a client may need to know the server understands, so it detects it there and not from `serverInfo.version`, which for a server the user supplies is the `bynk-lsp` crate's version and need not match the compiler's. `experimental.fieldReplaces: true` says the server parses `name: T replaces old` on a record field and on a `store` field, which a client writes when it renames a field the schema lock records. It is one flag for every extension of `replaces` up to v0.813.0 (a stored nested record, a `Map` or `Set`, a `Cache`, a `Log` or an indexed `Map` store field, and a record an event carries), because a server that advertises it has them all. |
| Sequence diagram | `bynk/sequenceModel` — a custom (non-standard) request, advertised via `ServerCapabilities.experimental` rather than a dedicated provider field — classifies the handler under the cursor's calls into runtime-participant lifelines (consumed capabilities, consumed contexts, agents) for the VS Code extension's "Bynk: Show Sequence Diagram" webview. In an agent's handler it also reports each write to the agent's own state (a `:=` or a mutating store operation) as a `StateWrite` message from the entry to itself, in source order. Call and constructor messages retain their existing `label` and may also carry `head` and `args`; each argument includes its full source `text`, resolved `param` name (or `null`), and whether it is `simple`. These additive fields let clients shorten long labels without losing parameter context; they are absent for messages without a call or constructor expression. A call inside the closure of an effectful `List` or `Query` traversal (`foldEff`, `forEach`, `traverse` and the `par…` forms) is in the model, inside a block of kind `Loop`, and carries `repeated` (`null` otherwise): `{ kind: "fold" | "map" | "loop", over, range }`, naming the traversal and the collection as written, so a client can warn that it may make one subrequest per element. A call to a project helper function, a commons `fn` (including one from another unit) or a context-local one, is walked into: its lifeline calls are in a block of kind `Call` whose `helper` names it, each message and block made inside carrying the `source` file its `range` is in (omitted for the handler's own calls); a helper that calls itself is entered once and its calls are `repeated` with kind `recursion`, and the walk stops eight helpers deep, and at 256 helper frames in all (a `Collapsed` block names the helper it did not enter). Methods, functions passed by name and std or package functions are not walked. Served from the committed round; the client re-issues it on each invocation and, for an open view, after edits (no refresh-push mechanism). |
| Documentation view | `bynk/documentationModel` — a second custom request (same `experimental` advertisement) — aggregates the whole unit's declarations — every file of a multi-file unit, under its one module doc — into a rendered reference page for the VS Code extension's "Bynk: Show Documentation" webview: each declaration's heading, signature, and doc comment rendered as Markdown, in outline order and hierarchy, with undocumented declarations shown as a coverage signal (toggle to hide). Reuses hover's signature/doc assembly so the page agrees with hover. Intra-doc links are resolved server-side, by the same resolver as hover and document links: each entry carries a `links` list of targets (an in-page `entry`, a `source` location, or an `external` URL — a first-party name such as `[Clock.now]` links to its Book entry) that its Markdown references as `#bynk-doc-link-N` anchors, so the webview only routes clicks. Served from the committed round; re-issued on each invocation and, for an open view, after edits. |
| Architecture map | `bynk/architectureModel` — a third custom request (same `experimental` advertisement), **project-scoped** rather than file-scoped — maps every context/adapter in the active file's project: one node per unit, a directed edge per `consumes` (labelled with its selected capabilities where braced), and each node's locally-declared and consumed capabilities/providers plus its services/agents, and (#3583) an `events` section (each event type with its emitters and subscribers across units, each with a span and a subscriber's delivery kind) and, per node, `uses` (each handler's resolved `given` set, with spans, whether a service's `default_given` supplied it, and the suites that `stub` it) plus `writes` (one per KV put, queue send and event emit, with the capability or queue/event target, rendered payload type and source location). Each node, service, agent and provider also carries the span of its whole declaration (`extents`, one per file of a multi-file unit, and `extent`), and each service, agent and provider its `handlers` with the same, matching the ranges document symbols give, so a client can place a line-based fact such as test coverage on the map without a per-file request; one that cannot be lowered is omitted. For the VS Code extension's "Bynk: Show Architecture Map" webview. The macro counterpart to the sequence diagram above. Served from the committed round; re-issued on each invocation and, for an open view, after edits. |
| Type model | `bynk/typeModel` — a project-scoped custom request — returns every declared record, sum, refined type, alias and opaque type in the active project's units. Each type carries its unit-qualified id, rendered fields or variants, generic references with generics unwrapped, predicates, documentation, declaration and whole-declaration ranges. The boundary object reports whether the type reaches a wire contract, whether it belongs to a locked event or agent, and the agent store fields that hold it. Served from the committed round and re-issued on demand; no refresh push. |
| Wire contract | `bynk/wireContract` — a fourth custom request (same `experimental` advertisement), file- and position-scoped like the sequence diagram — the wire shape a boundary handler's request/response actually takes: the request envelope (bare value for a single param, an empty body for zero, a keyed object for two or more), the cross-context contract form + hash for an `on call` handler, a `success` ref (an HTTP handler's `T` inside its `HttpResult[T]`, or an `on call` handler's whole return type with `Effect` stripped, so a `Result[T, E]` stays whole; `null` for anything else, for a `()` return and when there is no cross-context form), the reachable HTTP response set (declared, constructed, and boundary-implicit — e.g. the 400 every param re-validation can produce), each response with its `payload` (the value ref) and a `body` descriptor (`Value`, `Message` for `{ "error": String }`, `Redirect` with its `Location` header, `Raw`, or `Stream`), and every referenced boundary type's shape with its re-validation strategy (owner constructor, inlined predicate, structural-only for an opaque type, or base64 decode for `Bytes`) — for the VS Code extension's "Bynk: Show Wire Contract" webview and a matching hover rung on the handler header. Served from the committed round; re-issued on each invocation and, for an open view, after edits. |
| Contract diff | `bynk/contractDiff` — a custom request (advertised as `experimental.contractDiff`), **project-scoped** like the architecture map — every event and agent class whose shape differs from `bynk.schema.lock`, classified `compatible` (a build accepts it and the next lock refresh records the bump), `breaking` (`bynk check` refuses it) or, for an agent class the lock records whose declaration sits in a file that does not parse, `unknown` (detail "the file declaring it does not parse": the source says nothing about it, so it is neither changed nor removed; `loc` is the one file that could declare it, at its start, when there is exactly one; the row clears when the file parses, and no `bynk.agent.class_removed` diagnostic is reported for the class meanwhile; a class no unparsed file could hold stays a removal), with the version the lock records and the change in the diagnostic's own words; plus every `on call` service whose contract hash differs from what `bynk.deploy.lock` records as live, per environment, as `changed`, `added` or `removed` (hashes only, never classified `breaking`: no compatibility classifier exists for them). The events and agents verdicts are those of the reconciliation behind `bynk.event.non_additive_schema_change` and `bynk.agent.non_additive_state_change`, not a second definition. Served from the committed round; the ledger is read per request, read-only. For the VS Code extension's "Bynk: Show Contract Diff" webview. |
| Boundary uses | `bynk/boundaryUses` — a custom request (same `experimental` advertisement), **project-scoped** like the contract diff — for one declared type, named by a `position` in a document or by its qualified name (`type`, `unit.Name`, which wins when both are given), lists every event, every agent class and every provided `on call` service whose shape reaches it, **changed or not**, where `bynk/contractDiff` reports only differences. Each event and agent entry carries its `paths` (the positions the type sits at, rooted at the field's name in the lock's own path syntax: `.field`, `\|Variant`, `[]`, `?`, `{}`, `\|Ok`/`\|Err`; a `store` field with several type arguments numbers them, `lines#0`, `lines#1`, as the lock does; and `{key}` for a map type's key, which the lock does not record), its `standing` against `bynk.schema.lock` (`unchanged`, `changed`, or `notLocked`; absent when there is no readable lock) and the `lockedVersion` the lock records. Each service carries its `positions` (`param:<name><path>` or `return<path>`) and, for each environment of `bynk.deploy.lock`, its `deployed` standing by contract hash (`unchanged`, `changed`, or `notDeployed`; an environment whose push recorded no contracts is left out, and a Worker group's member is found by the group's key). The walk is over the current source, through the checker's own contract walk, so a refinement, a generic, a recursive type and the callee's namespace are as the checker sees them; HTTP routes are not included (`bynk/wireContract` reports those). `lock` and `ledger` say what each read gave (`absent`, `unreadable`, `read`). The lock and the ledger are read from the project, never from an account. Served from the committed round; re-issued on demand, nothing cached. |
| Agent state | `bynk/agentStateModel` — another custom request (same `experimental` advertisement), agent-scoped: the cursor anywhere in an `agent` selects it — the agent's state machines, derived from its handlers: for each `store` Cell of a user enum or sum type, its states and initial state, every edge a handler can produce (the states it can start in, its guards, the target — a state, a computed write, or unchanged — its outcome and range), the states reachable from the initial one, and any handler too large to analyse; for each edge, the `transition` step invariants it would violate at commit (known, or possible for a computed write), and the field's `transition`s outside the evaluated fragment; plus the agent's declared `invariant`s and `transition`s (an optional `invariants` array: kind, name, the predicate's formatted source text, range and documentation; omitted when there are none), each handler's name and range, and its effects — one row per path with its guards, the store fields it writes (with ranges, and what each write stores: `valueType`, the type of the value written as source text, which is a cell's `T`, a map's or cache's `V`, or an appended or added element, and omitted for a `remove`; `fieldType`, the field once the write has happened, the cell's `T` or the collection such as `Map[String, Order]`, so an `append` or a `put` reports both the element and the collection it grew; and, where the type has a wire shape, `valueRef` and, for a cell, `fieldRef`, references into the response's `types` and `instantiations`, the same table `bynk/wireContract` uses, so a client classifies a stored value's size as it does a wire type's: `Bytes`, a `List` or `Map` and a `String` are unbounded), the fields it only reads, the agents it calls and its outcomes. For the VS Code extension's "Bynk: Show Agent State" webview. Served from the committed round; re-issued on each invocation and, for an open view, after edits. |
| Refined-type explorer | `bynk/refinedTypeModel` — a sixth custom request (advertised as `experimental.refinedTypeModel`), file- and position-scoped — a refined type's base, each predicate clause as written, in words, in structured form (one of eight `kind`s, such as `{ "kind": "range", "min": 1, "max": 100 }`, which a client interprets without running any code) and as the emitter lowers it for `.of` (a JavaScript condition, kept for older clients), and a fixed-seed list of example values. `null` for a position that names no refined type. Hovering a refined type also lists its predicates in words and, for a client that advertises `experimental.refinedTypeExplorerCommand`, ends with a **Try values…** link to the client's `bynk.exploreRefinedType` command. The server runs nothing: no project code is evaluated. A refined `List`, `Set`, `Map` or `Bytes` answers too, with its length predicates in words over the unit they count (`at most 100 elements`, `exactly 32 octets`) and no example values (`examples` is empty and `examplesNote` says so); its hover carries no **Try values…** link, since there is nothing to try. The hover of a record field with an inline length bound on a collection or a `Bytes` (`lines: List[Line] where MaxLength(100)`) gains a **Length bound** section listing each predicate the same way, including when the field's type is a named collection or a named `Bytes`; a field with no bound, or a scalar's, hovers as it did. |
| Explain a diagnostic | `bynk/explain { code } → { title, markdown, href } \| null` — a fifth custom request (advertised as `experimental.explain`), keyed by the code alone (no document) — the curated explanation `bynk explain <code>` prints, read from the server's own compiled-in table, so it matches the installed compiler and needs no network. `null` for a code with no curated explanation. A client that advertises `experimental.explainDiagnosticCommand` in its own capabilities also gets an **Explain `<code>`** quick fix on each curated diagnostic, placed after every real fix and never preferred; it runs the client's `bynk.explainDiagnostic` command with the code. |
| Capability path | A **Show capability path** quick fix on a `given` entry lists **every** chain (shortest first, at most 64) from the declaration to the capability's use. The full set is computed on demand from the checker's recorded call/use facts, not stored per entry. The action carries the client command `bynk.showCapabilityPath` (the entry's URI and position, then every step's location, for the references peek, then each chain's own locations with shared sites repeated, so a client can mark where one path ends and the next begins), so it is offered only to a client that advertises `experimental.capabilityPathCommand`. |
| Call hierarchy | Incoming and outgoing calls over the binding index's call graph: fns, methods, capability operations, agent handlers, and cross-context service calls (plain or through a `consumes … as` alias), which open on the callee service's handler. An `on http` route is named by method and path (`POST /orders`). |
| Type hierarchy | `Show Type Hierarchy` on a refined, opaque or alias type shows its primitive base as the supertype; on that primitive (or on the primitive written as a declaration's base), every refined, opaque or alias type built on it across the project. A base is always a primitive, so the chain is one step. An `opaque` type's base is shown only to a hierarchy opened inside its declaring unit. Registered dynamically at `initialized`, so the client must accept dynamic registration (VS Code does). |
| Implementation | From a capability to its providers (the reverse direction, provider to capability, is served by go-to-definition). |
| Document links | `uses`/`consumes` unit names — and a test file's `suite <target>` header — become clickable links to the unit's source file. Inside doc comments, a `[Name]`/`[Owner.member]` intra-doc link also becomes clickable when it resolves, in order: against the documented declaration's own parts (a record's fields, a capability's operations, an agent's handlers, a type's methods, and a fn, handler or operation's parameters — an own part shadows a unit-level name of the same spelling), then the declaring unit's scope (itself, its `uses`, its `consumes`), then a unit-qualified name (`[window.decide]`, `[a.b.Name]`) naming a top-level declaration of any unit, in scope or not. A dotted name still tries `Owner.member` before the unit-qualified reading. A suite's doc comments resolve against its target unit's scope. Following a link jumps to the declaration (the target carries a `#L<line>,<column>` position, the form VS Code reads; a client that ignores it opens the file); a first-party name in scope (`[Clock]`, `[Clock.now]`) links to its capability's entry in the Book's first-party reference instead; an unresolved one renders as plain text. |
| File rename awareness | Renaming or moving a `.bynk` file rewrites its own declaration name and every other file's `uses`/`consumes` reference that pointed at it. Renaming or moving a **folder** does the same for every unit under it, nested folders and multi-file units included, in one edit. A suite, a folder with no `.bynk` files, and a move into a different project are left untouched. |
| Document highlight | The matching binding's occurrences highlighted across the active file, including its resolving `[Name]` doc-comment mentions in that file. |
| Folding ranges | Structural folds and comment runs, driven by the recovered AST (no analysis round needed). |
| Selection ranges | Expand-selection by syntactic nesting — the enclosing-node chain for each position. |
| Code actions | Quick-fixes built from the structured suggestions carried on diagnostics, served from the cached round so they agree with the squiggles on screen. **Capability-aware fixes** turn boundary/resolution errors into one click: fill a record construction's missing field(s) with a typed default, add a missing `consumes` for an unconsumed cross-context call, and — Bynk's analogue of auto-import — add the `uses <commons>` or `consumes <context> { … }` that brings an unresolved name into scope (one action per resolving candidate; a braced `consumes` is extended in place). **Fill match arms** adds an arm for every variant (or `Bool` value, or the `_` an `Int`/`String` match needs) a non-exhaustive `match` leaves out, with a typed default body (`0`, `""`, `false`, `()`, `None`, `[]`, also when the match is an `Effect` of one of those). It is offered only when every missing arm gets a body, so a match producing a record, a sum or a refined type gets none. Its edit is computed and re-checked when you pick it (`codeAction/resolve`). Plus two refactors over the same selection: extract-variable binds the smallest covering expression node to a fresh `let`; extract-function lifts it — a single expression, or a contiguous run of full statements (optionally including the block's tail) — into a new top-level `fn`, threading its free identifiers as parameters — offered only when the selection uses no capability (extracted functions stay capability-free: a plain `fn` has no `given` clause) and contains no `?` (lifted, it would return from the new `fn`), and, for a statement run, introduces no binding still used afterward and contains no `store`-field write. A selection refused for a capability or a `?` shows as a disabled action with the reason, in a client that displays those. Its edit is computed and re-checked when you pick it. **Inline variable** (`refactor.inline`), with the cursor on a `let`'s name or a use, replaces every use with the initialiser (parenthesised when it isn't atomic) and deletes the `let`. It is offered only for a pure `let =` (never a `let <-`, which performs an effect where it stands), and declines when a name the initialiser reads would resolve differently at a use, or when the `let` carries a comment. Its edit is computed and re-checked when you pick it. **Generate provider stub**, with the cursor on a capability's name (or as a quick fix on an exported capability with no provider), scaffolds `provides Cap = CapImpl { … }` below the declaration, each operation's signature copied and its body a typed default. It is offered only when nothing in the context provides the capability yet and every operation returns a type with a default. **Add migration from version N** (a quick fix on `bynk.agent.non_additive_state_change`) writes the agent's `migrate from N` step from the version `bynk.schema.lock` recorded: the old record type below the agent, a `field := _` hole with a comment for each retyped or new field, a commented `drop` for each removed one, and a `drop` for a changed `Set`, `Log` or `Cache` field. Unchanged fields are carried over by the language and left out. The step checks once the holes are filled; the lock is never written. **Rewrite match as `expect … is`** (a quick fix) turns a two-arm `match` that ends a test case, where one arm is only `expect false`, into `expect <subject> is <pattern>` followed by the other arm's statements. It declines on a guarded arm, a binding nested inside another pattern (`expect … is` binds only a payload's direct names), a `match` used as a value, a subject that is not a plain name, call, field access or method call, a name the case already declares (by a `let`, an earlier `is` or a `par` block), an `expect false` arm written first whose pattern is not a different variant from the other arm's (the two could match the same value), and a comment the rewrite would drop. And two source actions (see [On save](#on-save)): **organise `uses`/`consumes`** (`source.organizeImports`) sorts the header's `uses` and `consumes` clauses and the names in a braced selection, drops duplicates, and drops what the unit never references; **fix all** (`source.fixAll.bynk`) applies every machine-applicable diagnostic fix in the file as one edit. |
| Inlay hints | Inferred-type hints for the visible range, plus materialisable ghost `given` hints for uncovered capability requirements. |
| Semantic tokens | Resolution-aware highlighting (full document and range), additive over the client's syntactic layer, read from the cached index. A context or commons name is a `namespace` token per segment (`shop` and `pay` in `shop.pay`, the dot left alone), the header's with the `declaration` modifier. |
| Workspace symbols | Symbol search across the index's definitions, filtered by query — aggregated over **every** open project (the one cross-project query in a multi-root window). |
| File watching | Re-checks diagnostics when `.bynk` files change on disk, and reloads a project's `bynk.toml` when the manifest changes. The server **registers the watchers itself** (dynamic `didChangeWatchedFiles`), so any client is notified — not just those that supply watchers client-side. The server doesn't analyse `bynk.toml` as a document: completion, hover and validation there come from the manifest's [JSON Schema](/reference/tooling/manifest/#editor-support), through a TOML language server. |
| Startup analysis | On activation the server discovers and analyses every project under the workspace folders, so diagnostics appear **before any file is opened**. Folders added later are warmed the same way. |
| Workspace folders | Real multi-root support: several projects open at once, each analysed independently; a file routes to its nearest `bynk.toml`. Adding or removing a folder adds or prunes its projects. |

## On save

Source actions are computed only when the client asks for them by kind: the
Source Action menu, the editor's organise-imports command, or
`editor.codeActionsOnSave`. Before one is offered the server re-analyses the
project with the edit applied, and offers the edit only if it introduces no new
diagnostic. The check compares per-category counts for each file: the edit is
refused if any file ends up with more diagnostics of some category than it had
before. It is never on by default; to organise a file's header each time it
is saved, and apply its auto-fixable problems, opt in from VS Code's `settings.json`:

```json
"[bynk]": {
  "editor.codeActionsOnSave": {
    "source.organizeImports": "explicit",
    "source.fixAll.bynk": "explicit"
  }
}
```

Organise reads "unused" from the binding index, across every file of the unit
and the suites on it. A reference inside a `uses`/`consumes` clause doesn't
count as a use. A whole-unit clause on a target outside the project (such as
`uses bynk.list`) is never dropped. It is kept because the index can't show
it unused. A clause moves with its own comments, and a clause carrying a
comment is never dropped. A `bynk-fmt`-canonical file stays canonical. If a
drop would break the project, the action falls back to sorting and
deduplicating only.

Fix all takes a fix only from a diagnostic that offers exactly one
machine-applicable fix. A diagnostic offering a choice between candidates stays
an individual quick fix. A fix whose edits would overlap one already taken is
left for the next run. [`bynk check --fix`](/reference/tooling/bynk-cli/#applying-fixes)
applies the same fixes from the command line, repeating until none remain.

## Build

From the workspace root:

```sh
cargo build --release -p bynk-lsp
```

The binary is `target/release/bynk-lsp`. Put it on `PATH`, or point your editor
at it explicitly (in VS Code, the `bynk.executablePath` setting).

`bynk-lsp --version` (or `-V`) prints the version and exits without entering the protocol
loop, so tooling (such as the VS Code status bar) can query it without the
server blocking on stdin.

## Architecture

The `Backend` holds the mutable server state behind a `tokio::sync::RwLock`:

- a **map of projects** keyed by discovered root — one editor window may hold
  several. Each entry carries its own parsed **configuration**, analysis round,
  freshness generation, and published-diagnostics set (so two projects analyse
  and publish independently),
- the **workspace-folder seeds** — where projects are discovered and pruned, not
  how requests route, and
- the **open documents**, keyed by URI, each with its current text and version —
  a client-global set; each doc routes to its project by its nearest `bynk.toml`.

A document change runs `recompile_and_publish`, which routes the URI to its
project. In single-file mode (no manifest) that diagnoses the one buffer
directly; in a project it schedules that project's debounced project-wide round.
Hover and go-to-definition first consult the binding index,
falling back to a re-parse of the AST under the cursor for kinds the index does
not carry; formatting delegates to `bynk-fmt`.

### The analysis round

Each project-wide analysis retains one round's outputs, held together so that
every position converts against the text the analysis actually saw — not the
live buffer, which may already have moved on. A round carries:

- the **binding index** — the call graph and cross-file symbol table that
  references, rename, definition, hover, call hierarchy, implementation, and
  workspace symbols all read;
- per-file analysed **snapshots** — the exact text each span is an offset into;
  every span-to-position conversion uses these;
- the **open-document versions** captured when the overlay was built — the
  freshness contract gates on these (below), rename emits versioned edits
  against them, and published diagnostics carry them so a client can drop a
  range its buffer has moved past;
- the full **diagnostics** per file, including the structured suggestions that
  code actions ride on (clean files retain an empty entry);
- **inferred-type hints** and the **capability-requirement ledger** that drive
  the two kinds of inlay hint;
- **local bindings with scope ranges**, for scope-correct local navigation;
- **expression types**, which back go-to-type-definition; and
- a **unit-name-to-source map** and a **doc-link scope map**, which back
  document links (including intra-doc links inside doc comments) and hover's
  doc-link rendering.

**The freshness contract.** An index-backed request always answers against the
buffer the client currently holds. Each analysed file records the document
version it was analysed at; when a request arrives for a file whose buffer has
moved past the last round, the server refreshes — runs a round over the current
buffers — before answering, so a position is never resolved against text the
user has already edited past. When it cannot reach the requested version (a file
outside the project, or a concurrent edit that raced the refresh) it returns
nothing rather than a stale answer. A round is fast (single-digit milliseconds
for a typical project), and concurrent requests after one edit share a single
refresh.

The requests the editor re-fires on *every* keystroke — semantic tokens, inlay
hints, code lenses, document links, and code actions — take a lighter path.
Because they resolve nothing against your live cursor (each decoration's ranges
are computed against the snapshot the round analysed), they are served from the
last committed round as-is, without forcing a fresh round on every keystroke.
The decorations may lag your typing by at most one debounce cycle; when the
debounced round commits, the server asks the editor to re-pull them, so they
catch up on their own. This keeps typing responsive on large projects, where
forcing a whole-project round per keystroke grew slower with project size.

## Project discovery and performance

The server resolves each file to its project by walking upward from the file to
the nearest `bynk.toml` (the same attribution `bynk` gives it) — so several
projects across one window's workspace folders each analyse independently, and a
file's workspace folder does not decide its project. Whether a file resolves to
a project decides its feature set:

- **In a project** — cross-file lookups, project-wide diagnostics,
  workspace symbols, rename, and the index-backed navigation features all apply.
  The files analysed are **exactly the files `bynk` compiles**: every tree in
  the manifest's [`[paths] include`](/reference/tooling/manifest/), with `exclude` honoured,
  read through the compiler's own discovery. A conventional project needs no
  `[paths]` at all — `src/` and, when present, `tests/` are picked up; a flat
  project (`.bynk` at the root) works as-is.
- **Single-file mode (no manifest)** — each buffer is analysed on its own and
  the workspace features are unavailable; diagnostics still work per buffer.

Diagnostics are debounced at `diagnostics_debounce_ms` (the
[`[lsp]` key](/reference/tooling/manifest/) in `bynk.toml`, default 300 ms) — one
generation-based debounce over both project and single-file mode. Every change
bumps a generation, and a scheduled round runs only if it is still the latest
when the delay elapses, so a burst of keystrokes coalesces into a single
analysis. The analysis itself runs off the async runtime; a round already in
flight when a newer edit arrives runs to completion but has its result discarded
(never published) rather than being cancelled. There is a real, if narrow,
window between analysing a round and publishing it — which is exactly why
positions convert against the analysed snapshots rather than the live buffer.

## Internals

The crate is split into focused modules:

| Module | Role |
|---|---|
| `lib.rs` | The server: `Backend`, the per-project state map, the `LanguageServer` impl, request dispatch, advertised capabilities, and `run()`. |
| `main.rs` | Thin binary entry point — `bynk_lsp::run().await`. |
| `position.rs` | Byte-offset ↔ LSP position conversion. |
| `symbols.rs` | Symbol lookups for hover and go-to-definition. |
| `hover.rs` | Hover's resolution ladder — the order the lookups are tried in, as one pure function the handler and its tests share. |
| `index_queries.rs` | Pure queries over the project binding index: references, rename planning and validation, call hierarchy, semantic tokens, code lenses. |
| `completion.rs` | Context detection and candidate generation for completion. |
| `expected_type.rs` | Where completion knows the expected type (`lhs ==`, an annotated `let`, a call argument): the lexical detection and that type's variants. |
| `signature_help.rs` | Call-context detection and signature labels. |
| `inlay_hints.rs` | Inferred-type and ghost `given` hint rendering. |
| `inline_values.rs` | `textDocument/inlineValue`: the variable lookups, named as the emitter names them, that show values beside the code while a debugger is paused. |
| `code_actions.rs` | Quick-fixes from diagnostics' structured suggestions. |
| `organise.rs` | Organise `uses`/`consumes`: the sorted, deduplicated, pruned header as one edit, with unused clauses read from the binding index. |
| `fill_arms.rs` | Fill match arms: collects the checker's per-witness arm suggestions on one `match` into one edit, laid out as `bynk-fmt` prints arms, resolved lazily. |
| `match_to_expect.rs` | Rewrite a case-ending two-arm `match` with an `expect false` arm as `expect … is`: the decline checks and the edit, re-formatted when the file is canonical. |
| `inline.rs` | Inline variable: the binding's uses from the locals index, the shadowing check, and the `let` deletion, re-formatted when the file was canonical. |
| `provider_stub.rs` | Generate provider stub: the unprovided capability (from the index's implementation edges), its operations' signatures, and typed default bodies. |
| `migration_step.rs` | Add migration from version N: the lock's recorded shape against the agent's live `store` shape, the old record type and the step's holes. |
| `fix_all.rs` | Fix all: every lone machine-applicable suggestion in a file, overlapping ones skipped, as one edit. |
| `capability_fixes.rs` | Capability-aware header fixes: add `consumes`, and auto-`uses`/`consumes` for an unresolved name (from the binding index + a fresh reparse). |
| `extract.rs` | Extract-variable: smallest covering expression node, insertion-point tracking through nested blocks, collision-avoiding placeholder naming. Extract-function: same selection, lifted to a new top-level `fn` with free-identifier parameters, capability-free-only, never across a `?`; listed lazily and resolved with a re-check. |
| `locals_nav.rs` | Scope-correct navigation for local bindings. |
| `structure.rs` | Folding and selection ranges from the recovered AST. |
| `document_symbols.rs` | The document-symbol outline. |
| `publish.rs` | The pure publish plan (which files to publish, which to clear). |
| `project.rs` | `bynk.toml` project configuration. |
| `sequence_request.rs` | `bynk/sequenceModel`: the enclosing-handler-at-cursor lookup, the "Show Sequence" CodeLens site list, and the wire-shape conversion from `bynk_ide::sequence::SequenceModel`. |
| `documentation_request.rs` | `bynk/documentationModel`: the whole-file model builder and the wire-shape conversion from `bynk_ide::documentation::DocModel`. |
| `architecture_request.rs` | `bynk/architectureModel`: the project-wide model builder and the wire-shape conversion from `bynk_ide::architecture::ArchModel`, lowering each node/member/edge's span against its own file (not just the request's document). |
| `type_model_request.rs` | `bynk/typeModel`: the project-wide declared-type graph and its wire lowering from `bynk_ide::types::TypeModel`. |
| `boundary_uses_request.rs` | `bynk/boundaryUses`: the type named by position or name, the wire lowering of `bynk_ide::boundary_uses::BoundaryUses`, and the join of each service's contract hash with the deploy ledger's per-environment record. |
| `agent_state_request.rs` | `bynk/agentStateModel`: the enclosing-agent-at-cursor lookup, the per-agent `Show State` lens sites, and the wire shape of `bynk_check::agent_state::AgentStateModel` (re-exported as `bynk_ide::agent_state`). |
| `wire_contract_request.rs` | `bynk/wireContract`: the enclosing-handler-at-cursor lookup and the wire-shape conversion from `bynk_ide::wire_contract::WireContractModel` (and, transitively, `bynk_check::wire::WireModel`), resolving each referenced boundary type's own declaring file through the project index rather than assuming the request's document. |
| `capability_path.rs` | The `given`-entry hover section and the **Show capability path** action, over the checker's `bynk_check::capability_paths` graph. |
| `contract_diff_request.rs` | `bynk/contractDiff`: the wire shape of `bynk_check::analysis::ContractDiff`, the read-only `bynk.deploy.lock` comparison for service contracts, and each change's declaration site through the project index. |
| `explain_request.rs` | `bynk/explain`: the curated explanation as Markdown, and the **Explain** quick fix for curated diagnostics in range. |
| `refined_request.rs` | `bynk/refinedTypeModel`: the refined-type model (clauses lowered through the emitter's own predicate lowering, fixed-seed examples), and the hover section and **Try values…** link. |
| `locked_symbol_request.rs` | `bynk/lockedSymbol`: whether `bynk.schema.lock` records an agent class, an event or a field, and under what name; the lock is read on the request, read-only. |
| `agent_shape_request.rs` | `bynk/agentShape`: an agent's declared `store` shape (`agent_snapshot`) and the lock's shape at its current version, in one wire form; the lock is read on the request, read-only. |
| `transport.rs` | The framing pump between stdin and `tower-lsp`: forwards each client message whose body parses, repairs a lone UTF-16 surrogate escape to U+FFFD, and logs and skips a body that can't be parsed, so one bad message can't end the session. |

## Logging

The server logs to `~/.bynk-lsp.log`; the verbosity is tunable via the
`BYNK_LSP_LOG` environment variable (default `warn`).

## Failures

- **A panic during project analysis** is logged with its message, and the
  editor shows one error saying the project's diagnostics may be out of date.
  It shows once per run of failures, not on every edit, and the next round
  that analyses cleanly replaces the stale diagnostics.
- **A client message that isn't valid JSON** is logged and skipped. One whose
  only fault is a lone UTF-16 surrogate escape (`\udcff`, which
  `JSON.stringify` writes for a lone surrogate) is repaired to U+FFFD and
  delivered.
- **Exit code:** 0 after an orderly `shutdown`, 1 when the session ends any
  other way (the client closes the connection, or sends `exit` without
  `shutdown`), with the reason on stderr.
