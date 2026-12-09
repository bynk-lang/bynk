export type Result = {
  name: string;
  pass: boolean;
  error?: { message: string; location: string; actual?: string; failed?: string[]; operands?: { expr: string; value: string }[]; violation?: { kind: string; agent: string; name: string; location: string }; refusals?: { index: number; call: string; kind: string; agent: string; name: string; location: string }[] };
  durationMs?: number;
  logs?: { level: string; text: string }[];
  retries?: number;
  kind?: string;
  seed?: string;
  counterexample?: string;
  cases?: number;
  ran?: number;
  reached?: { handler: string; steps: number; changed: number }[];
  note?: string;
};
export type Filter = {
  program?: string;
  suites?: string[];
  cases?: string[];
  partial?: boolean;
  skipped?: { suite: string; case: string }[];
};
export const filter: Filter | undefined =
  process.env.BYNK_TEST_FILTER === undefined ? undefined : globalThis.JSON.parse(process.env.BYNK_TEST_FILTER);
export const matchedSuites = new Set<string>();
export const matchedCases = new Set<string>();

export function selected(suite: string): boolean {
  if (filter?.suites === undefined) return true;
  if (!filter.suites.includes(suite)) return false;
  matchedSuites.add(suite);
  return true;
}

// How many cases the filter selects in a module, known before any of them runs: the
// `tests` of its `suite-begin`. A name is counted once per case that bears it.
export function planned(names: readonly string[]): number {
  if (filter?.cases === undefined) return names.length;
  let count = 0;
  for (const name of filter.cases) count += names.filter((n) => n === name).length;
  return count;
}

// #5219: a case's Worker logs, kept with the case that wrote them. `runLogged` runs a suite's cases
// one at a time under one console sink, installed on first use and kept to the end of the run. Each
// case runs inside an `AsyncLocalStorage` store naming it and its suite, which follows the Worker's own
// async work (a timer, `waitUntil`, a promise the case's requests started), so a line is attributed to
// the case that caused it whatever the wall-clock timing: a line from an open case is that case's; one
// from a case already reported is its suite's "unattributed", labelled with the case's name, or, if
// the suite has been reported too, a straggler written to stderr when the run ends. A line with no
// store is the case's, if a case is open (the window), and otherwise the runner's own (a result, an
// event) or unrelated, and passes straight through to the real console. A narrow patch elsewhere in
// the runtime (the cron / queue / email drivers) saves and restores whatever is installed, which is
// this sink. A smoke warning, written by the runtime from inside a case, is the runner's line, not the
// Worker's: it goes out through `__bynkLogSink` below.
export type CaseLog = { level: string; text: string; case?: string };
/** A case that wrote logs waits for late ones until this long passes with no new line… */
export const __bynkLogQuietMs = 50;
/** …or this long after its body returned, whichever is first. A case that wrote no log never waits. */
export const __bynkLogCapMs = 500;

type LogMethod = "debug" | "info" | "log" | "warn" | "error" | "dir";
const logMethods: readonly LogMethod[] = ["debug", "info", "log", "warn", "error", "dir"];
type RealConsole = globalThis.Record<LogMethod, (...args: unknown[]) => void>;
const realConsole: RealConsole = { ...(globalThis.console as unknown as RealConsole) };
const bound = (m: LogMethod): ((...args: unknown[]) => void) => realConsole[m].bind(globalThis.console);
const out = bound("log");
const err = bound("error");
// The runner's own stdout and stderr lines, which the sink never captures.
export const __bynkOut = (line: string): void => out(line);
export const __bynkErr = (line: string): void => err(line);
(globalThis as unknown as { __bynkLogSink?: unknown }).__bynkLogSink = { out: __bynkOut, err: __bynkErr };

