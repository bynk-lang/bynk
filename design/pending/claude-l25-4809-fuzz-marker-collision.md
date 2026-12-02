---
level: patch
changelog: The typed-HTML fuzz and differential oracle no longer takes a marker string already in a template for the placeholder it filled in, which the first scheduled fuzz run read as a context disagreement (#4809)
---

## ADR: oracle-fresh-markers
title: The HTML differential oracle chooses its marker strings from ones the input does not contain
summary: A literal that equals a marker made the oracle find it as the placeholder; the tokeniser was right

**Context.** The differential oracle (`bynk-check/tests/support/html_oracle.rs`, used by the `html_template_differential` tests and the `template` fuzz target) fills each placeholder with a marker string, parses the result with html5ever and requires the marker to be where the tokeniser said the placeholder is. A template that already holds a marker as its own text puts it in the tree twice. The first scheduled fuzz run after #4760 found `<scripp type="applicazqmark0q/json">\(a\(b)/script>`: the literal `type` held `zqmark0q`, the marker for placeholder 0, so the oracle found it in an attribute and in the element text, and blamed the tokeniser, which was right (the placeholder is element text of the unknown element `<scripp>`).

**Decision.** Each string the oracle looks for (the placeholder marker, the host a URL placeholder tries to choose, and the text and attribute word that follow a fragment) is built from a prefix that neither the text under test nor the tree a browser makes of it contains, lengthened until it does not. The tree is checked too because a character reference decodes to the characters it names: `zq&#109;ark0q` in an attribute is the marker in the tree though it is not in the text. The crash input is kept as a regression test in `html_template_differential.rs`, and in `fuzz/seeds/template`, which `seed-corpus.sh` copies into the corpus, since the corpus directory itself is not in the tree.

**Consequences.** The oracle cannot read a template's own text as a placeholder. No compiler code changed: the markers exist only in the test oracle, so no released version emitted a wrong escape for any template.
