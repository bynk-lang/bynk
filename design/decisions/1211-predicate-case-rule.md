# 1211 — The predicate case rule: capitalised names are closed constructors or descriptors, lowercase names are ordinary value expressions

- **Status:** Accepted (v0.885.1)

- **Provenance:** The envelope-refinement track, slice 0 ([#4865](https://github.com/bynk-lang/bynk/issues/4865)); track decision D13 and its audit, maintainer's ruling of 2 December 2026. The rule was followed provisionally by `IsContext`, `Dmarc`, `.claims` and `ApiKey`; this record states it before anything is frozen.
- **Relates:** ADR 0189 (the three predicate tiers), ADR 0901, ADR 0994, ADR 1048.

**Context.** The language reads a predicate-position name as either a closed compiler-known construct or an ordinary expression, and a reader needs to tell which from the spelling alone. Two names broke the habit, which is plausibly why they read as tier 3 when they were tier 2.

**Decision.** The rule governs the **head** of a predicate: the name a predicate call or descriptor is spelled with. A **capitalised** head names a closed compiler-known constructor or descriptor (`Matches`, `NonEmpty`, `IsContext`, `Dmarc`, and the rest of the lists below) and is never a user-defined function. A **lowercase** head is an ordinary value expression: a binding, a field, a function or a method. A closed compiler-known check must not be spelled lowercase, and an ordinary function or method must not be spelled capitalised. Capitalised *values* (sum variants such as `Some`, `None` and `DmarcPass`, and upper-camel constants under ADR 0678, including a constant standing as a refinement argument under ADR 0945) are not predicate heads and keep their own case rules.

**The audit.** Method: every parser site that takes a predicate after `where` (`bynk-syntax/src/parser`: the type, `opaque` type and record-field refinements, the match/`is` pattern guard, the `for all … where` filter, the match-arm `if` guard of ADR 0169, and the actor refinement), plus the three closed-predicate recognisers in the checker (`parse_claim_predicate`, `parse_caller_predicate`, `parse_sender_predicate` in `bynk-check/src/actors.rs`), plus the tree-sitter `predicate_name` list. The contract positions (`requires`, `ensures`, `invariant`, `transition`, `expect`) take the open tier-3 expression and so contain only ordinary lowercase value expressions.

| Position | Names | Spelling | Conforms |
|---|---|---|---|
| Type, `opaque` type, record-field and pattern-guard refinement (tier 1) | `Matches`, `InRange`, `AtLeast`, `AtMost`, `MinLength`, `MaxLength`, `Length`, `NonNegative`, `Positive`, `NonEmpty`, `IsoDate`, `Cron` | capitalised | Yes |
| Actor refinement over `Bearer` (tier 2, claim) | `hasClaim`, `claimEquals` | **lowercase** | **No: the only violations.** Both are closed compiler-known checks spelled as ordinary calls. Deprecated by the slice that opens the predicate and retired by the removal slice |
| Actor refinement over `Caller` or `Producer` | `IsContext` | capitalised | Yes. Its arguments are lowercase dotted context paths (`shop.admin`); they are names resolved against the call graph, not predicate heads, so the rule does not apply to them |
| Actor refinement over `Sender` | `Dmarc` | capitalised | Yes. Its arguments are the capitalised `DmarcVerdict` variants |
| Combinators in every closed form | `&&`, `\|\|`, `!` | operators | Not names; shared with tier 3 |
| `for all … where`, match-arm `if` guards (ADR 0169), `requires`, `ensures`, `invariant`, `transition`, `expect` (tier 3) | any pure `Bool` expression | lowercase value expressions | Yes: ordinary expressions by construction |

No other lowercase name in predicate position is a closed compiler-known construct, and no capitalised head names an ordinary function or method: the capitalised heads are exactly those in the first, third and fourth rows. After the removal slice the table has no violating row. Under the open admission predicate, `identity`, `claims` and (with the envelope clause) the declared envelope field names are ordinary lowercase bindings, which is what the rule requires.

**Consequences.** The rule is a frozen-surface commitment. A future closed descriptor (for example a mTLS check) must be capitalised, and a future ordinary predicate helper lowercase.
