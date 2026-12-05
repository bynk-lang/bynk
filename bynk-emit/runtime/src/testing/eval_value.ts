// #3700: how `bynk eval` reports the values `Json.encode` has no shape for: what a handler answers
// (`HttpResult`, `QueueResult`).
//
// The answer is `{ variant, status?, … }`, one entry for each field the variant carries. `table` is
// the variant vocabulary the compiler holds (`HTTP_VARIANTS`), so a variant added there is reported
// with no change here: `table[tag] = [status, [field, …]]`. A `status` of 0 means the variant has no
// status of its own (`QueueResult`, or a `RawError`, which carries it as a field).
//
// A `value` is the handler's payload, in the wire shape its type has (`payload`). A raw body is its
// text, or its bytes in base64 when they are not UTF-8. A stream is never drained.
export function __bynkEvalResult<T = unknown>(
  r: { readonly tag: string; readonly value?: T; readonly [field: string]: unknown },
  table: Record<string, [number, string[]]>,
  payload?: (value: T) => unknown,
): unknown {
  const out: Record<string, unknown> = { variant: r.tag };
  const [status, fields] = table[r.tag] ?? [0, Object.keys(r).filter((k) => k !== "tag")];
  if (status !== 0) out.status = status;
  for (const field of fields) {
    const v = r[field];
    if (field === "value") {
      out.payload = payload === undefined ? v : payload(v as T);
    } else if (field === "body") {
      if (v instanceof Uint8Array) {
        try {
          out.body = new TextDecoder("utf-8", { fatal: true }).decode(v);
        } catch {
          out.bodyBase64 = btoa(Array.from(v, (b) => String.fromCharCode(b)).join(""));
        }
      } else {
        out.stream = true;
      }
    } else if (field === "stream") {
      out.stream = true;
    } else if (field === "range") {
      // A `ContentRange`: its `total` is an `Option` at run time, reported as the number or left out.
      const range = v as { start: number; end: number; total: { tag: string; value?: number } };
      out.range = { start: range.start, end: range.end, ...(range.total.tag === "Some" ? { total: range.total.value } : {}) };
    } else {
      out[field] = v;
    }
  }
  return out;
}

// #3798: the outcome of a `system`-tier address (`HttpOutcome`): what the handler answered, shaped as
// above, or the router's refusal before it ran, `{ variant: "Rejected", status, rejection, detail }`.
// `statuses` holds the status each kind of refusal is answered with (`400` for a refinement violation).
export function __bynkEvalOutcome<T = unknown>(
  o:
    | {
        readonly tag: "Handled";
        readonly value: { readonly tag: string; readonly value?: T; readonly [field: string]: unknown };
      }
    | {
        readonly tag: "Rejected";
        readonly value: { readonly tag: string; readonly detail?: string; readonly [field: string]: unknown };
      },
  table: Record<string, [number, string[]]>,
  statuses: Record<string, number>,
  payload?: (value: T) => unknown,
): unknown {
  if (o.tag === "Handled") return __bynkEvalResult(o.value, table, payload);
  const out: Record<string, unknown> = { variant: "Rejected" };
  const status = statuses[o.value.tag];
  if (status !== undefined) out.status = status;
  out.rejection = o.value.tag;
  out.detail = o.value.detail ?? "";
  return out;
}
