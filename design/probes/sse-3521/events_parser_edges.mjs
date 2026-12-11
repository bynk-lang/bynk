// Probe (#3521 slice 0): how the generated client's `__events` (http_client.ts) treats the HTML
// event-stream edge cases. The function body is extracted from the source at run time, so this
// reads the code as it is on the branch. Run: node design/probes/sse-3521/events_parser_edges.mjs
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const src = readFileSync(join(here, "../../../bynk-emit/runtime/src/client/http_client.ts"), "utf8");
const start = src.indexOf("async function* __events");
const end = src.indexOf("\n}\n", start) + 3;
let fn = src.slice(start, end)
  .replace("async function* __events(response: globalThis.Response): globalThis.AsyncGenerator<string, void, undefined>", "async function* __events(response)")
  .replace("let chunk: globalThis.ReadableStreamReadResult<globalThis.Uint8Array>;", "let chunk;")
  .replace("let data: string[] = [];", "let data = [];")
  .replaceAll("globalThis.", "");
class StreamFailure extends Error {}
const __events = new Function("StreamFailure", `${fn}; return __events;`)(StreamFailure);

const enc = new TextEncoder();
const body = (...chunks) => new Response(new ReadableStream({ start(c) { for (const k of chunks) c.enqueue(typeof k === "string" ? enc.encode(k) : k); c.close(); } }));
async function run(label, ...chunks) {
  const out = [];
  for await (const e of __events(body(...chunks))) out.push(e);
  console.log(label.padEnd(44), JSON.stringify(out));
}

console.log("The client yields only `data` strings; it has no id, event or retry state to get wrong.\n");
await run("NUL in id (id ignored by spec)", "id: a\u0000b\ndata: x\n\n");
await run("retry: 12ab (spec: ignore)", "retry: 12ab\ndata: x\n\n");
await run("retry: 1500 (valid)", "retry: 1500\ndata: x\n\n");
await run("event: ping (dropped, data kept)", "event: ping\ndata: x\n\n");
await run("BOM at start", "﻿data: x\n\n");
await run("BOM split across chunks", new Uint8Array([0xef, 0xbb]), new Uint8Array([0xbf, 100, 97, 116, 97, 58, 32, 120, 10, 10]));
await run("no colon: 'data' line = empty data", "data\n\n");
await run("data: no space after colon", "data:x\n\n");
await run("data: two spaces (one stripped)", "data:  x\n\n");
await run("multi-line data", "data: a\ndata: b\n\n");
await run("CR only / CRLF / LF mix", "data: a\r\rdata: b\r\n\r\ndata: c\n\n");
await run("CR / LF split across chunks", "data: a\r", "\n\r", "\ndata: b\n\n");
await run("comment-only event (not dispatched)", ": c\n\n");
await run("event with no data (not dispatched)", "event: x\nid: 1\n\n");
await run("data with empty value dispatches ''", "data:\n\n");
await run("unterminated final event dropped", "data: a\n\ndata: b");
await run("unterminated final, but newline-ended", "data: a\n\ndata: b\n");
await run("multi-byte char split across chunks", "data: ", new Uint8Array([0xe2, 0x82]), new Uint8Array([0xac, 10, 10]));
await run("field name case ('Data' is unknown)", "Data: x\n\n");
await run("NUL in data (kept)", "data: a\u0000b\n\n");
// Memory: one line with no line end grows without bound (no cap).
const big = "data: " + "x".repeat(8 * 1024 * 1024);
let n = 0; for await (const e of __events(body(big, "\n\n"))) n = e.length;
console.log("8 MiB single event accepted, length:", n, "(no size limit)");
