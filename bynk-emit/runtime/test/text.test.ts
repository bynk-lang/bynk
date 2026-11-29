import { test } from "node:test";
import assert from "node:assert/strict";
import { __bynkJsonForHtml, __bynkLines, __bynkPad, __bynkRepeat } from "../src/text.ts";

// #3978: the String methods whose meaning the language fixes, not the host.

test("padStart and padEnd count code points, and an astral character is one position", () => {
  assert.equal(__bynkPad("42", 6, "0", true), "000042");
  assert.equal(__bynkPad("42", 6, "0", false), "420000");
  // "😀" is two UTF-16 units but one code point: 3 more positions to width 4.
  assert.equal(__bynkPad("😀", 4, "-", true), "---😀");
  // An astral `fill` is one position too, and is never cut in half.
  assert.equal(__bynkPad("a", 3, "😀", true), "😀😀a");
});

test("a multi-character fill is cut to fit, and an already-wide string is unchanged", () => {
  assert.equal(__bynkPad("x", 6, "ab", true), "ababax");
  assert.equal(__bynkPad("x", 6, "ab", false), "xababa");
  assert.equal(__bynkPad("hello", 3, "-", true), "hello");
  assert.equal(__bynkPad("hello", 5, "-", true), "hello");
  assert.equal(__bynkPad("hello", -2, "-", true), "hello");
});

test("an empty fill faults", () => {
  assert.throws(() => __bynkPad("a", 3, "", true), /fill/);
});

test("repeat makes n copies, and a negative count faults", () => {
  assert.equal(__bynkRepeat("ab", 3), "ababab");
  assert.equal(__bynkRepeat("ab", 0), "");
  assert.throws(() => __bynkRepeat("ab", -1), /negative/);
});

test("lines splits on LF and CRLF, not a lone CR, with no empty last line", () => {
  assert.deepEqual(__bynkLines("a\nb\nc"), ["a", "b", "c"]);
  assert.deepEqual(__bynkLines("a\r\nb\r\n"), ["a", "b"]);
  assert.deepEqual(__bynkLines("a\rb"), ["a\rb"]);
  assert.deepEqual(__bynkLines(""), []);
  assert.deepEqual(__bynkLines("\n"), [""]);
  assert.deepEqual(__bynkLines("a\n\nb"), ["a", "", "b"]);
});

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
