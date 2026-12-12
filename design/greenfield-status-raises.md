<!-- GENERATED, APPEND-ONLY — written by `cargo xtask stamp --apply` (xtask/src/stamp.rs) at merge, one row per growth probe an increment raises with its `raises` frontmatter (#3679).
     `from` is the probe's committed leading count before the stamp and `to` the live count the stamp commits; a PR that moves no growth probe upward writes nothing here. Do not hand-edit. -->

# Growth-probe raises

| Probe | From | To | Version | PR | Reason |
|---|---|---|---|---|---|
| emit_abi_shapes | 119 | 123 | v0.937.0 | #5406 | the std adapter now declares `TlsConn`, `TcpConn`, `TcpError` and `Tcp`, each a new shape in the emitted ABI (#3518) |
| deploy_ledger_writes | 1 | 2 | v0.918.13 | #5218 | `bynk lock forget-split` (#5210) removes one split record from bynk.deploy.lock by hand: a second ledger write beside apply's and revert's, which cannot go through apply's LedgerWriter because the command holds no plan and writes nothing to the account |
| ts_writes | 518 | 519 | v0.915.0 | #5175 | the system seed helper is authored test-runtime TypeScript (agent_seed.ts) whose namespace hook writes through the harness state, with no typed emitter node for it (#5157) |
| ts_writes | 514 | 520 | v0.884.0 | #4790 | the routing table's per-route guard is JSON the emitter writes as text, like the table itself (#3898) |
| ts_writes | 487 | 514 | v0.865.0 | #4743 | the new listing renderers and site descriptions build CLI text with `format!`, which the line scanner counts as it counts every `format!` in the crate; none of it is TypeScript |
| ts_writes | 487 | 514 | v0.856.2 | #4703 | the publisher's producer binding adds one `__QueueProducer` entry to the generated `Env` interface, written as a typed member by the existing binding table |
| ts_writes | 487 | 514 | v0.856.0 | #4699 | `html"…"` lowers in a new emitter module that builds the fragment's TypeScript (a template literal with each hole written through its escape) with the same `TsExpr` nodes a template's function uses |
| ts_writes | 487 | 514 | v0.854.2 | #4694 | the reserved `__bynkCheck` member is one more emitted member in the runtime's std output |
| ts_writes | 487 | 514 | v0.848.0 | #4658 | the event-queue entry passes two string values the runtime compares, not TypeScript text: a subscriber's qualified name (`<context>.<service>`, the D11 claim's consumer) and its queue's environment-qualified prefix (`<queue>-`); and the event driver's name `__sysdrive_event_<svc>` has one home in `harness_names`, as its siblings do; identifiers and string literals are strings in `bynk-ts`, so there is no typed node to build them from (#3898) |
| emit_abi_shapes | 118 | 119 | v0.841.0 | #4583 | the D1 binding imports `__bynkDecimalToString` from the runtime, because a `SqlValue.Numeric` binds as its canonical decimal text |
| ts_writes | 487 | 514 | v0.834.1 | #4617 | the agent-move variants name each forward's entry and miss test (`__fwdN`, `__fwdMissN`, as the member table already names `__mN`) and head the receive and stub entries with a comment naming the moving context and its scripts; `TsStmt::comment` takes text and identifiers are strings, so there is no typed node to build them from (#3565) |
| ts_writes | 486 | 487 | v0.806.0 | #4519 | the test double of `Ai` carries one text write, the `generateJson` member that `Ai.generateValue[T]` is lowered over, which is not an operation of `Ai` and so cannot be a stub clause (#4099) |
| ts_writes | 486 | 487 | v0.800.0 | #4508 | `object_key` quotes a wire name that is not an identifier as a TypeScript string literal, with one `format!` for a control character's escape; the name is data from the declaration, not authored TypeScript text |
| ts_writes | 481 | 486 | v0.792.0 | #4503 | `checked_callees` in bynk-driver builds a refusal message with `format!`, an error-message line the text-level scanner counts as a TypeScript write (the same one-site over-count the probe documents for struct-field labels); it writes no TypeScript (#4105) |
| ts_writes | 481 | 486 | v0.791.0 | #4481 | the stored-record rename statement names its `typeof <src>` cast type with `format!`, as the neighbouring emitted names are; no TypeScript text is written |
| ts_writes | 481 | 486 | v0.785.0 | #4464 | the `writeValue` lowering builds its data point as a TypeScript node and one text write of the `Cap.writeValue` trace-step target, the first typed-point lowering over `write` (#4105) |
| emit_abi_shapes | 115 | 118 | v0.776.0 | #4472 | the platform bindings now import `Secret` from the bynk module to wrap what they read, three more binding-to-emitter name couplings (#4111) |
| ts_writes | 481 | 486 | v0.776.0 | #4472 | the Secret runtime wrapper's constructors (`__bynkSecret(value) as Secret`) are two more emitted casts, in `Secret.of` and `unsafe`; there is no typed node for a branded wrapper yet (#4111) |
| ts_writes | 481 | 486 | v0.771.0 | #4452 | two new codec identifiers (`__<field>$ms`, and the map decoder's self-call) are built with `format!`, as the neighbouring codec names are; no TypeScript text is written |
| emit_abi_shapes | 109 | 115 | v0.764.0 | #4435 | the `bynk.cloudflare` binding's `WorkersQueue` imports three more runtime names (`signQueueMessage`, `edgeKeyOf`, `EDGE_TO_PREFIX`) to sign a Bynk producer's messages under the call edge's key |
| emit_abi_shapes | 109 | 115 | v0.760.0 | #4404 | the three Logger bindings import `withTraceField` from the runtime to put the request's trace on a structured record, and each is one more name in the bindings' runtime surface |
| ts_any | 21 | 23 | v0.759.0 | #4422 | the identity route's verify result and run step carry the actor's principal, whose concrete type (the handler's own actor-deps shape) cannot be spelt at that seam; two `any` sites, the same shape the event wrapper keeps (#3926) |
| ts_writes | 475 | 481 | v0.759.0 | #4422 | the verify step's return type and the entry's refusal guards are spelt as TS text, the same shape the neighbouring actor wrappers keep (#3926) |
| ts_writes | 475 | 481 | v0.755.0 | #4432 | the generated client gains an EventSource function per streaming GET route (#3918) |
| ts_writes | 475 | 481 | v0.751.0 | #4425 | the queue entry builds a sum consumer's resolved actor (`const __who = { tag: … }`) from the verified signer, one more generated-TypeScript write, as the call entry does for its sum |
| ts_writes | 475 | 481 | v0.749.1 | #4421 | the emitter spells a qualified type's codec helper names (`__serialise_lib_x_Status`) with a `format!` in `codec_names`, as the other codec names are spelt (#4403) |
| ts_writes | 473 | 475 | v0.749.0 | #4420 | Streaming gains an optional heartbeat interval and the SSE body writes comment lines while idle (#3918) |
| ts_writes | 473 | 475 | v0.745.0 | #4392 | the SSE framer in the runtime's http.ts now frames a structured event (#3918) |
| emit_abi_shapes | 104 | 109 | v0.742.0 | #4406 | the `WorkersR2` binding names five more types (`R2GetIf`, `R2List`, `R2Partial`, `R2Range`, `R2Read`) that the new operations take and return (#4049) |
| ts_writes | 473 | 475 | v0.730.0 | #4376 | two more HttpResult statuses in the runtime's status tables (#3917) |
| ts_writes | 473 | 475 | v0.727.0 | #4367 | the qualifier's namespace text, as for ts_raw_sites_emit (#4045) |
| ts_writes | 471 | 473 | v0.692.0 |  | the security policy literal carries two more typed string fields, the HTML CSP and referrer policy (#3923) |
| ts_writes | 470 | 471 | v0.674.0 | #4249 | the typed headers decoder is built as typed nodes in the entry emitter (#3911) |
| ts_writes | 467 | 470 | v0.670.0 | #4241 | the typed path-parameter decoder and the enum segment of the system driver URL are built as typed nodes in the entry and driver emitters (#3910) |
| ts_writes | 462 | 467 | v0.662.1 |  | the route's `applyChallenge` wrap and the upgrade's challenge array are built as typed nodes in the entry emitter (#3914) |
| ts_writes | 458 | 464 | v0.640.70 |  | 6 `format!` lines of hand-laid JSON (the group inspect listing and agents manifest, which `serde_json::to_string_pretty` wrote before the code moved into `bynk-emit`); they write JSON, not TypeScript |
| ts_writes | 514 | 517 | v0.640.60 | #4070 | the block renderer's three `format!` calls moved from the CLI (`bynk/src/deploy/config.rs`) into `bynk-emit` (1C.2); they write TOML, not TypeScript, and are not new |
| testgen_print_calls | 43 | 44 | v0.640.42 | #4055 | moved from production emission (1B.2b), not new |
| ts_raw_sites_emit | 4 | 6 | v0.640.38 | #4030 | reclassified from ts_raw_sites_testgen: the production commons barrel (sum unchanged) |
| verbatim_sites | 13 | 14 | v0.640.1 |  | the `Form.decode`/`Form.encode` field-spec table is `workers_entry` source text for the router's own array literal, so it is one foreign-text carrier (`VerbatimOrigin::FormFieldSpecs`, built at the single site `form_field_specs`) (#3736) |
| ts_any | 39 | 40 | v0.639.30 | #3764 | the list kernel's two `any` fallbacks (a checked `traverseTry` shape and a `sequenceAll`/`sequenceTry` shape that are absent) were the text `any`, which the probe does not see; they are now one `TsType::named("any")` in `lower_list.rs` (`any_ty`), kept at the same points as #3719 Decision D requires, and fall when the `1A.fallback` slice removes them |
| ts_any | 38 | 39 | v0.639.28 | #3762 | the node form of the test-scaffold refined brand (`unchecked_construct_test_node`, `TsType::named("any")`) sits beside the text `unchecked_construct_test`, which the driver's `property_generators.rs` still calls; the cast itself is unchanged (P7.2) and the count falls when those callers convert |
