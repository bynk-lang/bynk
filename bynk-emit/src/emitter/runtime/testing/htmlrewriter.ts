// #3519 (slice 1b, ADR 0808): the test engine for `bynk.html.rewriter`.
//
// `bynk test` runs every tier in plain Node, which has no `HTMLRewriter`. This module runs a
// rewriter on `html-rewriter-wasm`, lol-html compiled to WASM (a first-party npm dependency, pinned
// exactly), the same parser workerd runs. Only a project that uses `bynk.html.rewriter` installs it,
// and only a test build emits this module.
//
// What it owns:
//
//   1. **Bytes in, bytes out.** The input goes in as `Uint8Array` pieces and the sink's chunks are
//      copied and joined, never decoded one by one: a piece may end inside a multi-byte character.
//   2. **`free()` in a `finally`.** The engine's rewriter holds WASM memory until it is freed, on the
//      success path and on a handler's throw alike.
//   3. **A throwing handler fails the stream**, as it does on workerd: the error `write` or `end`
//      rejects with is the handler's own.
//
// The package is old and has one maintainer (see the ADR), so its agreement with workerd is held by
// the conformance corpus (`test/htmlrewriter_corpus.json`), run through both engines, and not by the pin.
//
// The runtime is also copied into trees that never install the package, so the import's resolution is
// not type-checked, and the part of the package used here is declared below.
// @ts-ignore TS2307 when the package is not installed
import { HTMLRewriter } from "html-rewriter-wasm";
import type { RewriteStep } from "../htmlrewriter.ts";
import { registerHtmlRewriteEngine, registerSteps, type HandlerRegistry, type RewriteEngine } from "../htmlrewrite.ts";

/** The part of `html-rewriter-wasm`'s rewriter this module uses. */
interface WasmRewriter extends HandlerRegistry {
  write(chunk: Uint8Array): Promise<void>;
  end(): Promise<void>;
  free(): void;
}
type WasmRewriterCtor = new (sink: (chunk: Uint8Array) => void) => WasmRewriter;

/** How many bytes the input is written in; the corpus runs 1, 3 and 7 to prove chunking is safe. */
export const WASM_PIECE_BYTES = 8192;

/** Run `steps` over `input`, written in pieces of `piece` bytes. */
export async function wasmRewrite(
  steps: readonly RewriteStep[],
  input: Uint8Array,
  piece: number = WASM_PIECE_BYTES,
  onThrow?: (e: unknown) => void,
): Promise<Uint8Array> {
  const chunks: Uint8Array[] = [];
  const rewriter = new (HTMLRewriter as unknown as WasmRewriterCtor)((chunk) => {
    chunks.push(chunk.slice());
  });
  try {
    registerSteps(rewriter, steps, onThrow);
    for (let at = 0; at < input.length; at += piece) {
      await rewriter.write(input.subarray(at, at + piece));
    }
    await rewriter.end();
  } finally {
    rewriter.free();
  }
  const out = new Uint8Array(chunks.reduce((n, c) => n + c.length, 0));
  let at = 0;
  for (const c of chunks) {
    out.set(c, at);
    at += c.length;
  }
  return out;
}

const wasmEngine: RewriteEngine = (steps, input, onThrow) => wasmRewrite(steps, input, WASM_PIECE_BYTES, onThrow);

/** Make the WASM engine the one a test build rewrites with. */
export function __bynkUseWasmHtmlRewriteEngine(): void {
  registerHtmlRewriteEngine(wasmEngine);
}

