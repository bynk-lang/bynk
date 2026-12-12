// #3519 (slice 1b): the rewriter a program builds, `bynk.html.rewriter`'s `HtmlRewriter`.
//
// A rewriter is the steps `HtmlRewriter.on` and `.onEnd` collect, in order, in an immutable value; this
// module is only that, so a program that builds a rewriter and never runs one emits just these few
// lines. Running one over markup is `htmlrewrite.ts`, which a program that calls `transform` reaches.

/** The `Edit` values a rewriter holds, as the emitted sum type carries them. */
export type RewriteEdit =
  | { readonly tag: "SetAttr"; readonly name: string; readonly value: string }
  | { readonly tag: "SetUrlAttr"; readonly name: string; readonly url: string }
  | { readonly tag: "RemoveAttr"; readonly name: string }
  | { readonly tag: "Before" | "After" | "Prepend" | "Append" | "Replace" | "SetInner"; readonly markup: string }
  | { readonly tag: "BeforeText" | "AfterText" | "PrependText" | "AppendText" | "ReplaceText" | "SetInnerText"; readonly text: string }
  | { readonly tag: "Remove" | "KeepContent" };

/** What a callback is shown: a snapshot of the element, as `bynk.html.rewriter`'s `Element` record. */
export interface ElementSnapshot {
  readonly tagName: string;
  readonly attributes: readonly { readonly name: string; readonly value: string }[];
}

/** One step of a rewriter, in the order it was added. */
export type RewriteStep =
  | { readonly tag: "OnElement"; readonly selector: string; readonly edits: readonly RewriteEdit[] }
  | { readonly tag: "OnElementWith"; readonly selector: string; readonly handler: (element: ElementSnapshot) => readonly RewriteEdit[] }
  | { readonly tag: "OnEnd"; readonly edits: readonly RewriteEdit[] };

/** A rewriter: the steps added so far, in order. The emitted `HtmlRewriter` type is this shape under a brand. */
export interface RewriterValue {
  readonly steps: readonly RewriteStep[];
}

/**
 * What a builder accepts and answers: the emitted `HtmlRewriter` type, whose `steps` are `unknown[]` so
 * the generated unit need not import the runtime's step type. A rewriter a function takes as a parameter
 * has this type, not `RewriterValue`.
 */
export interface EmittedRewriter {
  readonly steps: readonly unknown[];
}

/** The emitted `HtmlRewriter` type: the steps under the brand `bynk.html.rewriter` gives it. */
export type BrandedRewriter = RewriterValue & { readonly __brand: "HtmlRewriter" };

/** `HtmlRewriter.empty()`: no steps, so a page is left as it is. */
export function __bynkRewriterEmpty(): BrandedRewriter {
  return { steps: [] } as unknown as BrandedRewriter;
}

/** `rewriter.on(selector, edits)`: a new rewriter with the step added; the receiver is not changed. */
export function __bynkRewriterOn<R extends EmittedRewriter>(rewriter: R, selector: string, edits: readonly RewriteEdit[]): R {
  return { steps: [...rewriter.steps, { tag: "OnElement", selector, edits }] } as unknown as R;
}

/** `rewriter.onEnd(edits)`: a new rewriter with the document-end step added. */
export function __bynkRewriterOnEnd<R extends EmittedRewriter>(rewriter: R, edits: readonly RewriteEdit[]): R {
  return { steps: [...rewriter.steps, { tag: "OnEnd", edits }] } as unknown as R;
}

/** `rewriter.handle(selector, f)`: a new rewriter with a callback step; `f` is called once per match. */
export function __bynkRewriterHandle<R extends EmittedRewriter>(
  rewriter: R,
  selector: string,
  handler: (element: ElementSnapshot) => readonly RewriteEdit[],
): R {
  return { steps: [...rewriter.steps, { tag: "OnElementWith", selector, handler }] } as unknown as R;
}

