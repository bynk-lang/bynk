// #3519 (slice 1b): the adapter that runs a `bynk.html.rewriter` rewriter over markup.
//
// A rewriter is plain data (the steps `HtmlRewriter.on` and `.onEnd` collect), so this module is where
// it meets an engine. There are two, and they take the same handler objects (`on(selector, { element })`,
// `onDocument({ end })`), so the translation from a step to a handler is written once, here:
//
//   - **workerd** has `HTMLRewriter` as a global (lol-html), which rewrites a `Response`;
//   - **plain Node**, where `bynk test` runs every tier, has none, so a test build registers the
//     pinned `html-rewriter-wasm` package (`testing/htmlrewriter.ts`), the same parser compiled to WASM.
//
// `__bynkRewriteHtml` takes the bytes and answers the bytes. Bytes, not a string: an engine may split a
// multi-byte character between chunks, and only the whole output decodes correctly.

/** The `Edit` values a rewriter holds, as the emitted sum type carries them. */
export type RewriteEdit =
  | { readonly tag: "SetAttr"; readonly name: string; readonly value: string }
  | { readonly tag: "SetUrlAttr"; readonly name: string; readonly url: string }
  | { readonly tag: "RemoveAttr"; readonly name: string }
  | { readonly tag: "Before" | "After" | "Prepend" | "Append" | "Replace" | "SetInner"; readonly markup: string }
  | { readonly tag: "BeforeText" | "AfterText" | "PrependText" | "AppendText" | "ReplaceText" | "SetInnerText"; readonly text: string }
  | { readonly tag: "Remove" | "KeepContent" };

/** One step of a rewriter, in the order it was added. */
export type RewriteStep =
  | { readonly tag: "OnElement"; readonly selector: string; readonly edits: readonly RewriteEdit[] }
  | { readonly tag: "OnEnd"; readonly edits: readonly RewriteEdit[] };

/** A rewriter: the steps added so far, in order. The emitted `HtmlRewriter` type is this shape under a brand. */
export interface RewriterValue {
  readonly steps: readonly RewriteStep[];
}

/** The emitted `HtmlRewriter` type: the steps under the brand `bynk.html.rewriter` gives it. */
export type BrandedRewriter = RewriterValue & { readonly __brand: "HtmlRewriter" };

/** `HtmlRewriter.empty()`: no steps, so a page is left as it is. */
export function __bynkRewriterEmpty(): BrandedRewriter {
  return { steps: [] } as unknown as BrandedRewriter;
}

/** `rewriter.on(selector, edits)`: a new rewriter with the step added; the receiver is not changed. */
export function __bynkRewriterOn<R extends RewriterValue>(rewriter: R, selector: string, edits: readonly RewriteEdit[]): R {
  return { steps: [...rewriter.steps, { tag: "OnElement", selector, edits }] } as unknown as R;
}

/** `rewriter.onEnd(edits)`: a new rewriter with the document-end step added. */
export function __bynkRewriterOnEnd<R extends RewriterValue>(rewriter: R, edits: readonly RewriteEdit[]): R {
  return { steps: [...rewriter.steps, { tag: "OnEnd", edits }] } as unknown as R;
}

/** The part of an engine's `Element` the edits use. */
export interface EngineElement {
  before(content: string, options?: { html?: boolean }): unknown;
  after(content: string, options?: { html?: boolean }): unknown;
  prepend(content: string, options?: { html?: boolean }): unknown;
  append(content: string, options?: { html?: boolean }): unknown;
  replace(content: string, options?: { html?: boolean }): unknown;
  setInnerContent(content: string, options?: { html?: boolean }): unknown;
  setAttribute(name: string, value: string): unknown;
  removeAttribute(name: string): unknown;
  remove(): unknown;
  removeAndKeepContent(): unknown;
}

/** The part of an engine's `DocumentEnd` the edits use. */
export interface EngineDocumentEnd {
  append(content: string, options?: { html?: boolean }): unknown;
}

/** What both engines' `HTMLRewriter` accept, so one registration serves both. */
export interface HandlerRegistry {
  on(selector: string, handlers: { element(element: EngineElement): void }): unknown;
  onDocument(handlers: { end(end: EngineDocumentEnd): void }): unknown;
}

const AS_HTML = { html: true } as const;

