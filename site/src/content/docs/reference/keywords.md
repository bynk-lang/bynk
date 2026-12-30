---
title: Keywords
---
<!-- GENERATED FILE — do not edit by hand.
     Source: bynk-syntax/src/keywords.rs (`render_markdown`).
     Regenerate with: BYNK_BLESS=1 cargo test -p xtask --test docs_consistency keywords_reference:: -->

Bynk reserves names in four tiers. The first two are lexer keywords; the third are words the lexer treats as plain identifiers; the fourth are compiler-known type names. Only the **hard keywords** can never be used as an identifier. A last section lists the ambient built-in functions, which reserve nothing.

A hard keyword is still allowed where a name is a *label* rather than a binding, so a field can carry the key a third-party payload uses (`type`, `from`, `self`):

- a record field, a construction initialiser, a record or named pattern field and a variant payload field, when the keyword is followed by `:` (`{ type: String }`, `Account { type: "Org" }`, `Account { type: t, .. }`, `Push(from: String)`). `kind` stays reserved as a variant payload field.
- a member after `.`, a field access or a method call, and a method declaration, when the keyword is on the same line as the `.` (`a.type`, `fn Sorted.from(…)`, `Sorted.from(xs)`).

A keyword is never a parameter, a `let` or lambda binding or a bare reference, so field shorthand is refused: `Account { type, .. }` and `Account { type }` are `bynk.parse.keyword_field_shorthand`. Write `type: type_` in a pattern and `type: <value>` in a construction.

## Hard keywords

Reserved everywhere — these **42** words can never be used as an identifier.

| Keyword | Meaning |
|---|---|
| `Bool` | The boolean base type. |
| `Bytes` | The binary base type — an immutable octet sequence, erased to `Uint8Array` (`Bytes.fromUtf8(s)`). |
| `Decimal` | The exact decimal base type — an arbitrary-precision coefficient with a scale (`1.20d`). |
| `DecodeError` | The decode error type, `Result[T, DecodeError]` from `Json.decode`. Its fields are `kind` (a `DecodeErrorKind`: `Malformed`, `StructuralMismatch`, `RefinementViolation`, …), `path` (e.g. `$.qty`) and `message` (both `String`): write `"\(e.kind) at \(e.path): \(e.message)"`. |
| `Duration` | The time-span base type, in milliseconds (`5.minutes`). |
| `Effect` | The effectful-computation type, `Effect[T]`. |
| `Err` | The error variant of `Result`. |
| `Float` | The floating-point base type. |
| `Instant` | The absolute-time base type, in epoch milliseconds (`Clock.now()`). |
| `Int` | The integer base type. |
| `JsonError` | Deprecated spelling of `DecodeError`; it still compiles, with a warning and an auto-fix. |
| `None` | The empty variant of `Option`. |
| `Ok` | The success variant of `Result`. |
| `Option` | The optional-value type, `Option[T]`. |
| `Result` | The success-or-error type, `Result[T, E]`. |
| `Some` | The present variant of `Option`. |
| `String` | The string base type. |
| `ValidationError` | The error type returned by a refined type's `.of`. Its fields are `field` and `message`, both `String`: write `"\(e.field): \(e.message)"`. |
| `as` | Alias a consumed context (`consumes X as Y`) or a consumed type (`consumes U { T as Y }`). |
| `do` | Perform a unit effect as a statement (`do e` — the binder-free `let _ <- e`). |
| `else` | The alternative branch of an `if`, or what a block produces when a `let` pattern does not match (`let Ok(x) = r else { … }`). |
| `ensures` | Declare a function postcondition — a pure `Bool` clause over the parameters and `result` (`ensures <name>: <pred>`). |
| `enum` | Declare a payloadless sum type (`enum { A, B }`). |
| `expect` | Assert a predicate inside a test case (`expect <bool-predicate>`). |
| `false` | The boolean literal `false`. |
| `fn` | Declare a function. |
| `from` | Name the protocol a service conforms to (`service X from http`). |
| `given` | Declare the capabilities a handler requires. |
| `if` | A conditional expression. |
| `implies` | Logical implication (`P implies Q` ≡ `!P || Q`), used in invariant predicates. |
| `is` | Test a value against a variant pattern, yielding a `Bool`. |
| `let` | Bind a local value (`let x = …`, or `let x <- …` for an effect), or match a pattern with a fallback (`let Ok(x) = r else { … }`). |
| `match` | Pattern-match over a sum type, `Result`, or `Option`. |
| `opaque` | Declare an opaque type, or export a type opaquely. |
| `protocol` | Reserved keyword (protocols are a closed, compiler-known set). |
| `record` | Reserved keyword (records are written `type X = { … }`). |
| `requires` | Declare a function precondition — a pure `Bool` clause over the parameters (`requires <name>: <pred>`). |
| `self` | The current agent instance, inside a handler. |
| `stub` | Stub a consumed capability operation at a test seam (`stub Cap.op(…) returns <v>` / `returns <v> after <d>` / `fails` / `never`). |
| `true` | The boolean literal `true`. |
| `type` | Declare a type: alias, record, sum, opaque, or refined. |
| `where` | Attach refinement predicates to a base type. |

