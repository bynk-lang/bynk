---
level: patch
changelog: Completion inside an `html"…"` hole offers only the locals the hole's context accepts: scalars and `Html` in element text, scalars and never `Html` in an attribute, `Href` alone in a whole-URL attribute (#4726)
---

## ADR: fragment-hole-completion
title: A fragment hole's completion is filtered by the context read from the buffer's text
summary: The context is found lexically, as a template placeholder's is, and the checker's own rule decides what fits

**Context.** §12 says completion inside an `html"…"` hole is ordinary expression completion filtered to the types the context accepts. Slice 5 filtered a template file's placeholders only, and offered every local inside a fragment hole. The context is known to the checker, but a keystroke leaves a buffer with an empty hole that does not parse, so the last good round has no record of the hole to read it from.

**Decision.** The fragment is read from the buffer's own text. The literal that holds the cursor is cut at its holes, each hole is replaced by a name, and the HTML tokeniser judges where the one under the cursor sits, which is how the checker judges it. A local fits when `templates::treatment` accepts its type in that context, the one rule the checker applies, so an offered name is one the checker accepts. A local's type is read from the name the editor shows: the scalars, `Html`, `Href`, `Asset` and the secret types by name, a refined or opaque type through the index's refinement edges, and any other as data. Where the markup refuses the hole, every local is offered, as in a template. The units are built as the checker builds them, and a hole with no `)` yet, the usual state while typing, ends where the word being typed does. Only the locals are filtered; the other candidates at an expression position are unchanged, and a local that is data (a record, a list) is offered in every context, as the expression may go on through a member (`\(item.name)`). A hole whose cursor is past the first word of its expression is ordinary completion.

**Consequences.** The same rule that accepts a hole's value in a build narrows the editor's offer, so the two cannot drift for a scalar, `Html` or `Href`. A local that is data is offered in every context, so a record or list the expression goes on from is never hidden, at the cost of offering one the context would refuse if it were the whole value. The editor cannot tell whether a type has a JSON codec, so a JSON data block also offers a function or capability local the checker would refuse. A type is recognised by name, so a user type that is also called `Html` or `Href` would be read as the one in `bynk.html`; the checker is not affected.
