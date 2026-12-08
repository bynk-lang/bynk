// #5219: the two calls a generated module's `run` makes around each case, and the runner's own line
// writer. The sink itself is `case_logs.ts`, in the runner's `main.ts`, which installs one object on
// `globalThis`; a module looks it up when it runs, so a module with no runner (a unit test of the
// emitted code, say) simply keeps nothing and writes to the real console.
type __BynkCaseLogHooks = {
  hooks: { begin(): void; end(): Promise<{ level: string; text: string }[] | undefined> };
  out(line: string): void;
};
const __bynkCaseLogSink = (): __BynkCaseLogHooks | undefined => (globalThis as unknown as { __bynkLogSink?: __BynkCaseLogHooks }).__bynkLogSink;
export const __bynkCaseLogsBegin = (): void => __bynkCaseLogSink()?.hooks.begin();
export const __bynkCaseLogsEnd = async (): Promise<{ level: string; text: string }[] | undefined> => __bynkCaseLogSink()?.hooks.end();
export const __bynkOut = (line: string): void => (__bynkCaseLogSink()?.out ?? globalThis.console.log.bind(globalThis.console))(line);