## Contextual keywords

Reserved only in the one position named below; elsewhere (a field, parameter, or other identifier) they are ordinary names.

| Keyword | Meaning |
|---|---|
| `actor` | Declare an actor — a boundary contract a handler consumes via `by`. |
| `adapter` | Declare an adapter — the host boundary (capability contract + binding). |
| `agent` | Declare a stateful, keyed agent inside a context. |
| `asset` | Declare a static file the platform serves, public by construction (`asset name = "path"`). |
| `binding` | Name an adapter's TypeScript binding module (`binding "<module>"`). |
| `capability` | Declare a capability (a dependency interface) in a context, or a distinct instance of a platform resource (`capability Sessions = Kv`). |
| `case` | Declare a test case inside a `suite` (`case "…" { … }`). |
| `commons` | Declare a pure, stateless module of types and functions. |
| `const` | Declare a named constant — a static value of a declared type, in a context or commons (`const MaxRetries: Int = 3`). |
| `consumes` | Declare a dependency on another context's services. |
| `context` | Declare a deployable context (services, agents, capabilities). |
| `cron` | The cron protocol on a service header (`from cron`). |
| `embed` | Declare a project file whose text is a `String` constant, compiled into the code and never served (`embed name = "path"`). |
| `event` | Declare a typed fact a context may emit (`event Name = { fields }`), inside a context. |
| `exports` | Declare which types a context exposes, and how. |
| `http` | The HTTP protocol on a service header (`from http`). |
| `invariant` | Declare an agent invariant — a predicate that must hold of every committed state. |
| `messages` | Declare a message bundle for one locale (`messages "<tag>" { "code" => "template" }`), inside a commons. |
| `on` | Begin a handler declaration (`on call`, `on GET(…)`, `on message`, `on open`/`on close`). |
| `property` | Declare a generative test inside a `suite` (`property "…" { for all … }`). |
| `provides` | Provide an implementation of a capability. |
| `queue` | The queue protocol on a service header (`from queue("name")`). |
| `service` | Declare a service (a group of handlers) in a context. |
| `suite` | Declare a test suite targeting a unit (`suite <target> { case … }`). |
| `transition` | Declare an agent step invariant over the `old`/`new` state pair (`transition <name>: …`). |
| `transparent` | Export a type with its structure visible (`exports transparent { … }`). |
| `uses` | Bring a commons into scope. |

## Contextual words

Not lexer keywords: the lexer treats these as ordinary identifiers, and they carry meaning only in the position each entry describes (inside an agent body or a `migrate` step, for instance). You can still use them as a field, parameter, or other name elsewhere.

