export type Result = {
  name: string;
  pass: boolean;
  error?: { message: string; location: string; actual?: string; violation?: { kind: string; agent: string; name: string; location: string }; refusals?: { index: number; call: string; kind: string; agent: string; name: string; location: string }[] };
  durationMs?: number;
  logs?: { level: string; text: string }[];
  retries?: number;
  kind?: string;
  seed?: string;
  counterexample?: string;
  cases?: number;
  ran?: number;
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
// one at a time under one console sink: a line a case writes is kept in that case's buffer, a line
// written while no case is open is kept as the suite's "unattributed", and neither reaches the
// terminal as it is written. The sink is lifted while the runner prints (a result, an event), so its
// own lines are never captured and a Worker's line can never be read as a protocol event. Each case
// runs inside an `AsyncLocalStorage` store naming it, which follows the Worker's own async work (a
// timer, `waitUntil`, a promise the case's requests started), so a line is attributed to the case that
// caused it whatever the wall-clock timing: one from an earlier, already-reported case is the suite's
// unattributed, labelled with that case's name. A narrow
// patch elsewhere in the runtime (the cron / queue / email drivers) saves and restores whatever is
// installed, which is this sink. A smoke warning, written by the runtime from inside a case, is the
// runner's line, not the Worker's: it goes out through `__bynkLogSink` below.
export type CaseLog = { level: string; text: string; case?: string };
/** A case that wrote logs waits for late ones until this long passes with no new line… */
export const __bynkLogQuietMs = 50;
/** …or this long after its body returned, whichever is first. A case that wrote no log never waits. */
export const __bynkLogCapMs = 500;

type LogMethod = "debug" | "info" | "log" | "warn" | "error";
const logMethods: readonly LogMethod[] = ["debug", "info", "log", "warn", "error"];
type RealConsole = globalThis.Record<LogMethod, (...args: unknown[]) => void>;
const realConsole: RealConsole = { ...(globalThis.console as unknown as RealConsole) };
const bound = (m: LogMethod): ((...args: unknown[]) => void) => realConsole[m].bind(globalThis.console);
const out = bound("log");
const err = bound("error");
// The runner's own stdout and stderr lines, which the sink never captures.
export const __bynkOut = (line: string): void => out(line);
export const __bynkErr = (line: string): void => err(line);
(globalThis as unknown as { __bynkLogSink?: unknown }).__bynkLogSink = { out: __bynkOut, err: __bynkErr };

type CaseRecord = { name: string; lines: CaseLog[]; open: boolean };
type Als = { run<T>(store: CaseRecord, f: () => T): T; getStore(): CaseRecord | undefined };
const als: Als | undefined = (() => {
  const hooks = (process as unknown as { getBuiltinModule?(id: string): { AsyncLocalStorage: new () => Als } | undefined }).getBuiltinModule?.("node:async_hooks");
  return hooks === undefined ? undefined : new hooks.AsyncLocalStorage();
})();
let current: CaseLog[] | null = null;
let unattributed: CaseLog[] = [];
const text = (args: unknown[]): string =>
  args
    .map((a) => {
      if (typeof a === "string") return a;
      if (a instanceof globalThis.Error) return a.stack ?? a.message;
      try {
        const json = globalThis.JSON.stringify(a);
        return json === undefined ? globalThis.String(a) : json;
      } catch {
        return globalThis.String(a);
      }
    })
    .join(" ");
function sinkOn(): void {
  for (const level of logMethods) {
    (globalThis.console as unknown as RealConsole)[level] = (...args: unknown[]): void => {
      const record = als?.getStore();
      const line = { level, text: text(args) };
      if (record === undefined) (current ?? unattributed).push(line);
      else if (record.open) record.lines.push(line);
      else unattributed.push({ ...line, case: record.name });
    };
  }
}
function sinkOff(): void {
  for (const level of logMethods) (globalThis.console as unknown as RealConsole)[level] = realConsole[level];
}
/** Run `f` with the real console, as the runner prints. */
function printing(f: () => void): void {
  sinkOff();
  try {
    f();
  } finally {
    sinkOn();
  }
}
const sleep = (ms: number): Promise<unknown> => new globalThis.Promise((resolve) => globalThis.setTimeout(resolve, ms));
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
function printLines(logs: CaseLog[], indent: string): void {
  for (const l of logs) {
    const [first, ...rest] = l.text.split("\n");
    const label = l.case === undefined ? "" : `[case ${globalThis.JSON.stringify(l.case)}] `;
    __bynkOut(`${indent}${label}[${l.level}] ${first}`);
    for (const more of rest) __bynkOut(`${indent}${" ".repeat(label.length + l.level.length + 3)}${more}`);
  }
}
// Hand a finished case to the runner, with its logs: an ndjson `logs` event ahead of the case's own
// event, as a smoke `warning` is, or the human lines after its result.
function deliver(r: Result, logs: CaseLog[] | undefined, onCase: (r: Result) => void): void {
  printing(() => {
    if (logs !== undefined && asNdjson) __bynkOut(globalThis.JSON.stringify({ type: "logs", logs }));
    onCase(r);
    if (logs !== undefined && !asNdjson && (!r.pass || showAll)) {
      __bynkOut("    logs:");
      printLines(logs, "      ");
    }
  });
}

// Runs a module's selected cases one at a time, each with its console lines kept (#5219), handing
// each result to `onCase` once its logs have settled. The lines no case claimed follow the last result.
export async function runLogged(
  m: { names: readonly string[]; run: (only?: string, onCase?: (r: Result) => void) => Promise<Result[]> },
  onCase: (r: Result) => void,
): Promise<Result[]> {
  const results: Result[] = [];
  const names = filter?.cases ?? [...new Set(m.names)];
  unattributed = [];
  let anyLogs = false;
  sinkOn();
  try {
    for (const name of names) {
      current = [];
      const mine = current;
      const record: CaseRecord = { name, lines: mine, open: true };
      const found = await (als === undefined ? m.run(name) : als.run(record, () => m.run(name)));
      if (found.length > 0 && filter?.cases !== undefined) matchedCases.add(name);
      if (mine.length > 0) await settleLogs(mine);
      current = null;
      record.open = false;
      anyLogs ||= mine.length > 0;
      found.forEach((r, i) => deliver(r, i === 0 && mine.length > 0 ? mine : undefined, onCase));
      results.push(...found);
    }
    if (anyLogs) await settleLogs(unattributed);
  } finally {
    current = null;
    sinkOff();
  }
  const rest = unattributed;
  unattributed = [];
  if (rest.length > 0) {
    if (asNdjson) __bynkOut(globalThis.JSON.stringify({ type: "suite-logs", logs: rest }));
    else {
      __bynkOut("  logs (unattributed):");
      printLines(rest, "    ");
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
