export type CaseResult = {
  name: string;
  pass: boolean;
  error?: { message: string; location: string; actual?: string; failed?: string[]; operands?: { expr: string; value: string }[]; violation?: { kind: string; agent: string; name: string; location: string }; refusals?: { index: number; call: string; kind: string; agent: string; name: string; location: string }[] };
  durationMs: number;
  retries?: number;
  kind?: string;
  seed?: string;
  counterexample?: string;
  cases?: number;
  ran?: number;
  reached?: { handler: string; steps: number; changed: number }[];
  note?: string;
};
export const __bynkCasePerformance = (globalThis as unknown as { performance?: { now(): number } }).performance;
export const __bynkCaseNow = (): number => (__bynkCasePerformance ? __bynkCasePerformance.now() : Date.now());
export const __bynkCaseSince = (started: number): number => Math.round((__bynkCaseNow() - started) * 100) / 100;