| Word | Meaning |
|---|---|
| `advance` | Move the test harness's clock forward in a `case` (`advance Clock by 15.minutes`). |
| `at` | In a `seed` statement, introduces the record a build at an earlier schema version wrote, with each field checked against the lock (`seed Cart("a") at 1 { owner: "ann" }`), and after an `asset` declaration's name, the route it is served at (`asset logo = "logo.png" at "/logo"`); an ordinary name everywhere else. |
| `by` | A clause word only in its positions — naming the actor a handler consumes after the return type or on a service header (`… -> T by <name>: <Actor>`), the actor of a call (`let r <- f() by User("bob")`), and the amount of `advance Clock by <Duration>`; an ordinary name (a parameter, a binding, a field) everywhere else. |
| `derives` | After a type declaration's body, opts the type into a constraint (`type Priority = enum { Low, High } derives Ord`): the type is then ordered by declaration order. |
| `drop` | Inside a `migrate` step, discard a stored field's value on purpose (`drop owner`). |
| `fire` | Run an agent's timer now in a `case`, whether or not one is pending (`fire Basket("b1").expire("o1")`); an ordinary name everywhere else. |
| `fixture` | In a suite, declares a project file's text as a `String` constant for its cases (`fixture issue = "fixtures/issue.json"`): test-only, read from the `fixtures/` folder and never deployed. |
| `key` | The agent's identity field — one per agent; keys the store. |
| `migrate` | An agent's migration step: carries a stored record from an older schema version to the current shape (`migrate from 1 (old: CartV1) { … }`). |
| `par` | Opens a concurrent binding block (`par { let a <- e1  let b <- e2 }`): every effect is issued before any is awaited, and the block completes when all have settled. |
| `private` | Before a `fn`, `type`, `messages`, `asset`, `embed`, `template` or `const` declaration in a commons or context: visible only within its own unit (and that unit's suites), never through `uses` (`private fn helper(…)`). |
| `raw` | In a `seed` statement, introduces the stored record as JSON text, written as given and unchecked (`seed Cart("a") raw "{…}"`); an ordinary name everywhere else. |
| `removed` | Declares an agent class gone (`removed agent Old`): its stored data is deleted at the next deploy, after a named confirmation. |
| `replaces` | Renames an agent class (`agent New replaces Old`): the old class's stored data and schema history move to the new one. After a field's type (`name: T replaces old`, `store name: Cell[T] replaces old`) it renames the field: the old name is read where the field is stored, locked or decoded, and the new one is written. |
| `store` | A persisted agent-state field. |
| `seed` | In a test `case`, write an agent instance's stored record before the case first touches it (`seed Cart("a") raw "{…}"`); the first call then loads it through the real `loadState`, so a `migrate` step runs. An ordinary name everywhere else. |
| `template` | At item position, declares an HTML template read from `embeds/` (`template shell: PageFields = "embeds/page.html"`): its `\(name)` placeholders are checked against the fields record, each escaped for its context, and `shell.fill(fields)` is `Html` (experimental, behind `bynk.html.typed`). An ordinary name everywhere else. |
| `tests` | After `for` in a commons header (`commons shop.kit for tests`): a test-only commons, which only suites and other test-only commons may `uses`, left out of every deployable. |

## Built-in type names

Compiler-known type constructors. They are not lexer keywords — you may use them as an identifier in value position — but they are reserved in type position: a `type` declaration may not reuse one of these names (`bynk.resolve.reserved_builtin_type`).

| Name | Meaning |
|---|---|
| `Asset` | A static file declared by `asset name = "path"`; its `.url` is the content-hashed URL the platform serves it at. |
| `BoundaryRejection` | Why the router refused a request before any handler ran; the parameter of `on rejected`. |
| `Connection` | A held WebSocket connection, `Connection[F]`. |
| `History` | A generated call-history generator, `History[Agent]` (test-only). |
| `HttpResult` | The HTTP handler result type, `HttpResult[T]`. |
| `List` | The immutable list type, `List[T]`. |
| `Map` | The immutable map type, `Map[K, V]`. |
| `Query` | The lazy storage-read type, `Query[T]`. |
| `QueueResult` | The queue handler result type (non-generic). |
| `RequestCookies` | An HTTP handler's read-only view of the request's cookies (`cookies: RequestCookies`). |
| `RequestHeaders` | An HTTP handler's read-only view of the request's headers (`headers: RequestHeaders`). |
| `RequestQuery` | An HTTP handler's read-only view of the request's query string (`query: RequestQuery`). |
| `Set` | The immutable set type, `Set[T]`. |
| `Stream` | The value-over-time primitive, `Stream[T]`. |
| `TokenClaims` | An `Oidc` actor's verified token claims, read through its binder (`who.claims`). |

## Built-in functions

Functions the compiler provides without a declaration. They reserve nothing: a `fn`, parameter or local of the same name shadows the built-in.

| Name | Meaning |
|---|---|
| `todo` | Placeholder for unfinished code, `todo(message: String)`: type-checks anywhere, faults when run, and raises the `bynk.fault.todo` warning so `check --deny-warnings` can refuse it. |
| `unreachable` | Mark a case that cannot happen, `unreachable(message: String)`: type-checks anywhere and faults when evaluated, so a broken assumption is loud instead of masked by a made-up default. |
