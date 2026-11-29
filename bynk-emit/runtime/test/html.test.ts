import { test } from "node:test";
import assert from "node:assert/strict";
import { __bynkJsonForHtml } from "../src/html.ts";

// #3927 (typed HTML, slice 7): the body of a JSON data block.

const ESCAPED = /[<>&\u2028\u2029]/;

test("__bynkJsonForHtml leaves no markup character and reads back as the same JSON", () => {
  const values: unknown[] = [
    "</script><script>alert(1)</script>",
    "<!--<script ",
    "a & b < c > d",
    "a\u2028b\u2029c",
    { "</script>": ["<", ">", "&"], n: 1, ok: true, none: null },
    ["\u2028", { "\u2029": "&amp;" }],
    "plain",
    "",
    42,
  ];
  for (const v of values) {
    const json = JSON.stringify(v);
    const out = __bynkJsonForHtml(json);
    assert.ok(!ESCAPED.test(out), `no markup character in ${out}`);
    assert.deepEqual(JSON.parse(out), v);
  }
});

test("__bynkJsonForHtml writes each of the five characters as its \\u form, and touches nothing else", () => {
  assert.equal(__bynkJsonForHtml('"<>&\u2028\u2029"'), '"\\u003c\\u003e\\u0026\\u2028\\u2029"');
  assert.equal(__bynkJsonForHtml('{"a":[1,2,"b"]}'), '{"a":[1,2,"b"]}');
});

test("__bynkJsonForHtml keeps a string that spells </script> from ending the block", () => {
  const page = `<script type="application/json">${__bynkJsonForHtml(JSON.stringify("</script><script>x"))}</script>`;
  assert.equal(page.split("</script>").length, 2);
  assert.ok(!page.includes("<script>x"));
});
