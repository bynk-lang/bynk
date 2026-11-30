# 1168 — One JSON Schema derivation, in bynk-check, parameterised by how a named type is published

- **Status:** Accepted (v0.860.3)

**Context.** #4538, part A. Two places derived JSON Schema from Bynk types: `ai_schema` in `bynk-check`, which inlines every named type and refuses a schema over 32 KiB, and the OpenAPI renderer in `bynk`. #4519 added a drift test between them and it named what differs on purpose. The two cannot share code while one lives in each crate, and the richer derivation, over `bynk_check::wire`'s model, is the OpenAPI one.

**Decision.** The renderer's derivation, its `plain` and `wire_names` modules, the refinement-to-schema lowering and the pattern folding move into `bynk_check::json_schema` unchanged. What `bynk openapi` decided at the call site becomes three parameters: a `Names` gives a wire name the definition it is published under (the OpenAPI document's unit-qualified and `.plain` names stay in `bynk`), a `Defs` collects the definitions (the document's `components/schemas`), and a prefix says where a definition lives (`#/components/schemas/`). `bynk-check` gains a `serde_json` dependency, which the derivation builds its schemas from. `bynk openapi` calls the shared derivation, and keeps what is its own: a path parameter's schema, the operations, the security schemes and the YAML.

**Consequences.** No output changes: the OpenAPI goldens, the wire-drift test and the `ai_schema` drift test pass as they were, so no document consumers see a difference and nothing is `breaking:`. `ai_schema` is not touched here; it derives through the shared code, with `$defs`, in the next part.
