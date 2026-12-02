---
level: patch
changelog: The typed-HTML differential counts a formatting element the browser clones (`<a style=""><form><a>`) once, as the one construct it is, so the compiler's blocked-construct list is compared with the browser's per source construct (#4873)
---

## ADR: oracle-counts-clones-once
title: The differential oracle counts a cloned formatting element once
summary: The tree builder copies a formatting element and its attributes; the copy is the same construct and is blocked as its source is

**Context.** The differential oracle compares the constructs a computed policy blocks, as the compiler lists them from the source tokens, with what html5ever finds in the page's tree. The first scheduled run on `main` failed deterministically on `<a style=""><form><a>`: the compiler lists one `style` attribute and the tree holds two. The tree builder clones a formatting element (`a`, `b`, `big`, `code`, `em`, `font`, `i`, `nobr`, `s`, `small`, `strike`, `strong`, `tt`, `u`), attributes included, when it runs the adoption agency algorithm or reconstructs the active formatting elements.

**Decision.** The compiler is unchanged. A clone has exactly the attributes of its source, so every blocked construct in the tree is a copy of one the compiler lists, and a computed policy has no allowance for a `style` or `on*` attribute, so each copy is blocked as its source is. The listing names source locations, one for each construct a reader would fix. The oracle therefore counts a formatting element once however many copies the tree holds: on the tree side by the element's name and attributes, and on the compiler side by the same key over the source tags the listed constructs sit on. Elements that are not formatting elements are always counted, so a missing construct is still found.

**Consequences.** The property still fails when the listing drops a construct (the existing tamper tests, and a new one on a cloned page). The case is kept as a regression seed in `html_template_differential.proptest-regressions`, as a unit test over every formatting element in each cloning shape, and as a fuzz seed. No released version under-reports what a computed policy blocks: the clones add no construct the source does not hold. The reasoning that a copy needs no accounting of its own is pinned by `the_policy_allows_no_inline_attribute_whatever_the_inline_code` in `computed_csp.rs`: the computed policy sets no `style-src-attr` or `script-src-attr`, allows only `'self'` and hashes, and has no `'unsafe-inline'` or `'unsafe-hashes'`, so every `style` and `on*` attribute is blocked, a copy included.
