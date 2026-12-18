// Tests for check-no-meta-references.mjs: each pattern, each exclusion and the
// allowlist, on small in-memory docs trees, so a change to the checker can't
// quietly stop a check from firing.
//
//   node --test site/scripts/check-no-meta-references.test.mjs

import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { ALLOWLIST, EXCLUDED, findMetaReferences, scanText, scanTree } from "./check-no-meta-references.mjs";

/** @param {Record<string, string>} files */
function tree(files) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "meta-refs-"));
  for (const [rel, text] of Object.entries(files)) {
    const file = path.join(root, rel);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text);
  }
  return root;
}
const kinds = (/** @type {string} */ text) => findMetaReferences(text).map((f) => f.kind);

// --- the three patterns ----------------------------------------------------

test("an ADR reference is found, with or without a hyphen", () => {
  assert.deepEqual(kinds("kept (ADR 0064) for now"), ["adr"]);
  assert.deepEqual(kinds("see ADR-1192."), ["adr"]);
  assert.deepEqual(kinds("An ADR records a decision."), []);
});

test("an issue or PR number is found in prose, in a link and in a code fence", () => {
  assert.deepEqual(kinds("tracked in #1234"), ["issue"]);
  assert.deepEqual(kinds("([#3939](https://example.invalid/issues/3939))"), ["issue"]);
  assert.deepEqual(kinds("(#548)"), ["issue"]);
  assert.deepEqual(kinds("```bynk\ntodo(\"refunds — #1234\")\n```"), ["issue"]);
});

test("a heading anchor, a numeric entity, a hex colour and a longer number are not issue numbers", () => {
  assert.deepEqual(kinds("[§7.3.2](/reference/spec/emission/#732-expressions)"), []);
  assert.deepEqual(kinds("`&#106;avascript:` is text"), []);
  assert.deepEqual(kinds("color: #123456;"), []);
  assert.deepEqual(kinds("C#12 and F#123"), []);
  assert.deepEqual(kinds("## Indexes {#indexes-v093}"), []);
});

test("a v0.N version is found, a heading id without the dot is not", () => {
  assert.deepEqual(kinds("withdrawn at v0.90"), ["version"]);
  assert.deepEqual(kinds("install `v0.330.4`"), ["version"]);
  assert.deepEqual(kinds("tag=vX.Y.Z and v1.0 and 1.0.0-rc.2"), []);
  assert.deepEqual(kinds("{#indexes-v093}"), []);
});

test("every finding carries its line number and the line", () => {
  const found = findMetaReferences("clean\nnot clean (ADR 0123)\n");
  assert.deepEqual(found, [{ kind: "adr", match: "ADR 0123", line: 2, text: "not clean (ADR 0123)" }]);
});

// --- which files are scanned -----------------------------------------------

test("the release notes, the upgrade guide, the generated pages and the blog are out of scope", () => {
  const root = tree({
    "reference/releases/v0-5-0.md": "released at v0.5.0 (#12345)",
    "reference/upgrading.md": "## v0.935.0\nsee ADR 0064",
    "reference/stdlib/bynk.md": "<!-- Generated from `bynk-std`; do not edit. -->\nadded in v0.884",
    "reference/keywords.md": "<!-- GENERATED FILE — do not edit by hand. -->\nsince v0.90",
    "book/guide.md": "clean",
  });
  assert.deepEqual(scanTree(root), []);
});

test("a hit in the Book, the reference or the project docs is reported with its path", () => {
  const root = tree({
    "book/a.md": "one\n(ADR 0075)\n",
    "reference/b.mdx": "since v0.90",
    "project/c.md": "tracked in #4286",
    "index.mdx": "clean",
  });
  const found = scanTree(root).map((f) => `${f.file}:${f.line}:${f.kind}`);
  assert.deepEqual(found, ["book/a.md:2:adr", "project/c.md:1:issue", "reference/b.mdx:1:version"]);
});

test("a file that is not Markdown is not scanned", () => {
  const root = tree({ "book/data.json": "{\"v\": \"v0.1\"}", "book/img.svg": "#123" });
  assert.deepEqual(scanTree(root), []);
});

// --- the allowlist ---------------------------------------------------------

test("an allowlisted line is not reported, and only that line", () => {
  const entry = { file: "book/colours.md", text: "#336", reason: "a CSS colour" };
  const root = tree({ "book/colours.md": "background: #336;\nissue #4286\n" });
  assert.deepEqual(
    scanTree(root, { allowlist: [entry] }).map((f) => f.line),
    [2],
  );
});

test("the allowlist is small, explicit and every entry says why", () => {
  assert.ok(ALLOWLIST.length <= 10, `the allowlist grew to ${ALLOWLIST.length} entries`);
  for (const e of ALLOWLIST) {
    assert.ok(e.file && e.text && e.reason, `incomplete allowlist entry ${JSON.stringify(e)}`);
  }
});

test("scanText ignores nothing but the allowlist", () => {
  assert.equal(scanText("book/x.md", "(ADR 0001)\n", []).length, 1);
  assert.equal(EXCLUDED.length > 0, true);
});
