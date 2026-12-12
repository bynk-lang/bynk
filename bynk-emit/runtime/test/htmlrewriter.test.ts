// #3519 (slice 1b): the `bynk.html.rewriter` adapter, and the conformance corpus that holds the test
// engine (`html-rewriter-wasm`, pinned) to workerd's.
//
// `htmlrewriter_corpus.json` is 25 cases, each an input, the steps a rewriter holds, and the exact
// bytes lol-html produces. The same file runs here on the WASM engine and on workerd's native
// `HTMLRewriter` (`bynk-tests/tests/system/html_rewriter_workerd.rs`), so the two engines are compared
// byte for byte through one set of expected outputs. The pin never receives a Dependabot update: a
// change in workerd's lol-html is found by the workerd run failing, not by a version bump.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { __bynkRewriterEmpty, __bynkRewriterHandle, __bynkRewriterOn, __bynkRewriterOnEnd, type ElementSnapshot, type RewriteEdit, type RewriteStep } from "../src/htmlrewriter.ts";
import { __bynkRewriteHtml, __bynkTransform, registerHtmlRewriteEngine, registerSteps } from "../src/htmlrewrite.ts";
import { __bynkUseWasmHtmlRewriteEngine, wasmRewrite } from "../src/testing/htmlrewriter.ts";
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

