// #3519 (slice 1b): the `bynk.html.rewriter` adapter, and the conformance corpus that holds the test
// engine (`html-rewriter-wasm`, pinned) to workerd's.
//
// `htmlrewriter_corpus.json` is 24 cases, each an input, the steps a rewriter holds, and the exact
// bytes lol-html produces. The same file runs here on the WASM engine and on workerd's native
// `HTMLRewriter` (`bynk-tests/tests/system/html_rewriter_workerd.rs`), so the two engines are compared
// byte for byte through one set of expected outputs. The pin never receives a Dependabot update: a
// change in workerd's lol-html is found by the workerd run failing, not by a version bump.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { __bynkRewriterEmpty, __bynkRewriterOn, __bynkRewriterOnEnd, type RewriteStep } from "../src/htmlrewriter.ts";
import { __bynkRewriteHtml, registerSteps } from "../src/htmlrewrite.ts";
import { useWasmHtmlRewriteEngine, wasmRewrite } from "../src/testing/htmlrewriter.ts";
// @ts-ignore TS2307 when the package is not installed
import { HTMLRewriter } from "html-rewriter-wasm";

interface Case {
  readonly name: string;
  readonly input: string;
  readonly steps: readonly RewriteStep[];
  readonly expected: string;
}
const corpus: readonly Case[] = JSON.parse(readFileSync(new URL("./htmlrewriter_corpus.json", import.meta.url), "utf8"));
const enc = new TextEncoder();
const dec = new TextDecoder();

test("the corpus has 24 cases", () => {
  assert.equal(corpus.length, 24);
});

for (const c of corpus) {
  test(`corpus: ${c.name}`, async () => {
    const out = await wasmRewrite(c.steps, enc.encode(c.input));
    assert.equal(dec.decode(out), c.expected);
  });
}

// Chunking: writing the input in 1-, 3- and 7-byte pieces gives the whole-input output, byte for byte,
// including where a piece ends inside a multi-byte character.
for (const piece of [1, 3, 7]) {
  test(`chunking: every corpus case in ${piece}-byte pieces matches the whole input`, async () => {
    for (const c of corpus) {
      const whole = await wasmRewrite(c.steps, enc.encode(c.input));
      const pieces = await wasmRewrite(c.steps, enc.encode(c.input), piece);
      assert.deepEqual(pieces, whole, c.name);
    }
  });
}

test("the engine's output is bytes: a multi-byte character is whole, not decoded per chunk", async () => {
  const out = await wasmRewrite([], enc.encode("<p>日本語</p>"), 1);
  assert.equal(dec.decode(out), "<p>日本語</p>");
});

test("__bynkRewriteHtml uses the registered test engine where there is no HTMLRewriter global", async () => {
  useWasmHtmlRewriteEngine();
  const out = await __bynkRewriteHtml([{ tag: "OnElement", selector: "p", edits: [{ tag: "SetAttr", name: "k", value: "v" }] }], enc.encode("<p>x</p>"));
  assert.equal(dec.decode(out), '<p k="v">x</p>');
});

// Ordering: steps apply in the order they were added, and a step's edits in the order they were written.
test("ordering: two steps over one element, and the edits within a step, run in order", async () => {
  const steps: RewriteStep[] = [
    { tag: "OnElement", selector: "p", edits: [{ tag: "Append", markup: "1" }] },
    { tag: "OnElement", selector: "p", edits: [{ tag: "Append", markup: "2" }, { tag: "Prepend", markup: "A" }] },
    { tag: "OnElement", selector: "p", edits: [{ tag: "Prepend", markup: "B" }] },
  ];
  assert.equal(dec.decode(await wasmRewrite(steps, enc.encode("<p>x</p>"))), "<p>BAx12</p>");
  const reversed = [...steps].reverse();
  assert.equal(dec.decode(await wasmRewrite(reversed, enc.encode("<p>x</p>"))), "<p>ABx21</p>");
});

test("ordering: every OnEnd edit appends at the end of the document, in the order added", async () => {
  const steps: RewriteStep[] = [
    { tag: "OnEnd", edits: [{ tag: "Append", markup: "1" }] },
    { tag: "OnElement", selector: "p", edits: [{ tag: "Append", markup: "p" }] },
    { tag: "OnEnd", edits: [{ tag: "AppendText", text: "<2>" }] },
  ];
  assert.equal(dec.decode(await wasmRewrite(steps, enc.encode("<p>x</p>"))), "<p>xp</p>1&lt;2&gt;");
});

// Throwing: a handler that throws fails the stream with its own error, and the engine's memory is freed.
test("throwing: a handler's error rejects the rewrite", async () => {
  const sink: Uint8Array[] = [];
  const rewriter = new HTMLRewriter((c: Uint8Array) => sink.push(c.slice()));
  try {
    rewriter.on("p", {
      element() {
        throw new Error("handler broke");
      },
    });
    await assert.rejects(async () => {
      await rewriter.write(enc.encode("<p>x</p>"));
      await rewriter.end();
    }, /handler broke/);
  } finally {
    rewriter.free();
  }
});

test("throwing: wasmRewrite rejects with the engine's own error, and the next rewrite still works", async () => {
  // An attribute name the engine refuses makes `setAttribute` throw inside the element handler.
  const bad: RewriteStep[] = [{ tag: "OnElement", selector: "p", edits: [{ tag: "SetAttr", name: "a b", value: "v" }] }];
  await assert.rejects(wasmRewrite(bad, enc.encode("<p>x</p>")), (e: Error) => e instanceof Error && !/recursive use/.test(e.message));
  // The engine was freed on the way out (a second failure would say it was still in use).
  assert.equal(dec.decode(await wasmRewrite([], enc.encode("<p>x</p>"))), "<p>x</p>");
});

test("throwing: an edit the adapter does not know rejects instead of applying nothing", async () => {
  const unknown = [{ tag: "OnElement", selector: "p", edits: [{ tag: "Nonsense" }] }] as unknown as RewriteStep[];
  await assert.rejects(wasmRewrite(unknown, enc.encode("<p>x</p>")), /unknown rewriter edit/);
});

test("throwing: an OnEnd edit other than an append rejects", async () => {
  const bad: RewriteStep[] = [{ tag: "OnEnd", edits: [{ tag: "Remove" }] }];
  await assert.rejects(wasmRewrite(bad, enc.encode("<p>x</p>")), /can only be appended to/);
});

test("registerSteps registers one end handler for all OnEnd steps", () => {
  const seen: string[] = [];
  const registry = {
    on: (selector: string) => void seen.push(`on:${selector}`),
    onDocument: () => void seen.push("onDocument"),
  };
  registerSteps(registry as never, [
    { tag: "OnEnd", edits: [{ tag: "Append", markup: "a" }] },
    { tag: "OnElement", selector: "b", edits: [] },
    { tag: "OnEnd", edits: [{ tag: "Append", markup: "c" }] },
  ]);
  assert.deepEqual(seen, ["on:b", "onDocument"]);
});

test("the builders add steps in order and leave the receiver as it was", async () => {
  const empty = __bynkRewriterEmpty();
  const one = __bynkRewriterOn(empty, "p", [{ tag: "Append", markup: "1" }]);
  const two = __bynkRewriterOnEnd(one, [{ tag: "Append", markup: "end" }]);
  assert.deepEqual(empty.steps, []);
  assert.equal(one.steps.length, 1);
  assert.deepEqual(two.steps.map((s) => s.tag), ["OnElement", "OnEnd"]);
  assert.equal(dec.decode(await wasmRewrite(two.steps, enc.encode("<p>x</p>"))), "<p>x1</p>end");
});
