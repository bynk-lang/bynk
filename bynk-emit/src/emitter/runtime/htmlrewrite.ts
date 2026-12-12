// #3519 (slice 1b): the adapter that runs a `bynk.html.rewriter` rewriter over markup.
//
// The steps a rewriter holds (`htmlrewriter.ts`) meet an engine here. There are two, and they take the
// same handler objects (`on(selector, { element })`, `onDocument({ end })`), so the translation from a
// step to a handler is written once:
//
//   - **workerd** has `HTMLRewriter` as a global (lol-html), which rewrites a `Response`;
//   - **plain Node**, where `bynk test` runs every tier, has none, so a test build registers the
//     pinned `html-rewriter-wasm` package (`testing/htmlrewriter.ts`), the same parser compiled to WASM.
//
// `__bynkRewriteHtml` takes the bytes and answers the bytes. Bytes, not a string: an engine may split a
// multi-byte character between chunks, and only the whole output decodes correctly.
import { Err, Ok, type Result } from "./result.ts";
import type { ElementSnapshot, EmittedRewriter, RewriteEdit, RewriteStep } from "./htmlrewriter.ts";

/** The part of an engine's `Element` the edits use. */
export interface EngineElement {
  readonly tagName: string;
  readonly attributes: Iterable<readonly [string, string]>;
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
 * The tags whose content is raw text, where escaping does nothing: markup put inside one could end it and
 * start script. A callback's edits are not constants, so none of them may put content in one.
 */
const RAW_TEXT_TAGS = new Set(["script", "style"]);
const CONTENT_INSIDE = new Set(["Prepend", "Append", "SetInner", "PrependText", "AppendText", "SetInnerText"]);

/** A callback's edit, judged against the element it was made for. A refusal is the program's fault. */
function checkCallbackEdit(tagName: string, edit: RewriteEdit): void {
  if (RAW_TEXT_TAGS.has(tagName.toLowerCase()) && CONTENT_INSIDE.has(edit.tag)) {
    throw new Error(
      `bynk: a callback cannot put content inside <${tagName.toLowerCase()}> (${edit.tag}): the content of a script or style is raw text, so only a constant edit may add to it`,
    );
  }
}

/** The snapshot a callback is shown. */
function snapshotOf(el: EngineElement): ElementSnapshot {
  return {
    tagName: el.tagName.toLowerCase(),
    attributes: [...el.attributes].map(([name, value]) => ({ name: name.toLowerCase(), value })),
  };
}

/**
 * Register `steps` on an engine's rewriter: each element step as an element handler, in the order the
 * steps were added (so two steps over one element apply in that order), and every `OnEnd` as one
 * document-end handler. The checker only lets `.onEnd` hold appends, so the end handler appends.
 * `onThrow` is told of anything a callback throws or a refused edit, before it reaches the engine: the
 * engine rejects the stream with it, and the caller tells a program's fault from an engine failure.
 */
export function registerSteps(registry: HandlerRegistry, steps: readonly RewriteStep[], onThrow: (e: unknown) => void = () => {}): void {
  const ends: RewriteEdit[] = [];
  for (const step of steps) {
    if (step.tag === "OnElement") {
      registry.on(step.selector, {
        element(el) {
          for (const edit of step.edits) applyEdit(el, edit);
        },
      });
    } else if (step.tag === "OnElementWith") {
      registry.on(step.selector, {
        element(el) {
          try {
            const snapshot = snapshotOf(el);
            for (const edit of step.handler(snapshot)) {
              checkCallbackEdit(snapshot.tagName, edit);
              applyEdit(el, edit);
            }
          } catch (e) {
            onThrow(e);
            throw e;
          }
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
export type RewriteEngine = (
  steps: readonly RewriteStep[],
  input: Uint8Array,
  onThrow?: (e: unknown) => void,
) => Promise<Uint8Array>;

let testEngine: RewriteEngine | undefined;

/** A test build's engine (`testing/htmlrewriter.ts`), used where the platform has no `HTMLRewriter`. */
export function registerHtmlRewriteEngine(engine: RewriteEngine | undefined): void {
  testEngine = engine;
}

interface NativeRewriter extends HandlerRegistry {
  transform(response: Response): Response;
}

/** workerd's own `HTMLRewriter`, when the platform has one. */
function nativeEngine(): RewriteEngine | undefined {
  const ctor = (globalThis as unknown as { HTMLRewriter?: new () => NativeRewriter }).HTMLRewriter;
  if (typeof ctor !== "function") return undefined;
  return async (steps, input, onThrow) => {
    const rewriter = new ctor();
    registerSteps(rewriter, steps, onThrow);
    const out = rewriter.transform(new Response(input as unknown as BodyInit));
    return new Uint8Array(await out.arrayBuffer());
  };
}

/** Rewrite `input` with `steps`. A callback's fault, or an engine failure, rejects. */
export async function __bynkRewriteHtml(
  steps: readonly RewriteStep[],
  input: Uint8Array,
  onThrow?: (e: unknown) => void,
): Promise<Uint8Array> {
  const engine = nativeEngine() ?? testEngine;
  if (engine === undefined) {
    throw new Error("bynk: this platform has no HTMLRewriter, and no test engine is registered");
  }
  return engine(steps, input, onThrow);
}

/** `bynk.html.rewriter`'s `RewriteError`, as the emitted sum carries it. */
export type RewriteErrorValue = { readonly tag: "Unavailable" } | { readonly tag: "Failed"; readonly reason: string };

/**
 * `rewriter.transform(input)`: the rewritten bytes, or why not. A callback that threw (or made an edit the
 * runtime refuses) is the program's fault and is rethrown as it was; any other rejection is the engine's,
 * and is a `Failed` whose reason is the engine's own text, never the input.
 */
export async function __bynkTransform(rewriter: EmittedRewriter, input: Uint8Array): Promise<Result<Uint8Array, RewriteErrorValue>> {
  if ((nativeEngine() ?? testEngine) === undefined) return Err({ tag: "Unavailable" });
  let fault: { readonly error: unknown } | undefined;
  try {
    const out = await __bynkRewriteHtml(rewriter.steps as readonly RewriteStep[], input, (error) => {
      fault ??= { error };
    });
    return Ok(out);
  } catch (e) {
    if (fault !== undefined) throw fault.error;
    return Err({ tag: "Failed", reason: e instanceof Error ? e.message : String(e) });
  }
}