type SuiteRecord = { name: string; lines: CaseLog[]; printed: boolean };
type CaseRecord = { name: string; suite: SuiteRecord; lines: CaseLog[]; open: boolean };
type Als = { run<T>(store: CaseRecord, f: () => T): T; getStore(): CaseRecord | undefined };
const als: Als | undefined = (() => {
  const hooks = (process as unknown as { getBuiltinModule?(id: string): { AsyncLocalStorage: new () => Als } | undefined }).getBuiltinModule?.("node:async_hooks");
  return hooks === undefined ? undefined : new hooks.AsyncLocalStorage();
})();
let current: CaseLog[] | null = null;
export const __bynkLogStragglers: { suite: string; line: CaseLog }[] = [];
const stragglers = __bynkLogStragglers;
const text = (args: unknown[]): string =>
  args
    .map((a) => {
      if (typeof a === "string") return a;
      // No stack: it carries absolute paths, which differ between machines.
      if (a instanceof globalThis.Error) return `${a.name}: ${a.message}`;
      try {
        const json = globalThis.JSON.stringify(a);
        return json === undefined ? globalThis.String(a) : json;
      } catch {
        return globalThis.String(a);
      }
    })
    .join(" ");
let sinkInstalled = false;
function installSink(): void {
  if (sinkInstalled) return;
  sinkInstalled = true;
  for (const level of logMethods) {
    (globalThis.console as unknown as RealConsole)[level] = (...args: unknown[]): void => {
      const record = als?.getStore();
      if (record === undefined) {
        if (current !== null) current.push({ level, text: text(args) });
        else realConsole[level].apply(globalThis.console, args);
        return;
      }
      const line = { level, text: text(args) };
      if (record.open) record.lines.push(line);
      else if (!record.suite.printed) record.suite.lines.push({ ...line, case: record.name });
      else stragglers.push({ suite: record.suite.name, line: { ...line, case: record.name } });
    };
  }
  // A line that arrives after its suite was reported has nowhere to go but the end of the run.
  (process as unknown as { on(event: string, f: () => void): void }).on("exit", () => {
    if (stragglers.length === 0) return;
    __bynkErr("logs (unattributed, after their suite):");
    for (const { suite, line } of stragglers.splice(0)) printLines([line], "  ", `[suite ${globalThis.JSON.stringify(suite)}] `);
  });
}
const sleep = (ms: number): Promise<unknown> => new globalThis.Promise((resolve) => globalThis.setTimeout(resolve, ms));
const turn = (): Promise<unknown> => new globalThis.Promise((resolve) => globalThis.setTimeout(resolve, 0));
// Wait for lines still arriving: until `quiet` passes with none new, or `cap` in all.
async function settleLogs(lines: CaseLog[]): Promise<void> {
  const deadline = globalThis.Date.now() + __bynkLogCapMs;
  for (;;) {
    const seen = lines.length;
    await sleep(__bynkLogQuietMs);
    if (lines.length === seen || globalThis.Date.now() >= deadline) return;
  }
}
const showAll: boolean = process.env.BYNK_TEST_LOGS === "1";
const asNdjson: boolean = process.env.BYNK_TEST_FORMAT === "ndjson";
function printLines(logs: CaseLog[], indent: string, prefix = "", write: (line: string) => void = __bynkErr): void {
  for (const l of logs) {
    const [first, ...rest] = l.text.split("\n");
    const label = prefix + (l.case === undefined ? "" : `[case ${globalThis.JSON.stringify(l.case)}] `);
    write(`${indent}${label}[${l.level}] ${first}`);
    for (const more of rest) write(`${indent}${" ".repeat(label.length + l.level.length + 3)}${more}`);
  }
}
// Hand a finished case to the runner, with its logs: an ndjson `logs` event ahead of the case's own
// event, as a smoke `warning` is, or the human lines after its result.
function deliver(r: Result, logs: CaseLog[] | undefined, onCase: (r: Result) => void): void {
  if (logs !== undefined && asNdjson) __bynkOut(globalThis.JSON.stringify({ type: "logs", logs }));
  onCase(r);
  if (logs !== undefined && !asNdjson && (!r.pass || showAll)) {
    __bynkOut("    logs:");
    printLines(logs, "      ", "", __bynkOut);
  }
}