/** Apply `edit` to `el`: the one place an `Edit` becomes an engine call. */
export function applyEdit(el: EngineElement, edit: RewriteEdit): void {
  switch (edit.tag) {
    case "SetAttr":
      el.setAttribute(edit.name, edit.value);
      return;
    case "SetUrlAttr":
      el.setAttribute(edit.name, edit.url);
      return;
    case "RemoveAttr":
      el.removeAttribute(edit.name);
      return;
    case "Before":
      el.before(edit.markup, AS_HTML);
      return;
    case "After":
      el.after(edit.markup, AS_HTML);
      return;
    case "Prepend":
      el.prepend(edit.markup, AS_HTML);
      return;
    case "Append":
      el.append(edit.markup, AS_HTML);
      return;
    case "Replace":
      el.replace(edit.markup, AS_HTML);
      return;
    case "SetInner":
      el.setInnerContent(edit.markup, AS_HTML);
      return;
    case "BeforeText":
      el.before(edit.text);
      return;
    case "AfterText":
      el.after(edit.text);
      return;
    case "PrependText":
      el.prepend(edit.text);
      return;
    case "AppendText":
      el.append(edit.text);
      return;
    case "ReplaceText":
      el.replace(edit.text);
      return;
    case "SetInnerText":
      el.setInnerContent(edit.text);
      return;
    case "Remove":
      el.remove();
      return;
    case "KeepContent":
      el.removeAndKeepContent();
      return;
    default: {
      // The checker and the emitted `Edit` agree on these names; if they ever drift, skipping an
      // edit silently would be the worse failure, so say so.
      const unknown: never = edit;
      throw new Error(`bynk: unknown rewriter edit ${JSON.stringify(unknown)}`);
    }
  }
}

/**
 * Register `steps` on an engine's rewriter: each `OnElement` as an element handler, in the order the
 * steps were added (so two steps over one element apply in that order), and every `OnEnd` as one
 * document-end handler. The checker only lets `.onEnd` hold appends, so the end handler appends.
 */
export function registerSteps(registry: HandlerRegistry, steps: readonly RewriteStep[]): void {
  const ends: RewriteEdit[] = [];
  for (const step of steps) {
    if (step.tag === "OnElement") {
      registry.on(step.selector, {
        element(el) {
          for (const edit of step.edits) applyEdit(el, edit);
        },
      });
    } else {
      ends.push(...step.edits);
    }
  }
  if (ends.length > 0) {
    registry.onDocument({
      end(end) {
        for (const edit of ends) {
          if (edit.tag === "Append") end.append(edit.markup, AS_HTML);
          else if (edit.tag === "AppendText") end.append(edit.text);
          else throw new Error(`bynk: a document end can only be appended to, not ${edit.tag}`);
        }
      },
    });
  }
}

/** An engine: the steps and the input's bytes in, the rewritten bytes out. */
export type RewriteEngine = (steps: readonly RewriteStep[], input: Uint8Array) => Promise<Uint8Array>;

let testEngine: RewriteEngine | undefined;

/** A test build's engine (`testing/htmlrewriter.ts`), used where the platform has no `HTMLRewriter`. */
export function registerHtmlRewriteEngine(engine: RewriteEngine): void {
  testEngine = engine;
}

interface NativeRewriter extends HandlerRegistry {
  transform(response: Response): Response;
}

/** workerd's own `HTMLRewriter`, when the platform has one. */
function nativeEngine(): RewriteEngine | undefined {
  const ctor = (globalThis as unknown as { HTMLRewriter?: new () => NativeRewriter }).HTMLRewriter;
  if (typeof ctor !== "function") return undefined;
  return async (steps, input) => {
    const rewriter = new ctor();
    registerSteps(rewriter, steps);
    const out = rewriter.transform(new Response(input as unknown as BodyInit));
    return new Uint8Array(await out.arrayBuffer());
  };
}

/** Rewrite `input` with `steps`. A handler error or an engine failure rejects. */
export async function __bynkRewriteHtml(steps: readonly RewriteStep[], input: Uint8Array): Promise<Uint8Array> {
  const engine = nativeEngine() ?? testEngine;
  if (engine === undefined) {
    throw new Error("bynk: this platform has no HTMLRewriter, and no test engine is registered");
  }
  return engine(steps, input);
}

