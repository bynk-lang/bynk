// #3519 (slice 1b): the character references a callback's snapshot decodes, as a browser reads an
// attribute value (WHATWG: the named table, numeric references and their replacements, and the rule that
// a name with no `;` is not a reference when a letter, digit or `=` follows it).
import assert from "node:assert/strict";
import { test } from "node:test";
import { __bynkDecodeAttributeValue as decode } from "../src/htmlentities.ts";

const cases: readonly [string, string][] = [
  ["Tom &amp; Jerry", "Tom & Jerry"],
  ["&#106;&#x6A;&#X6a;avascript&colon;x", "jjjavascript:x"],
  ["&lt;&gt;&quot;&apos;", "<>\"'"],
  ["&amp;amp;", "&amp;"], // decoded once, never recursively
  ["&Tab;&NewLine;", "\t\n"], // HTML5 names outside HTML 4: the classic evasions
  ["&notanentity;", "&notanentity;"], // `&not` then a letter: not a reference in an attribute
  ["&not;in", "¬in"],
  ["&notit;", "&notit;"],
  ["&notit", "&notit"],
  ["a&copy=b", "a&copy=b"], // `=` after a no-`;` name: not a reference in an attribute
  ["&copy b", "© b"], // a legacy name with no `;`
  ["&AMP&amp", "&&"],
  ["&#0;&#x110000;&#xD800;", "���"],
  ["&#128;&#x9f;", "€Ÿ"], // the C1 range reads as Windows-1252
  ["&#65", "A"], // the `;` of a numeric reference is optional
  ["&#99999999999999999999;", "�"],
  ["&acE;", "∾̳"], // a name that is two code points
  ["no references", "no references"],
  ["&", "&"],
  ["&#", "&#"],
  ["&#x;", "&#x;"],
  ["&unknown;", "&unknown;"],
];

for (const [input, want] of cases) {
  test(`decode ${JSON.stringify(input)}`, () => {
    assert.equal(decode(input), want);
  });
}

test("the named table is the whole WHATWG table, so no evasion spelling is missed", () => {
  for (const evasion of ["javascript&colon;alert(1)", "java&Tab;script:x", "java&NewLine;script:x", "&#x6A;avascript:x"]) {
    assert.match(decode(evasion).replace(/[\t\n]/g, ""), /^javascript:/);
  }
});
