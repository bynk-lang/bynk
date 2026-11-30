---
level: minor
probes: emit_diagnostics, ts_writes
raises: ts_writes — the new listing renderers and site descriptions build CLI text with `format!`, which the line scanner counts as it counts every `format!` in the crate; none of it is TypeScript
changelog: `bynk check --unsafe-html` has a second section, for each service with `security { csp: computed }`: the constructs in the pages of its unit and the commons it uses that the computed policy blocks (a `style` attribute, an event handler, a `<base href>`, an `<object>`, `<embed>` or `<applet>`, inline speculation rules, and each `Html.unsafe` call, whose markup the compiler does not read), each with its file, line and column. `--format short` prints one line per site and `--format json` one document with `unsafe_html` and `csp_blocked` lists. Experimental, behind `bynk.html.typed`
---

## ADR: typed-html-csp-blocked-listing
title: The listing of what a computed policy blocks is read from the same tokens the policy is made from
summary: How slice 8b of typed HTML reports the constructs `csp: computed` refuses, why it is a listing and not a warning, how it is scoped and positioned, and what it does not claim

**Context.** A computed policy (slice 8a) allows the inline scripts and styles the compiler read, by hash, and nothing else inline. Markup the compiler accepts is therefore refused by a browser in some places: a `style` attribute, an event handler, a `<base href>`, a plugin element, inline speculation rules, and the markup of an `Html.unsafe` call. A service that turns the policy on needs to find them.

**Decision A — a listing, not a warning.** They are reported only by `bynk check --unsafe-html`, in a second section after the `Html.unsafe` calls, not as compile diagnostics. A page that uses them is valid typed HTML, and a project may turn the policy on knowing a handler will stop working; a warning on every build would be noise for the project that has moved on, and an error would make the policy a breaking change to the markup. The listing is the one command a reviewer runs to see what the policy costs.

**Decision B — what is listed, and where.** For each service with `csp: computed`, in the templates and `html"…"` fragments of its unit and of the commons it uses (the closure the policy hashes): a `style` attribute and an event handler attribute on any element; and, in HTML only, a `<base>` with an `href`, an `<object>`, `<embed>` or `<applet>`, and an inline `<script type="speculationrules">` with no `src`; plus every `Html.unsafe` call in those units, marked as markup the compiler does not read. The speculation rules are listed rather than allowed: a browser applies `script-src` to them and the policy has no hash for them, which the 8a ADR recorded. A commons no computed service uses adds nothing, and a service without the policy adds nothing. Each row names its service, so a construct in a commons shared by two services appears under each.

**Decision C — positions.** A construct in a template is at the `<` of its tag, as a line and column in the template file, read from a byte offset the tokeniser records beside the tokens (`Analysis::start_tag_offsets`, so a `Token` stays what a browser tokenises and nothing more). A construct in a fragment is at the start of the fragment literal, since the resolved text has no byte-for-byte map to the source; the row says it is in a fragment. An `Html.unsafe` call is at the call.

**Decision D — forms.** The text form groups by service. `--format short` prints one `path:line:col: …` line per site, an `unsafe-html` line for a call and a `csp-blocked[kind]` line for a construct. `--format json` prints one document, `{"unsafe_html": […], "csp_blocked": […]}`, each construct with a stable `kind` word. The check's own diagnostics stay on stderr in every form.

**Decision E — what is checked.** The differential against `html5ever` gains the property that everything the browser's DOM holds in these kinds (counted by kind, in the right namespace) is in the compiler's list; the list may hold more, since the tree builder drops an element that is not allowed where it is, and a listing that over-reports does no harm where one that under-reports does. Dropping a construct from the list fails it. A behaviour fixture holds each of the six kinds, a commons that is not used, a service with no computed policy, and the three forms. A runtime test pins that no wrapper between `Respond`'s marking and the security headers rewraps the response, so a service's own page keeps its computed policy (the identity of the `Response` is what `ownAnswers` is keyed by).

**What it does not claim.** The list is of constructs the compiler can name, not a promise that the page works: script a template links from a file, an inline handler built by script at run time, and anything a proxied upstream sends are outside it. A page that fetches from another origin is a policy question the computed policy does not answer.

**Consequences.** Turning on `csp: computed` is a command's output away from knowing what to move. Nothing changes for a project that does not use it, and a plain `bynk check` prints no listing.
