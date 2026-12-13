// #5419: a `stub X.withConnection(_) connects { … }` runs the closure on a connection whose peer is a
// script. The connection is the real one (`WorkersTcp`, so its framing, buffering, limits and the
// closed-after-scope rule are the production ones); only the socket is scripted.
//
// The script is a conversation, taken in order:
//  - `read` hands the closure a chunk when it reads;
//  - `write` is bytes the closure must write next, matched against the written byte stream, so two
//    writes that together make the bytes satisfy one step and one write can satisfy two;
//  - `reset`, `close` and `hang` end it: a reset, an orderly end of stream, a read that never answers.
// A script that is read past its end, written past its end, written out of order or not consumed
// when the closure returns fails the case, saying where.
export type __BynkScriptStep =
  | { kind: "read"; data: Uint8Array | string }
  | { kind: "write"; data: Uint8Array | string }
  | { kind: "reset" }
  | { kind: "close" }
  | { kind: "hang" };

export function __bynkScriptShow(bytes: Uint8Array): string {
  let out = "";
  for (const b of bytes) {
    out += b === 0x0d ? "\\r" : b === 0x0a ? "\\n" : b === 0x5c ? "\\\\" : b === 0x22 ? '\\"' : b >= 0x20 && b < 0x7f ? globalThis.String.fromCharCode(b) : `\\x${b.toString(16).padStart(2, "0")}`;
  }
  return `"${out}"`;
}

export function __bynkScriptBytes(data: Uint8Array | string): Uint8Array {
  return typeof data === "string" ? new globalThis.TextEncoder().encode(data) : data;
}

// The provider a `connects` stub runs its closure on: the capability's own, which the overlay layers the
// stub over. The stub reaches it as `this.__base`.
export function __bynkWithBase<T extends object>(stub: T, base: unknown): T {
  (stub as { __base?: unknown }).__base = base;
  return stub;
}

export async function __bynkScriptedConnection(base: any, op: string, steps: __BynkScriptStep[], f: any): Promise<any> {
  const script = steps.map((s) => (s.kind === "read" || s.kind === "write" ? { kind: s.kind, data: __bynkScriptBytes(s.data) } : { kind: s.kind, data: new globalThis.Uint8Array(0) }));
  const label = (i: number): string => `step ${i + 1} (\`${steps[i].kind}${steps[i].kind === "read" || steps[i].kind === "write" ? " " + __bynkScriptShow(script[i].data) : ""}\`)`;
  let at = 0; // the step the peer is at
  let consumed = 0; // bytes of the `write` step at `at` already matched
  let wrote = 0; // bytes written so far, the offset a mismatch is named by
  let violation: string | undefined;
  const wake: Array<() => void> = [];
  const advance = (): void => {
    at += 1;
    consumed = 0;
    for (const w of wake.splice(0)) w();
  };
  const fail = (message: string): void => {
    violation ??= message;
    for (const w of wake.splice(0)) w();
  };
  // `highWaterMark: 0`: a step is taken only when the closure reads, never ahead of it, so what it did
  // not read is what is left over.
  const readable = new globalThis.ReadableStream<Uint8Array>({
    async pull(controller) {
      for (;;) {
        if (violation !== undefined) return controller.error(new globalThis.Error("Network connection lost."));
        const step = script[at];
        if (step === undefined) {
          fail(`the script is exhausted (it has ${script.length} step${script.length === 1 ? "" : "s"}) and the closure read again; end it with \`close\`, \`reset\` or \`hang\` to say what the peer does next`);
          continue;
        }
        if (step.kind === "read") {
          advance();
          return controller.enqueue(step.data);
        }
        if (step.kind === "close") return controller.close();
        if (step.kind === "reset") return controller.error(new globalThis.Error("Network connection lost."));
        if (step.kind === "hang") return new globalThis.Promise<void>(() => undefined);
        // A `write` is outstanding: the peer says nothing until the closure has written it.
        await new globalThis.Promise<void>((resolve) => wake.push(resolve));
      }
    },
  }, { highWaterMark: 0 });
  const writable = new globalThis.WritableStream<Uint8Array>({
    write(chunk) {
      let i = 0;
      while (i < chunk.length) {
        const step = script[at];
        if (step === undefined) {
          fail(`the closure wrote ${__bynkScriptShow(chunk.subarray(i))} past the end of the script (it has ${script.length} step${script.length === 1 ? "" : "s"}) at offset ${wrote + i}`);
          return;
        }
        if (step.kind === "reset" || step.kind === "close") {
          // The peer is gone: a write is the closure's to handle, not the script's.
          throw step.kind === "reset" ? new globalThis.Error("Network connection lost.") : new globalThis.TypeError("Writable stream is closed.");
        }
        if (step.kind === "hang") return;
        if (step.kind === "read") {
          fail(`the closure wrote ${__bynkScriptShow(chunk.subarray(i))} at offset ${wrote + i}, but the script expects it to read first: ${label(at)} is next`);
          return;
        }
        const want = step.data.subarray(consumed);
        const n = globalThis.Math.min(want.length, chunk.length - i);
        for (let k = 0; k < n; k++) {
          if (chunk[i + k] !== want[k]) {
            // Both windows start at the byte that differs, so a long step shows what it should have been.
            const expected = want.subarray(k, k + 16);
            const actual = chunk.subarray(i + k, i + k + 16);
            fail(`${label(at)} does not match the written bytes at offset ${wrote + i + k}: expected ${__bynkScriptShow(expected)}, the closure wrote ${__bynkScriptShow(actual)}`);
            return;
          }
        }
        i += n;
        consumed += n;
        if (consumed === step.data.length) advance();
      }
      wrote += chunk.length;
    },
  });
  const socket = {
    readable,
    writable,
    opened: globalThis.Promise.resolve(undefined),
    close: async () => undefined,
    startTls: () => {
      throw new globalThis.TypeError("a `connects` script has no TLS upgrade");
    },
  };
  const run = globalThis.Object.create(base);
  run.connectFn = () => socket;
  const result = await run.withConnection(f);
  if (violation === undefined) {
    // What the closure left unread: every step but the one that ends the connection.
    const left = script.findIndex((s, i) => i >= at && s.kind !== "reset" && s.kind !== "close" && s.kind !== "hang");
    if (left >= 0) {
      violation =
        script[left].kind === "write" && left === at && consumed > 0
          ? `${label(left)} was written only up to byte ${consumed} when the closure returned`
          : `the closure returned with ${label(left)} not consumed`;
    }
  }
  if (violation !== undefined) throw new globalThis.Error(`bynk: ${op} \`connects\` script: ${violation}`);
  return result;
}
