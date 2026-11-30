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
export function __bynkEvalResult(
  r: { tag: string; [field: string]: unknown },
  table: Record<string, [number, string[]]>,
  payload: ((value: unknown) => unknown) | undefined,
): unknown {
  const out: Record<string, unknown> = { variant: r.tag };
  const [status, fields] = table[r.tag] ?? [0, Object.keys(r).filter((k) => k !== "tag")];
  if (status !== 0) out.status = status;
  for (const field of fields) {
    const v = r[field];
    if (field === "value") {
      out.payload = payload === undefined ? v : payload(v);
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
    } else {
      out[field] = v;
    }
  }
  return out;
}
