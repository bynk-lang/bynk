import { test } from "node:test";
import assert from "node:assert/strict";
// The runner's own lines go through the `console.log` captured when `test_filter` loads, so this file
// swaps `console.log` for a collector before it imports the module.
const runnerLines: string[] = [];
globalThis.console.log = (...args: unknown[]): void => void runnerLines.push(args.join(" "));
const { runLogged, __bynkLogQuietMs, __bynkLogStragglers } = await import("../src/testing/test_filter.ts");
type Result = import("../src/testing/test_filter.ts").Result;

// A fake module: each case runs its body, then reports itself as the real module's `run` does.
type Body = () => void | Promise<void>;
function module(cases: Record<string, Body>, name = "suite") {
  return {
    name,
    names: Object.keys(cases),
    run: async (only?: string, onCase?: (r: Result) => void): Promise<Result[]> => {
      const results: Result[] = [];
      for (const [name, body] of Object.entries(cases)) {
        if (only !== undefined && only !== name) continue;
        await body();
        const r: Result = { name, pass: true };
        results.push(r);
        onCase?.(r);
      }
      return results;
    },
  };
}

async function captured<T>(f: () => Promise<T>): Promise<{ value: T; lines: string[] }> {
  runnerLines.length = 0;
  const value = await f();
  return { value, lines: [...runnerLines] };
}

test("a passing case's logs are not printed, a failing case's are, under its result", async () => {
  const m = module({
    quiet: () => void globalThis.console.info("hidden"),
    loud: () => void globalThis.console.error({ message: "boom" }),
  });
  const seen: string[] = [];
  const { lines } = await captured(() =>
    runLogged(m, (r) => {
      // The case's own result: pretend `loud` failed.
      if (r.name === "loud") r.pass = false;
      seen.push(r.name);
    }),
  );
  assert.deepEqual(seen, ["quiet", "loud"]);
  assert.deepEqual(lines, ["    logs:", '      [error] {"message":"boom"}']);
});

test("a case with no log lines pays no wait", async () => {
  const m = module({ a: () => {}, b: () => {} });
  const started = Date.now();
  await captured(() => runLogged(m, () => {}));
  assert.ok(Date.now() - started < __bynkLogQuietMs, "no case wrote a line, so none may wait");
});

test("a line within the quiet window belongs to the case", async () => {
  // The 25 ms timer expires before the case's first 50 ms check, whatever the load: timers fire in the order they expire.
  const m = module({
    first: () => {
      globalThis.console.log("early");
      setTimeout(() => globalThis.console.log("in the window"), __bynkLogQuietMs / 2);
    },
  });
  const { lines } = await captured(() => runLogged(m, (r) => void (r.pass = false)));
  assert.deepEqual(lines, ["    logs:", "      [log] early", "      [log] in the window"]);
});

test("a line after the case's window closed is the suite's unattributed, printed after the last result", async () => {
  // The case's one check expires at 50 ms and sees nothing new, so the window closes; the line at 75 ms
  // expires before the final drain's check (which is scheduled after 50 ms), so it falls in the drain.
  const m = module({
    first: () => {
      globalThis.console.log("early");
      setTimeout(() => globalThis.console.log("after the window"), __bynkLogQuietMs * 1.5);
    },
  });
  const { lines } = await captured(() => runLogged(m, (r) => void (r.pass = false)));
  assert.deepEqual(lines, [
    "    logs:",
    "      [log] early",
    "  logs (unattributed):",
    '    [case "first"] [log] after the window',
  ]);
});

test("a line from an earlier case that arrives during a later one is that earlier case's, unattributed and labelled", async () => {
  // Case `first` starts a timer that fires 150 ms later, long after its own window closed and while
  // `second` (which runs 300 ms) is open. The store follows the timer, so the line is `first`'s.
  const m = module({
    first: () => {
      globalThis.console.log("early");
      setTimeout(() => globalThis.console.log("late"), 150);
    },
    second: async () => {
      await new Promise((r) => setTimeout(r, 300));
      globalThis.console.log("second's own line");
    },
  });
  const { lines } = await captured(() => runLogged(m, (r) => void (r.pass = false)));
  assert.deepEqual(lines, [
    "    logs:",
    "      [log] early",
    "    logs:",
    "      [log] second's own line",
    "  logs (unattributed):",
    '    [case "first"] [log] late',
  ]);
});

test("a console patch that restores what it found keeps the sink", async () => {
  const m = module({
    job: () => {
      const before = globalThis.console.error;
      globalThis.console.error = (): void => {};
      globalThis.console.error("EventDelivery retried");
      globalThis.console.error = before;
      globalThis.console.error("after the verdict");
    },
  });
  const seen: Result[] = [];
  const { lines } = await captured(() =>
    runLogged(m, (r) => {
      r.pass = false;
      seen.push(r);
    }),
  );
  assert.deepEqual(lines, ["    logs:", "      [error] after the verdict"]);
});

test("a case whose only output is a few turns after its body is still that case's", async () => {
  const m = module({ a: () => void setImmediate(() => globalThis.console.log("from a turn later")) });
  const { lines } = await captured(() => runLogged(m, (r) => void (r.pass = false)));
  assert.deepEqual(lines, ["    logs:", "      [log] from a turn later"]);
});

test("a late line from one suite never lands in the next suite's report", async () => {
  __bynkLogStragglers.length = 0;
  const a = module({ a1: () => void setTimeout(() => globalThis.console.log("late from a1"), 20) }, "A");
  const b = module({ b1: async () => void (await new Promise((r) => setTimeout(r, 200))) }, "B");
  const first = await captured(() => runLogged(a, (r) => void (r.pass = false)));
  const second = await captured(() => runLogged(b, (r) => void (r.pass = false)));
  assert.equal(second.lines.filter((l) => l.includes("late from a1")).length, 0, "suite B's report is its own");
  // It is reported once: in A (if it arrived before A closed) or as a straggler (after).
  const inA = first.lines.filter((l) => l.includes("late from a1")).length;
  const stray = __bynkLogStragglers.filter((s) => s.line.text === "late from a1" && s.suite === "A" && s.line.case === "a1").length;
  assert.equal(inA + stray, 1);
});

test("a line after the last suite's report is a straggler, not raw output", async () => {
  __bynkLogStragglers.length = 0;
  const m = module({
    c1: () => {
      globalThis.console.log("once");
      setTimeout(() => globalThis.console.log("again"), 300);
    },
  }, "C");
  const { lines } = await captured(() => runLogged(m, () => {}));
  assert.deepEqual(lines, []); // a passing case prints nothing, and nothing leaks
  await new Promise((r) => setTimeout(r, 400));
  assert.deepEqual(
    __bynkLogStragglers.map((s) => [s.suite, s.line.case, s.line.text]),
    [["C", "c1", "again"]],
  );
  assert.deepEqual(runnerLines.filter((l) => l.includes("again")), []);
});
