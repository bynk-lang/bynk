import assert from "node:assert/strict";
import { test } from "node:test";
import { decodeTraceEvent, handleTail } from "../src/tail.ts";

const none = { tag: "None" };

test("a fetch event decodes with its request, status, logs and exceptions", () => {
  const e = decodeTraceEvent({
    scriptName: "producer",
    scriptVersion: { id: "v-1", tag: "t" },
    outcome: "ok",
    eventTimestamp: 1_700_000_000_000,
    event: { request: { url: "https://x.example/a/b?q=1", method: "POST" }, response: { status: 500 } },
    logs: [{ level: "warn", timestamp: 1_700_000_000_001, message: ["a", { b: 1 }] }],
    exceptions: [{ name: "TypeError", message: "boom", timestamp: 1_700_000_000_002 }],
  });
  assert.deepEqual(e.outcome, { tag: "OutcomeOk" });
  assert.deepEqual(e.scriptName, { tag: "Some", value: "producer" });
  assert.deepEqual(e.version, { tag: "Some", value: "v-1" });
  assert.deepEqual(e.request, { tag: "Some", value: { method: "POST", path: "/a/b" } });
  assert.deepEqual(e.status, { tag: "Some", value: 500 });
  assert.deepEqual(e.logs[0]!.level, { tag: "LevelWarn" });
  assert.equal(e.logs[0]!.message, 'a {"b":1}');
  assert.equal(e.exceptions[0]!.name, "TypeError");
});

test("an unknown outcome reads OutcomeUnknown and nulls read None", () => {
  const e = decodeTraceEvent({ outcome: "somethingNew", scriptName: null, eventTimestamp: null, event: null });
  assert.deepEqual(e.outcome, { tag: "OutcomeUnknown" });
  assert.deepEqual(e.scriptName, none);
  assert.deepEqual(e.version, none);
  assert.deepEqual(e.at, none);
  assert.deepEqual(e.request, none);
  assert.deepEqual(e.status, none);
  assert.deepEqual(e.logs, []);
});

test("the commit is read from the line a Worker logs beside a fault, and from no other", () => {
  const hash = "0123456789abcdef0123456789abcdef01234567";
  const read = (level: string, ...message: unknown[]) => decodeTraceEvent({ logs: [{ level, message }] });
  for (const commit of [hash, `${hash}-dirty`, `${hash.slice(0, 24)}${hash}`]) {
    const e = read("info", `built from commit ${commit}`);
    assert.deepEqual(e.commit, { tag: "Some", value: commit });
    assert.deepEqual(e.logs, [], "it is not one of the logs as well");
  }
  for (const message of ["", "built from commit abc123", `built from commit ${hash} for <b>x</b>`, `rebuilt from commit ${hash}`, `built from commit ${hash}-other`]) {
    const e = read("info", message);
    assert.deepEqual(e.commit, none, message);
    assert.equal(e.logs.length, 1, message);
  }
  assert.deepEqual(read("error", `built from commit ${hash}`).commit, none);
  assert.deepEqual(read("info", { message: `built from commit ${hash}` }).commit, none);
  assert.deepEqual(decodeTraceEvent({ scriptVersion: { id: "v", message: `bynk deploy commit ${hash}` } }).commit, none);
});

test("a non-fetch event has no request and an unknown log level is LevelOther", () => {
  const e = decodeTraceEvent({
    outcome: "exceededCpu",
    event: { cron: "* * * * *", scheduledTime: 1 },
    logs: [{ level: "trace", message: "x" }],
  });
  assert.deepEqual(e.outcome, { tag: "OutcomeExceededCpu" });
  assert.deepEqual(e.request, none);
  assert.deepEqual(e.logs[0]!.level, { tag: "LevelOther" });
});

test("a cron run names its schedule, and no other event does", () => {
  const schedule = (event: unknown) => decodeTraceEvent({ outcome: "ok", event }).schedule;
  assert.deepEqual(schedule({ cron: "0 6 * * *", scheduledTime: 1000 }), {
    tag: "Some",
    value: { cron: "0 6 * * *", at: 1000 },
  });
  // A Durable Object alarm, a fetch, a run with no time, and one whose time can't be read.
  for (const event of [{ scheduledTime: 1000 }, { request: {} }, { cron: "0 6 * * *" }, { cron: "0 6 * * *", scheduledTime: "1000" }, null]) {
    assert.deepEqual(schedule(event), none);
  }
});

test("a garbage item decodes without throwing", () => {
  for (const bad of [null, 1, "x", [], {}]) {
    assert.deepEqual(decodeTraceEvent(bad).outcome, { tag: "OutcomeUnknown" });
  }
});

test("the handler runs under waitUntil and a fault is logged by type, never thrown", async () => {
  const waited: Promise<unknown>[] = [];
  const logs: string[] = [];
  let seen = 0;
  await handleTail(
    [{ outcome: "ok" }, { outcome: "exception" }],
    (events) => {
      seen = events.length;
      throw new TypeError("secret payload");
    },
    { waitUntil: (p) => void waited.push(p) },
    (l) => logs.push(l),
  );
  await Promise.all(waited);
  assert.equal(seen, 2);
  assert.equal(waited.length, 1);
  assert.deepEqual(logs, ["tail: handler faulted (TypeError)"]);
});

test("without a context the handler is awaited", async () => {
  let ran = false;
  await handleTail([], async () => void (ran = true));
  assert.equal(ran, true);
});

test("a log with no message reads empty, and a capped message never ends mid surrogate pair", () => {
  for (const message of [undefined, null]) {
    const e = decodeTraceEvent({ outcome: "ok", logs: [{ level: "log", message }] });
    assert.equal(e.logs[0]!.message, "");
  }
  // 4095 units, then a pair that straddles the 4096 cap: the high half must not be left alone.
  const long = "a".repeat(4095) + "\u{1F600}";
  const text = decodeTraceEvent({ outcome: "ok", logs: [{ level: "log", message: long }] }).logs[0]!.message;
  assert.equal(text, "a".repeat(4095));
});

test("an exception's stack is kept as text, None when absent, and capped", () => {
  const stack = "Error: boom\n    at pick (../../../../src/shop.bynk:6:3)";
  const long = "x".repeat(16383) + "\u{1F600}";
  const e = decodeTraceEvent({
    outcome: "exception",
    exceptions: [{ name: "Error", message: "boom", stack }, { name: "Error", message: "boom" }, { stack: 7 }, { stack: long }],
  });
  assert.deepEqual(e.exceptions[0]!.stack, { tag: "Some", value: stack });
  assert.deepEqual(e.exceptions[1]!.stack, none);
  assert.deepEqual(e.exceptions[2]!.stack, none);
  // The cut would split the emoji, so its first half goes too.
  assert.deepEqual(e.exceptions[3]!.stack, { tag: "Some", value: "x".repeat(16383) });
});
