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
import { __bynkDecodeAttributeValue } from "./htmlentities.ts";
import type { ElementSnapshot, EmittedRewriter, RewriteEdit, RewriteStep } from "./htmlrewriter.ts";

/** The part of an engine's `Element` the edits use. */
export interface EngineElement {
  readonly tagName: string;
  readonly namespaceURI: string;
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

/**
 * An attribute value as the markup must write it. The engine writes a value as given (it escapes only the
 * quote), so a value of `&#106;avascript:` would be read by a browser as `javascript:`. A value here is
 * text, not markup, so its `&` is escaped and a browser reads back exactly the text.
 */
function attributeValue(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/"/g, "&quot;");
}

/**
 * Elements whose content a parser reads as text, not tags: raw text (`script`, `style`, `xmp`, `iframe`,
 * `noembed`, `noframes`, `noscript`) and escapable raw text (`textarea`, `title`), and `plaintext`. Unwrapping
 * one (`KeepContent`) would write that text into the parent, where it is read as markup.
 */
const CONTENT_IS_TEXT = new Set(["script", "style", "xmp", "iframe", "noembed", "noframes", "noscript", "textarea", "title", "plaintext"]);

/** Apply `edit` to `el`: the one place an `Edit` becomes an engine call. */
export function applyEdit(el: EngineElement, edit: RewriteEdit): void {
  switch (edit.tag) {
    case "SetAttr":
      el.setAttribute(edit.name, attributeValue(edit.value));
      return;
    case "SetUrlAttr":
      el.setAttribute(edit.name, attributeValue(edit.url));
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
      // The engine writes the element's source into its parent as it is. For an element whose content is not
      // markup (raw text, or text a parser does not read as tags) that turns text into live markup.
      if (CONTENT_IS_TEXT.has(el.tagName.toLowerCase())) {
        throw new RefusedEdit(
          `KeepContent cannot unwrap <${el.tagName.toLowerCase()}>: its content is text, and writing it into the parent would make it markup`,
        );
      }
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

/**
 * An edit the runtime refuses because of the element it met, which the page decides (a broad selector meets
 * a `<script>` the program never saw). It is not the program's fault, so `transform` answers it as a
 * `Refused` result and does not throw.
 */
export class RefusedEdit extends Error {}

const HTML_NAMESPACE = "http://www.w3.org/1999/xhtml";
/**
 * Elements that exist only in SVG or MathML but that the engine reports in the HTML namespace (they are
 * where the parser switches back to HTML rules), so the namespace alone would let their attributes through.
 */
const FOREIGN_ONLY_TAGS = new Set(["foreignobject", "mi", "mo", "mn", "ms", "mtext", "annotation-xml"]);
const ATTRIBUTE_EDITS = new Set(["SetAttr", "SetUrlAttr", "RemoveAttr"]);

/**
 * The attributes whose value decides how the rest of an element is read, so a callback may not set or
 * remove them: typed HTML refuses a placeholder in each (`decides_another` in
 * `bynk-check/src/html_template/tokeniser.rs`, which a test holds this list to). `<meta content>` beside
 * `http-equiv` is the same (a refresh to another URL), and is judged from the element's attributes.
 */
const DECIDES_ANOTHER: readonly (readonly [string, string])[] = [
  ["script", "type"],
  ["script", "language"],
  ["meta", "http-equiv"],
  ["meta", "charset"],
  ["link", "rel"],
  ["link", "as"],
  ["iframe", "sandbox"],
];

function decidesAnother(tag: string, name: string, attributes: ElementSnapshot["attributes"]): boolean {
  return (
    DECIDES_ANOTHER.some(([t, a]) => t === tag && a === name) ||
    (tag === "template" && name.startsWith("shadowroot")) ||
    (tag === "meta" && name === "content" && attributes.some((a) => a.name === "http-equiv"))
  );
}

/**
 * A callback's edit, judged against the element it was made for. A refusal is a `RefusedEdit`.
 *
 * - Content inside `<script>` or `<style>` is raw text, where escaping does nothing, so a callback (whose
 *   edits are not constants) may not put any there.
 * - An attribute edit is refused where typed HTML would refuse a placeholder: the attributes that decide how
 *   the element is read (`<meta http-equiv>`, `<script type>`, `<link rel>`, `<iframe sandbox>`, …), and on
 *   any element outside the HTML namespace (SVG and MathML are read by different rules, so `<animate
 *   values>` and the like are not judged by the HTML ones).
 */
function checkCallbackEdit(snapshot: ElementSnapshot, namespace: string, edit: RewriteEdit): void {
  const tag = snapshot.tagName;
  if (RAW_TEXT_TAGS.has(tag) && CONTENT_INSIDE.has(edit.tag)) {
    throw new RefusedEdit(
      `a callback cannot put content inside <${tag}> (${edit.tag}): the content of a script or style is raw text, so only a constant edit may add to it`,
    );
  }
  if (!ATTRIBUTE_EDITS.has(edit.tag)) return;
  const name = (edit as { readonly name: string }).name.toLowerCase();
  if (namespace !== HTML_NAMESPACE || FOREIGN_ONLY_TAGS.has(tag)) {
    throw new RefusedEdit(
      `a callback cannot edit the attribute ${name} of <${tag}> (${edit.tag}): it is not an HTML element, and SVG and MathML attributes are not judged by the HTML rules`,
    );
  }
  if (decidesAnother(tag, name, snapshot.attributes)) {
    throw new RefusedEdit(
      `a callback cannot edit the attribute ${name} of <${tag}> (${edit.tag}): it decides how the rest of the element is read, so only a constant edit may set it`,
    );
  }
}

/** The snapshot a callback is shown. */
function snapshotOf(el: EngineElement): ElementSnapshot {
  return {
    tagName: el.tagName.toLowerCase(),
    attributes: [...el.attributes].map(([name, value]) => ({ name: name.toLowerCase(), value: __bynkDecodeAttributeValue(value) })),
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
          try {
            for (const edit of step.edits) applyEdit(el, edit);
          } catch (e) {
            onThrow(e);
            throw e;
          }
        },
      });
    } else if (step.tag === "OnElementWith") {
      registry.on(step.selector, {
        element(el) {
          try {
            const snapshot = snapshotOf(el);
            for (const edit of step.handler(snapshot)) {
              checkCallbackEdit(snapshot, el.namespaceURI, edit);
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
export type RewriteErrorValue =
  | { readonly tag: "Unavailable" }
  | { readonly tag: "Refused"; readonly reason: string }
  | { readonly tag: "Failed"; readonly reason: string };

/**
 * `rewriter.transform(input)`: the rewritten bytes, or why not. A callback that threw is the program's fault
 * and is rethrown as it was. An edit the runtime refuses because of the element it met (`RefusedEdit`: the page
 * decides which elements a selector reaches) is `Refused`, with the runtime's reason. Any other rejection is
 * the engine's, and is a `Failed` whose reason is the engine's own text, never the input.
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
    // An edit the page's own elements made the runtime refuse is a result the program can handle, not a fault.
    if (fault?.error instanceof RefusedEdit) return Err({ tag: "Refused", reason: fault.error.message });
    if (fault !== undefined) throw fault.error;
    return Err({ tag: "Failed", reason: e instanceof Error ? e.message : String(e) });
  }
}

