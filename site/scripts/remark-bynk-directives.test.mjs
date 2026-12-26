// Tests for the remark plugin's explicit heading ids (`## Heading {#some-id}`),
// run after the typography pass, as Astro runs them.
//
//   node --test site/scripts/remark-bynk-directives.test.mjs

import { test } from "node:test";
import assert from "node:assert/strict";

import remarkParse from "remark-parse";
import remarkSmartypants from "remark-smartypants";
import { unified } from "unified";

import remarkBynkDirectives from "../src/plugins/remark-bynk-directives.mjs";

/** The first heading of `source`: its rendered id, and the text left in it. */
function heading(/** @type {string} */ source) {
  const processor = unified()
    .use(remarkParse)
    .use(remarkSmartypants)
    .use(remarkBynkDirectives, { includeBase: "." });
  const tree = processor.runSync(processor.parse(source), { value: source });
  const node = tree.children.find((n) => n.type === "heading");
  return {
    id: node.data?.hProperties?.id,
    text: node.children.map((c) => c.value ?? "").join(""),
  };
}

test("an explicit id is pinned and leaves the text", () => {
  assert.deepEqual(heading("## Foo & bar {#foo-bar}\n"), { id: "foo-bar", text: "Foo & bar" });
});

test("an id containing dashes the typography pass rewrites is kept as written", () => {
  for (const id of ["foo--bar", "a--b--c", "a---b", "--v0"]) {
    assert.deepEqual(heading(`Text.\n\n## Foo {#${id}}\n`), { id, text: "Foo" });
  }
});

test("the text is still typeset, and a closing sequence is allowed", () => {
  assert.deepEqual(heading("## Foo -- bar {#foo--bar} ##\n"), { id: "foo--bar", text: "Foo — bar" });
});

test("an id after inline code is pinned", () => {
  assert.deepEqual(heading("### `stub` {#59d--stub}\n"), { id: "59d--stub", text: "stub" });
});

test("a heading with no id, or one that isn't an id, is left alone", () => {
  assert.deepEqual(heading("## Foo\n"), { id: undefined, text: "Foo" });
  assert.equal(heading("## Foo {#a.b}\n").id, undefined);
});
