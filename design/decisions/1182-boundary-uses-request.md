# 1182 — A per-type request for the boundary entries that reach a type

- **Status:** Accepted (v0.878)

**Context.** `bynk/contractDiff` reports only differences, by design, so an editor cannot answer
"what at the boundary depends on this type?" for entries that have not changed, such as a type in a
locked event that has not changed yet, or in a contract deployed to `production`. The lock does not
help a client: a stored path's type is a shallow structure (`{}`, `|`, `List`, `@N`), not a type name.

**Decision.**

- **Walk the current source, with standing from the lock and the ledger.** For an unchanged entry
  the source shape and the locked shape agree, so reaching the type from the source is exact; for a
  changed entry the source is the shape about to ship, which an impact question asks about. The
  walk is the checker's own contract walk (`contract_compat::shape_of_type`), so refinements,
  generics, recursion (a back-reference closes it) and the callee's namespace are as the checker
  sees them, and names resolve through the same per-unit scope `bynk/typeModel` uses. A type removed
  from source but still locked is already a `bynk/contractDiff` row.
- **A new request, not a parameter on `bynk/contractDiff`.** `contractDiff` answers "what differs"
  for the whole project and is cheap on every refresh; this one is per type and walks every
  boundary shape. Neither payload changes meaning, and an older client ignores the new one.
- **`on call` services and the deploy ledger only.** The ledger records contract hashes for `on call`
  services only; routes are not in a lock, and `bynk/wireContract` already reports which routes
  carry a type.
- **The type by position or by qualified name.** Position suits "Show Impact" at the cursor; a name
  suits a client that already holds a reference. A name wins when both are given.
- **Standing.** An event or agent class is `unchanged` (in the lock, no `bynk/contractDiff` row),
  `changed` (a row) or `notLocked`; with no readable lock there is no standing. A service's
  `deployed` standing is per environment of `bynk.deploy.lock`, by contract hash alone, so a ledger
  from before structures were recorded is read as it is and never guessed at: `unchanged` (the live
  hash is this source's), `changed`, or `notDeployed` (the Worker has no such contract on record).
  An environment whose push recorded no contracts is left out, as `bynk/contractDiff` does (silence
  is not a match). A Worker group's member is found by the group's key, the one the ledger uses.
- **Local state only.** The lock and the ledger are read from the project, read-only, on request;
  nothing is read from an account.
- **Paths** are the lock's own path syntax rooted at the field's name (a `store` field with several
  type arguments numbers them, `lines#0`, `lines#1`, as the lock does), with `{key}` for a map
  type's key, which the lock does not record (it records a map's value only), so a client can show
  where in the entry the type sits.

**Consequences.**

- A client can say "this type is in a locked event that has not changed" and "this type is in a
  contract deployed to `production`", from the language server.
- The positions are the current source's, so a type already removed from source does not appear
  under an entry that still locks it; that is a `bynk/contractDiff` row.
- Not tested here, and a follow-up: the request over JSON-RPC (it is tested through its wire
  lowering, as `bynk/architectureModel` is), and the type named by position (resolved through the
  index, as other requests resolve one).
