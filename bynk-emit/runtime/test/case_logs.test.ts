import { test } from "node:test";
import assert from "node:assert/strict";
import {
  __bynkLogsBegin,
  __bynkLogsEnd,
  __bynkLogsTake,
  __bynkLogQuietMs,
  __bynkLogCapMs,
} from "../src/testing/case_logs.ts";

// The sink replaces `console` for the rest of this file's process, which is its job.
test("a case keeps the lines it writes, with their level, and a log-free case pays no wait", async () => {
  __bynkLogsBegin();
  globalThis.console.info("one");
  globalThis.console.error({ message: "two", level: "error" });
  const logs = await __bynkLogsEnd();
  assert.deepEqual(logs, [
    { level: "info", text: "one" },
    { level: "error", text: '{"message":"two","level":"error"}' },
  ]);

  __bynkLogsBegin();
  const started = Date.now();
  assert.equal(await __bynkLogsEnd(), undefined);
  assert.ok(Date.now() - started < __bynkLogQuietMs, "a case with no lines must not wait");
});

test("a line that lands within the quiet window belongs to the case, one that lands after the cap is unattributed", async () => {
  __bynkLogsBegin();
  globalThis.console.log("early");
  setTimeout(() => globalThis.console.log("late but in the window"), __bynkLogQuietMs / 2);
  setTimeout(() => globalThis.console.log("far too late"), __bynkLogCapMs + 400);
  const logs = await __bynkLogsEnd();
  assert.deepEqual(logs?.map((l) => l.text), ["early", "late but in the window"]);
  await new Promise((r) => setTimeout(r, __bynkLogCapMs + 600));
  assert.deepEqual(__bynkLogsTake()?.map((l) => l.text), ["far too late"]);
  assert.equal(__bynkLogsTake(), undefined);
});

test("a patch that restores the console it found restores the sink, so a later line is still kept", async () => {
  __bynkLogsBegin();
  // What `__bynkScheduled` and friends do: swap `console.error` for a verdict recorder, restore after.
  const before = globalThis.console.error;
  const verdicts: unknown[][] = [];
  globalThis.console.error = (...args: unknown[]): void => void verdicts.push(args);
  globalThis.console.error("EventDelivery retried");
  globalThis.console.error = before;
  globalThis.console.error("after the verdict");
  const logs = await __bynkLogsEnd();
  assert.equal(verdicts.length, 1);
  assert.deepEqual(logs?.map((l) => l.text), ["after the verdict"]);
});
