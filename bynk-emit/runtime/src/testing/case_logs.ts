// #5219: a case's Worker logs, kept with the case that wrote them. The runner installs one run-wide
// sink over `console` (`__bynkLogsBegin`): a line a case writes is kept in that case's buffer, a line
// written while no case is open is kept as the suite's "unattributed", and neither reaches the
// terminal as it is written. The runner's own output goes through `__bynkOut` / `__bynkErr`, which are
// the real `console` methods captured before the sink replaced them, so a Worker's line can never be
// read as a protocol event or land between result lines. A narrow patch elsewhere in the runtime
// (the cron / queue / email drivers) saves and restores whatever is installed, which is this sink.
export type CaseLog = { level: string; text: string };

/** How long a case that wrote logs waits for more: it closes once this long passes with no new line… */
export const __bynkLogQuietMs = 50;
/** …or this long after its body returned, whichever is first. A case that wrote no log never waits. */
export const __bynkLogCapMs = 500;

type Method = "debug" | "info" | "log" | "warn" | "error";
const __bynkLogMethods: readonly Method[] = ["debug", "info", "log", "warn", "error"];
type RealConsole = globalThis.Record<Method, (...args: unknown[]) => void>;
const __bynkConsole = (): RealConsole => globalThis.console as unknown as RealConsole;

// The runner's `main.ts` carries this text; a generated module reaches it through the small hooks of
// `case_log_hooks.ts`, over one object on `globalThis` (which the runtime's smoke warnings use too).
type __BynkLogSink = {
  hooks: { begin(): void; end(): Promise<CaseLog[] | undefined> };
  out: (line: string) => void;
  err: (line: string) => void;
  installed: boolean;
  current: CaseLog[] | null;
  unattributed: CaseLog[];
};
const __bynkSink: __BynkLogSink = ((globalThis as unknown as { __bynkLogSink?: __BynkLogSink }).__bynkLogSink ??= {
  hooks: { begin: (): void => __bynkLogsBegin(), end: (): Promise<CaseLog[] | undefined> => __bynkLogsEnd() },
  out: __bynkConsole().log.bind(globalThis.console),
  err: __bynkConsole().error.bind(globalThis.console),
  installed: false,
  current: null,
  unattributed: [],
});

/** The runner's own stdout line (a result, an event), never captured. */
export const __bynkOut = (line: string): void => __bynkSink.out(line);
/** The runner's own stderr line, never captured. */
export const __bynkErr = (line: string): void => __bynkSink.err(line);

function __bynkLogText(args: unknown[]): string {
  return args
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
}

function __bynkLogsInstall(): void {
  if (__bynkSink.installed) return;
  __bynkSink.installed = true;
  const target = __bynkConsole();
  for (const level of __bynkLogMethods) {
    target[level] = (...args: unknown[]): void => {
      (__bynkSink.current ?? __bynkSink.unattributed).push({ level, text: __bynkLogText(args) });
    };
  }
}

/** Open a case: install the sink once, then keep what the case writes. */
export function __bynkLogsBegin(): void {
  __bynkLogsInstall();
  __bynkSink.current = [];
}

/** Close the case: give a case that wrote logs the quiet window for late ones, and return them. */
export async function __bynkLogsEnd(): Promise<CaseLog[] | undefined> {
  const mine = __bynkSink.current;
  if (mine === null) return undefined;
  if (mine.length > 0) {
    const deadline = globalThis.Date.now() + __bynkLogCapMs;
    for (;;) {
      const seen = mine.length;
      await new globalThis.Promise((resolve) => globalThis.setTimeout(resolve, __bynkLogQuietMs));
      if (mine.length === seen || globalThis.Date.now() >= deadline) break;
    }
  }
  __bynkSink.current = null;
  return mine.length > 0 ? mine : undefined;
}

/** The lines written while no case was open since the last call, or `undefined` for none. */
export function __bynkLogsTake(): CaseLog[] | undefined {
  const lines = __bynkSink.unattributed;
  __bynkSink.unattributed = [];
  return lines.length > 0 ? lines : undefined;
}

function __bynkLogLines(logs: CaseLog[], indent: string): void {
  for (const l of logs) {
    const [first, ...rest] = l.text.split("\n");
    __bynkOut(`${indent}[${l.level}] ${first}`);
    for (const more of rest) __bynkOut(`${indent}${" ".repeat(l.level.length + 3)}${more}`);
  }
}

const __bynkLogsAll: boolean = (globalThis as { process?: { env?: globalThis.Record<string, string | undefined> } }).process?.env?.["BYNK_TEST_LOGS"] === "1";

/** The human report's logs for a case: under a failure, or under every case with `--logs`. */
export function __bynkLogsPrint(r: { pass: boolean; logs?: CaseLog[] }): void {
  if (r.logs === undefined || (r.pass && !__bynkLogsAll)) return;
  __bynkOut("    logs:");
  __bynkLogLines(r.logs, "      ");
}

/** The human report's lines no case claimed, at the end of the suite. */
export function __bynkLogsPrintUnattributed(logs: CaseLog[] | undefined): void {
  if (logs === undefined) return;
  __bynkOut("  logs (unattributed):");
  __bynkLogLines(logs, "    ");
}