// Runs a module's selected cases one at a time, each with its console lines kept (#5219), handing
// each result to `onCase` once its logs have settled. The lines no case claimed follow the last result.
export async function runLogged(
  m: { name: string; names: readonly string[]; run: (only?: string, onCase?: (r: Result) => void) => Promise<Result[]> },
  onCase: (r: Result) => void,
): Promise<Result[]> {
  const results: Result[] = [];
  const names = filter?.cases ?? [...new Set(m.names)];
  const suite: SuiteRecord = { name: m.name, lines: [], printed: false };
  let anyLogs = false;
  installSink();
  for (const name of names) {
    current = [];
    const mine = current;
    const record: CaseRecord = { name, suite, lines: mine, open: true };
    const found = await (als === undefined ? m.run(name) : als.run(record, () => m.run(name)));
    if (found.length > 0 && filter?.cases !== undefined) matchedCases.add(name);
    // Work the case started and finished within a turn or two (a `waitUntil`) has written by now;
    // a case that has written anything waits for the quiet window as well.
    await turn();
    await turn();
    if (mine.length > 0) await settleLogs(mine);
    current = null;
    record.open = false;
    anyLogs ||= mine.length > 0;
    // Case names are unique across a target (`bynk.suite.duplicate_case_name`), so `found` is one result.
    found.forEach((r) => deliver(r, mine.length > 0 ? mine : undefined, onCase));
    results.push(...found);
  }
  // A case of this suite may still produce a line (a timer it started): give the suite one quiet window
  // when any of its cases wrote, then report what no case claimed.
  if (anyLogs || suite.lines.length > 0) await settleLogs(suite.lines);
  suite.printed = true;
  const rest = suite.lines;
  if (rest.length > 0) {
    if (asNdjson) __bynkOut(globalThis.JSON.stringify({ type: "suite-logs", logs: rest }));
    else {
      __bynkOut("  logs (unattributed):");
      printLines(rest, "    ", "", __bynkOut);
    }
  }
  return results;
}

// Runs a module's selected cases, handing each result to `onCase` as it finishes.
export async function runSelected(
  run: (only?: string, onCase?: (r: Result) => void) => Promise<Result[]>,
  onCase: (r: Result) => void,
): Promise<Result[]> {
  if (filter?.cases === undefined) return run(undefined, onCase);
  const results: Result[] = [];
  for (const name of filter.cases) {
    const found = await run(name, onCase);
    if (found.length > 0) matchedCases.add(name);
    results.push(...found);
  }
  return results;
}

// A case the build skipped is not in it but exists, so a value naming one is matched.
for (const s of filter?.skipped ?? []) {
  if (selected(s.suite) && filter?.cases?.includes(s.case)) matchedCases.add(s.case);
}

export function unmatched(): { suites?: string[]; cases?: string[] } | undefined {
  if (filter === undefined || filter.partial === true) return undefined;
  const suites = (filter.suites ?? []).filter((s) => !matchedSuites.has(s));
  const cases = (filter.cases ?? []).filter((c) => !matchedCases.has(c));
  if (suites.length === 0 && cases.length === 0) return undefined;
  return { ...(suites.length > 0 ? { suites } : {}), ...(cases.length > 0 ? { cases } : {}) };
}

export function reportUnmatched(): void {
  const left = unmatched();
  if (left === undefined) return;
  const program = filter?.program ?? "bynk";
  for (const s of left.suites ?? []) {
    __bynkErr(`${program} test: error: no suite named --suite ${globalThis.JSON.stringify(s)}`);
  }
  for (const c of left.cases ?? []) {
    __bynkErr(`${program} test: error: no case matched --case ${globalThis.JSON.stringify(c)}`);
  }
}
