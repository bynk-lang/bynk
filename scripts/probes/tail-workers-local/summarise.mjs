// Prints the shape of each TailItem in a file of `TAIL_EVENT <json array>` lines, then checks the facts
// the ADR records for the mode and exits 1 if one does not hold.
// Usage: node summarise.mjs <events-file> <separate|single|self>
import { readFileSync } from "node:fs";

const [file, mode = "separate"] = process.argv.slice(2);
const items = [];
for (const line of readFileSync(file, "utf8").split("\n")) {
  const i = line.indexOf("TAIL_EVENT ");
  if (i < 0) continue;
  for (const item of JSON.parse(line.slice(i + "TAIL_EVENT ".length))) items.push(item);
}

const request = (item) => item.event && item.event.request;
const byPath = (path) => items.find((it) => request(it) && new URL(request(it).url).pathname === path);
const cron = items.find((it) => it.event && "cron" in it.event);
const consumed = items.filter((it) => it.event && "consumedEvents" in it.event);

console.log(`${items.length} tail item(s) received`);
for (const item of items) {
  const ev = item.event;
  const req = request(item);
  console.log(
    JSON.stringify({
      itemKeys: Object.keys(item),
      outcome: item.outcome,
      scriptName: item.scriptName,
      eventKeys: ev ? Object.keys(ev) : null,
      url: req ? req.url : undefined,
      status: ev && ev.response ? ev.response.status : undefined,
      redactedHeaders: req ? Object.entries(req.headers).filter(([, v]) => v === "REDACTED").map(([k]) => k) : undefined,
      cfFields: req && req.cf ? Object.keys(req.cf).length : undefined,
      exceptions: item.exceptions.map((e) => ({ keys: Object.keys(e), name: e.name, message: e.message })),
      logs: item.logs.map((l) => [l.level, l.message]),
      truncated: item.truncated,
    }),
  );
}

const failures = [];
const check = (ok, what) => {
  if (!ok) failures.push(what);
};

const hello = byPath("/hello");
check(hello !== undefined, "an event for /hello arrived (delivery works)");
if (hello) {
  check(hello.scriptName === null, `scriptName is null locally (got ${JSON.stringify(hello.scriptName)})`);
  check(hello.outcome === "ok", `outcome is "ok" for a normal request (got ${hello.outcome})`);
  check(Object.keys(hello.event).sort().join() === "request,response", "a fetch event has { request, response }");
  check(request(hello).url.includes("?token=xyz"), "the request URL keeps its query string");
  const redacted = Object.entries(request(hello).headers).filter(([, v]) => v === "REDACTED").map(([k]) => k);
  check(redacted.includes("authorization") && redacted.includes("cookie"), `authorization and cookie are REDACTED (got ${redacted})`);
  check(request(hello).headers["host"] !== "REDACTED", "headers other than authorization and cookie pass through");
  check(request(hello).cf && Object.keys(request(hello).cf).length > 5, "the request carries a cf object");
  check(hello.event.response.status === 200, "the response status is present");
  const levels = hello.logs.map((l) => l.level);
  check(["log", "warn", "error"].every((l) => levels.includes(l)), `log levels log, warn and error seen (got ${levels})`);
  const first = hello.logs[0].message[0];
  if (mode === "single") check(first === "[probe-producer]", `single process: the first message is prefixed (got ${JSON.stringify(first)})`);
  else check(first !== "[probe-producer]", `${mode}: the first message is not prefixed (got ${JSON.stringify(first)})`);
  check(typeof hello.eventTimestamp === "number", "eventTimestamp is a number for a fetch");
}
const thrown = byPath("/throw");
check(thrown !== undefined, "an event for /throw arrived");
if (thrown) {
  check(thrown.outcome === "ok" && thrown.exceptions.length === 0, `a thrown handler reads as outcome "ok" with no exception locally (got ${thrown.outcome}, ${thrown.exceptions.length})`);
  check(thrown.event.response.status === 500, "a thrown handler is a 500 response locally");
}
const rejected = byPath("/reject");
check(rejected !== undefined && rejected.exceptions.length === 1, "a rejected waitUntil is one exception");
if (rejected && rejected.exceptions.length === 1) {
  const keys = Object.keys(rejected.exceptions[0]);
  check(["name", "message", "timestamp", "stack"].every((k) => keys.includes(k)), `exception items have name, message, timestamp and stack (got ${keys})`);
}
check(cron !== undefined && Object.keys(cron.event).sort().join() === "cron,scheduledTime", "a cron event is { cron, scheduledTime }, not null");
check(items.every((it) => ["wallTime", "cpuTime", "truncated", "executionModel", "diagnosticsChannelEvents"].every((k) => k in it)), "every item has wallTime, cpuTime, truncated, executionModel and diagnosticsChannelEvents");

if (mode === "self") {
  // Each delivered batch is itself an invocation of the self-tailing consumer, traced as `{ rpcMethod }`.
  const own = items.filter((it) => it.event && "rpcMethod" in it.event);
  const producerItems = items.filter((it) => request(it) || (it.event && "cron" in it.event));
  check(own.length >= 1, "a self-tailing consumer receives an event for its own invocation");
  check(own.every((it) => !request(it)), "that event has no request (event = { rpcMethod })");
  check(own.length <= producerItems.length, `no loop: at most one own item per delivered batch (got ${own.length} for ${producerItems.length})`);
}

if (failures.length > 0) {
  console.error(`\n${failures.length} fact(s) no longer hold in mode ${mode}:`);
  for (const f of failures) console.error(`  - ${f}`);
  process.exit(1);
}
console.log(`\nall facts hold in mode ${mode}`);