test("the corpus has 25 cases", () => {
  assert.equal(corpus.length, 25);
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
  __bynkUseWasmHtmlRewriteEngine();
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

// Callbacks: `handle` and `transform`.
const ok = (r: { tag: string; value?: unknown }) => {
  assert.equal(r.tag, "Ok");
  return dec.decode(r.value as Uint8Array);
};

test("transform: with no engine registered it answers Unavailable", async () => {
  registerHtmlRewriteEngine(undefined);
  const r = await __bynkTransform(__bynkRewriterEmpty(), enc.encode("<p>x</p>"));
  assert.deepEqual(r, { tag: "Err", error: { tag: "Unavailable" } });
});

test("handle: a callback is shown a lower-cased snapshot of each match and its edits are applied", async () => {
  __bynkUseWasmHtmlRewriteEngine();
  const seen: ElementSnapshot[] = [];
  const rewriter = __bynkRewriterHandle(__bynkRewriterEmpty(), "a[href]", (el) => {
    seen.push(el);
    return [{ tag: "SetAttr", name: "data-n", value: String(el.attributes.length) }, { tag: "AppendText", text: "!" }];
  });
  const r = await __bynkTransform(rewriter, enc.encode('<A HREF="/x" Id=k>go</A><a>no</a><a href=/y>b</a>'));
  assert.equal(ok(r), '<A HREF="/x" Id=k data-n="2">go!</A><a>no</a><a href=/y data-n="1">b!</a>');
  assert.deepEqual(seen, [
    { tagName: "a", attributes: [{ name: "href", value: "/x" }, { name: "id", value: "k" }] },
    { tagName: "a", attributes: [{ name: "href", value: "/y" }] },
  ]);
});

test("handle: constant steps and callbacks run in the order they were added", async () => {
  __bynkUseWasmHtmlRewriteEngine();
  let r = __bynkRewriterOn(__bynkRewriterEmpty(), "p", [{ tag: "Append", markup: "1" }]);
  r = __bynkRewriterHandle(r, "p", () => [{ tag: "Append", markup: "2" }]);
  r = __bynkRewriterOn(r, "p", [{ tag: "Append", markup: "3" }]);
  assert.equal(ok(await __bynkTransform(r, enc.encode("<p>x</p>"))), "<p>x123</p>");
});

test("handle: a callback that throws is a fault, rethrown as it was, not a Failed", async () => {
  __bynkUseWasmHtmlRewriteEngine();
  const boom = new Error("handler broke");
  const r = __bynkRewriterHandle(__bynkRewriterEmpty(), "p", () => {
    throw boom;
  });
  await assert.rejects(__bynkTransform(r, enc.encode("<p>x</p>")), (e) => e === boom);
});

test("handle: a callback cannot put content inside a script or style, and that is a Refused result, not a fault", async () => {
  __bynkUseWasmHtmlRewriteEngine();
  for (const [tag, edit] of [
    ["script", { tag: "Append", markup: "</script><script>x()" }],
    ["style", { tag: "SetInnerText", text: "a{}" }],
  ] as const) {
    const r = __bynkRewriterHandle(__bynkRewriterEmpty(), tag, () => [edit]);
    const out = await __bynkTransform(r, enc.encode(`<${tag}>y</${tag}>`));
    assert.equal(out.tag, "Err");
    assert.equal((out as { error: { tag: string } }).error.tag, "Refused");
    assert.match((out as { error: { reason: string } }).error.reason, /raw text/);
  }
  // Around it is fine: the edit lands in the parent, not in the raw text.
  const around = __bynkRewriterHandle(__bynkRewriterEmpty(), "script", () => [{ tag: "Before", markup: "<!-- a -->" }]);
  assert.equal(ok(await __bynkTransform(around, enc.encode("<script>y</script>"))), "<!-- a --><script>y</script>");
});

// The page decides which elements a selector reaches, so a refusal the page causes is a result the program can handle.
test("handle: a broad selector that meets a script the program never saw is a Refused result, not a fault", async () => {
  __bynkUseWasmHtmlRewriteEngine();
  const r = __bynkRewriterHandle(__bynkRewriterEmpty(), "[data-track]", () => [{ tag: "AppendText", text: "id" }]);
  assert.equal(ok(await __bynkTransform(r, enc.encode("<p data-track>a</p>"))), "<p data-track>aid</p>");
  const out = await __bynkTransform(r, enc.encode("<p data-track>a</p><script data-track>x()</script>"));
  assert.deepEqual(out, {
    tag: "Err",
    error: { tag: "Refused", reason: "a callback cannot put content inside <script> (AppendText): the content of a script or style is raw text, so only a constant edit may add to it" },
  });
});

// KeepContent writes an element's source into its parent as it is: for an element whose content is text that
// makes the text markup. Found by running the engine: `<script>var s = "<img onerror=...>"</script>` unwrapped.
test("KeepContent on an element whose content is text is Refused, from a constant step and from a callback", async () => {
  __bynkUseWasmHtmlRewriteEngine();
  for (const tag of ["script", "style", "xmp", "iframe", "noembed", "noframes", "noscript", "textarea", "title"]) {
    const html = `<${tag}><img src=x onerror=alert(1)></${tag}>`;
    const constant = __bynkRewriterOn(__bynkRewriterEmpty(), tag, [{ tag: "KeepContent" }]);
    const callback = __bynkRewriterHandle(__bynkRewriterEmpty(), tag, () => [{ tag: "KeepContent" }]);
    for (const r of [constant, callback]) {
      const out = await __bynkTransform(r, enc.encode(html));
      assert.equal(out.tag, "Err", tag);
      assert.equal((out as { error: { tag: string } }).error.tag, "Refused", tag);
    }
  }
  // An ordinary element unwraps as before.
  const div = __bynkRewriterOn(__bynkRewriterEmpty(), "div", [{ tag: "KeepContent" }]);
  assert.equal(ok(await __bynkTransform(div, enc.encode("<div><b>x</b></div>"))), "<b>x</b>");
});

test("transform: an engine that rejects is a Failed with the engine's text, not the input", async () => {
  registerHtmlRewriteEngine(async () => {
    throw new Error("memory limit exceeded");
  });
  const r = await __bynkTransform(__bynkRewriterEmpty(), enc.encode("secret"));
  assert.deepEqual(r, { tag: "Err", error: { tag: "Failed", reason: "memory limit exceeded" } });
  __bynkUseWasmHtmlRewriteEngine();
});

// A snapshot is what a browser would read: attribute values are decoded.
test("handle: the snapshot's attribute values are decoded, so a callback sees what a browser reads", async () => {
  __bynkUseWasmHtmlRewriteEngine();
  const seen: ElementSnapshot[] = [];
  const r = __bynkRewriterHandle(__bynkRewriterEmpty(), "a", (el) => {
    seen.push(el);
    return [];
  });
  await __bynkTransform(r, enc.encode('<a title="Tom &amp; Jerry" href="java&Tab;script&colon;alert(1)" data-n="&#106;&#x6A;&lt;&quot;">x</a>'));
  assert.deepEqual(seen[0]!.attributes, [
    { name: "title", value: "Tom & Jerry" },
    { name: "href", value: "java\tscript:alert(1)" },
    { name: "data-n", value: 'jj<"' },
  ]);
});

// Entity smuggling: the engine writes an attribute value as given, so the runner escapes its `&`.
test("an attribute value is written as text: its & is escaped, so a browser reads back what was set", async () => {
  __bynkUseWasmHtmlRewriteEngine();
  const evil = "&#106;avascript:alert(1)";
  for (const edits of [
    [{ tag: "SetAttr", name: "title", value: evil }],
    [{ tag: "SetUrlAttr", name: "href", url: evil }],
  ] as const) {
    const constant = __bynkRewriterOn(__bynkRewriterEmpty(), "a", edits);
    const callback = __bynkRewriterHandle(__bynkRewriterEmpty(), "a", () => edits);
    for (const r of [constant, callback]) {
      const out = ok(await __bynkTransform(r, enc.encode("<a>x</a>")));
      assert.match(out, /&amp;#106;avascript:alert\(1\)/);
      assert.doesNotMatch(out, /[^;]&#106;/);
    }
  }
});

// A callback's attribute edits are judged against the element, as typed HTML judges a placeholder.
const refused = async (html: string, selector: string, edit: RewriteEdit, why: RegExp) => {
  __bynkUseWasmHtmlRewriteEngine();
  const r = __bynkRewriterHandle(__bynkRewriterEmpty(), selector, () => [edit]);
  const out = await __bynkTransform(r, enc.encode(html));
  assert.equal(out.tag, "Err", html);
  assert.equal((out as { error: { tag: string } }).error.tag, "Refused", html);
  assert.match((out as { error: { reason: string } }).error.reason, why);
};

test("handle: a callback may not set or remove an attribute that decides how its element is read", async () => {
  const set = (name: string): RewriteEdit => ({ tag: "SetAttr", name, value: "x" });
  const remove = (name: string): RewriteEdit => ({ tag: "RemoveAttr", name });
  await refused('<meta http-equiv="refresh" content="0">', "meta", set("content"), /decides how the rest/);
  await refused('<meta http-equiv="refresh" content="0">', "meta", set("http-equiv"), /decides how the rest/);
  await refused("<meta>", "meta", set("charset"), /decides how the rest/);
  await refused("<script type=module></script>", "script", set("type"), /decides how the rest/);
  await refused("<script></script>", "script", set("language"), /decides how the rest/);
  await refused("<link rel=stylesheet>", "link", set("rel"), /decides how the rest/);
  await refused("<link rel=preload as=style>", "link", remove("as"), /decides how the rest/);
  await refused("<iframe sandbox></iframe>", "iframe", remove("sandbox"), /decides how the rest/);
  await refused("<template></template>", "template", set("shadowrootmode"), /decides how the rest/);
  await refused("<template></template>", "template", set("ShadowRootClonable"), /decides how the rest/);
});

test("handle: those attributes are fine where they decide nothing, and other attributes are fine everywhere", async () => {
  __bynkUseWasmHtmlRewriteEngine();
  // `<meta content>` with no `http-equiv` is only a description.
  const meta = __bynkRewriterHandle(__bynkRewriterEmpty(), "meta", () => [{ tag: "SetAttr", name: "content", value: "a page" }]);
  assert.equal(ok(await __bynkTransform(meta, enc.encode('<meta name="description">'))), '<meta name="description" content="a page">');
  const other = __bynkRewriterHandle(__bynkRewriterEmpty(), "script", () => [{ tag: "SetAttr", name: "nonce", value: "n1" }]);
  assert.equal(ok(await __bynkTransform(other, enc.encode("<script></script>"))), '<script nonce="n1"></script>');
});

test("handle: a callback may not edit an attribute of an element outside the HTML namespace", async () => {
  const edit: RewriteEdit = { tag: "SetAttr", name: "values", value: "x" };
  await refused("<svg><animate attributeName=href></animate></svg>", "animate", edit, /not an HTML element/);
  // The engine reports these as HTML (they are where the parser returns to HTML rules), so they are named.
  await refused("<math><mi></mi></math>", "mi", { tag: "RemoveAttr", name: "mathvariant" }, /not an HTML element/);
  await refused("<svg><foreignObject></foreignObject></svg>", "foreignObject", edit, /not an HTML element/);
  // The same name on an HTML element is fine, and an SVG element's content edits are not attribute edits.
  __bynkUseWasmHtmlRewriteEngine();
  const html = __bynkRewriterHandle(__bynkRewriterEmpty(), "p", () => [edit]);
  assert.equal(ok(await __bynkTransform(html, enc.encode("<p>x</p>"))), '<p values="x">x</p>');
});
