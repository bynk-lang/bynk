import { __bynkShow, __bynkViolationOf } from "./expectation.ts";
import { __bynkGrouped, __bynkIsFailure, __bynkIsOverflow, __bynkOverflowNote, __bynkRng, __bynkSeed } from "./property.ts";

export type __BynkHistoryHandler = { tag: string, readOnly?: boolean, gens: Array<{ key?: string, boundaries: any[], gen: (rng: any) => any, shrink: (v: any) => any[], show: (v: any) => string }> };
// A generated call: the handler, its arguments, and which arguments reused a value drawn earlier in the
// sequence (`reused[j]`, #5262), which is what the shrinker links.
export type __BynkHistoryStep = { h: number, args: any[], reused?: boolean[] };
export type __BynkHistorySpec = { seed: number, cases: number, maxLen: number, handlers: __BynkHistoryHandler[], drive: (seq: any[]) => Promise<any[]>, body: (run: any[]) => Promise<void>, name: string, location: string, file: string };
export function __bynkGenHistory(rng: any, spec: __BynkHistorySpec): __BynkHistoryStep[] {
  const len = Math.floor(rng.next() * (spec.maxLen + 1));
  const seq: __BynkHistoryStep[] = [];
  // #5262: the values drawn so far in this sequence, by the parameter's nominal type. A step's
  // argument reuses one of them with probability 1/2 when the pool for its type is not empty, so a
  // handler keyed by an id an earlier step introduced is exercised on that id. The coin is
  // flipped only when there is something to reuse, and a type with no key is never reused.
  const pool = new Map<string, any[]>();
  for (let i = 0; i < len; i++) {
    const h = spec.handlers.length > 0 ? Math.floor(rng.next() * spec.handlers.length) : 0;
    const reused: boolean[] = [];
    const args = spec.handlers[h] ? spec.handlers[h].gens.map((g) => {
      const earlier = g.key === undefined ? undefined : pool.get(g.key);
      const again = earlier !== undefined && earlier.length > 0 && rng.next() < 0.5;
      const v = again ? earlier![Math.floor(rng.next() * earlier!.length)] : g.gen(rng);
      reused.push(again);
      if (g.key !== undefined) { const seen = pool.get(g.key); if (seen === undefined) pool.set(g.key, [v]); else seen.push(v); }
      return v;
    }) : [];
    seq.push({ h, args, reused });
  }
  return seq;
}
export async function __bynkHistoryStillFails(spec: __BynkHistorySpec, seq: __BynkHistoryStep[]): Promise<boolean> {
  let run: any[];
  try { run = await spec.drive(seq); } catch { return false; }
  try { await spec.body(run); return false; } catch (e) { return __bynkIsFailure(e); }
}
export async function __bynkShrinkHistory(spec: __BynkHistorySpec, seq: __BynkHistoryStep[]): Promise<__BynkHistoryStep[]> {
  let cur = seq.slice();
  let budget = 300;
  // Delta-debug the sequence: drop a step, re-drive, keep the reduction only if it
  // still reproduces the failure (so the printed counterexample stays reachable).
  let improved = true;
  while (improved && budget > 0) {
    improved = false;
    for (let i = 0; i < cur.length && budget > 0; i++) {
      budget--;
      const trial = cur.slice(0, i).concat(cur.slice(i + 1));
      if (await __bynkHistoryStillFails(spec, trial)) { cur = trial; improved = true; break; }
    }
  }
  // Then shrink each surviving step's arguments with the value shrinker.
  improved = true;
  while (improved && budget > 0) {
    improved = false;
    for (let i = 0; i < cur.length; i++) {
      const gens = spec.handlers[cur[i].h] ? spec.handlers[cur[i].h].gens : [];
      for (let j = 0; j < gens.length; j++) {
        // Re-read the step: an accepted change below replaced it, and the next argument's trial must
        // build on the shrunk one, not on the step as it was when this loop began.
        const step = cur[i];
        const cands = gens[j].shrink(step.args[j]);
        const key = gens[j].key;
        const shown = key === undefined ? undefined : gens[j].show(step.args[j]);
        for (const c of cands) {
          if (--budget <= 0) break;
          // #5262: a value a later step reused is one id, not several, so shrink it everywhere it was
          // reused first. Only a reuse is linked: two draws that are equal by chance are not one value
          // (and their trial would only spend budget), so a position joins the link when it is a
          // reuse itself, or when the argument being shrunk is one.
          if (shown !== undefined) {
            let others = 0;
            const linked = cur.map((st, k) => {
              const sg = spec.handlers[st.h] ? spec.handlers[st.h].gens : [];
              let hit = false;
              const a = st.args.map((v: any, l: number) => {
                const here = k === i && l === j;
                if (sg[l] !== undefined && sg[l].key === key && sg[l].show(v) === shown && (here || st.reused?.[l] === true || step.reused?.[j] === true)) {
                  hit = true;
                  if (!here) others++;
                  return c;
                }
                return v;
              });
              return hit ? { ...st, args: a } : st;
            });
            if (others > 0) {
              if (--budget <= 0) break;
              if (await __bynkHistoryStillFails(spec, linked)) { cur = linked; improved = true; break; }
            }
          }
          const nargs = step.args.slice(); nargs[j] = c;
          const nreused = (step.reused ?? []).slice(); nreused[j] = false;
          const trial = cur.slice(); trial[i] = { h: step.h, args: nargs, reused: nreused };
          if (await __bynkHistoryStillFails(spec, trial)) { cur = trial; improved = true; break; }
        }
        if (budget <= 0) break;
      }
    }
  }
  return cur;
}
export function __bynkShowHistory(spec: __BynkHistorySpec, seq: __BynkHistoryStep[]): string {
  return "[" + seq.map((st) => {
    const h = spec.handlers[st.h];
    if (!h) return "?";
    const args = st.args.map((a: any, j: number) => h.gens[j] ? h.gens[j].show(a) : __bynkShow(a)).join(", ");
    return h.tag + "(" + args + ")";
  }).join(", ") + "]";
}
// #2272: the steps of a driven run that an agent refused, each with the declaration
// that refused it. A refusal is data on the step, not a failure, so the report would
// otherwise not say which steps were refused or by what. `undefined` when none was,
// and also when the re-drive of the shrunk sequence threw before returning a run.
export function __bynkRefusalsOf(spec: __BynkHistorySpec, seq: __BynkHistoryStep[], run: any[] | undefined): Array<{ index: number, call: string, kind: string, agent: string, name: string, location: string }> | undefined {
  const out: Array<{ index: number, call: string, kind: string, agent: string, name: string, location: string }> = [];
  (run ?? []).forEach((step: any, index: number) => {
    const v = step && step.refusal;
    if (v === undefined) return;
    out.push({ index, call: spec.handlers[seq[index]?.h]?.tag ?? "?", kind: v.declaration, agent: v.agent, name: v.invariant, location: v.location });
  });
  return out.length > 0 ? out : undefined;
}
// #5262: what a run's generated steps reached, per handler: how many steps of it were generated and
// how many changed the agent's state (`old != new`). A handler none of whose steps changed
// anything, across every run, is a handler the property said nothing about.
export type __BynkHistoryReach = { handler: string, steps: number, changed: number };
// A state as the program sees it: the first commit of a fresh instance stamps its storage layout
// version (`__v`) on the stored record, which is not a change of any field the program wrote.
function withoutLayout(state: any): any {
  if (state === null || typeof state !== "object" || !("__v" in state)) return state;
  const { __v, ...fields } = state;
  return fields;
}
export function __bynkHistoryReached(spec: __BynkHistorySpec, seq: __BynkHistoryStep[], run: any[], into: __BynkHistoryReach[]): void {
  run.forEach((step: any, index: number) => {
    const h = seq[index]?.h;
    if (h === undefined || into[h] === undefined) return;
    into[h].steps++;
    if (step && __bynkShow(withoutLayout(step.old)) !== __bynkShow(withoutLayout(step.new))) into[h].changed++;
  });
}
// The note under a passing property when a handler that can write state was generated but never
// changed it, in the style of #5225's short-run note. Which handlers are idle depends on the draws, so
// the note carries the seed that repeats them (#5546).
export function __bynkHistoryNote(spec: __BynkHistorySpec, reach: __BynkHistoryReach[]): string | undefined {
  const idle = reach.filter((r, i) => r.steps > 0 && r.changed === 0 && !spec.handlers[i]?.readOnly).map((r) => "`" + r.handler + "`");
  if (idle.length === 0) return undefined;
  const which = idle.length === 1 ? `no generated ${idle[0]} step` : `no generated ${idle.slice(0, -1).join(", ")} or ${idle[idle.length - 1]} step`;
  return `passed after ${__bynkGrouped(spec.cases)} runs; ${which} changed the agent's state (seed 0x${(__bynkSeed >>> 0).toString(16)})`;
}
export async function __bynkRunHistory(spec: __BynkHistorySpec): Promise<{ pass: boolean, note?: string, reached?: __BynkHistoryReach[], error?: { message: string, location: string, violation?: { kind: string, agent: string, name: string, location: string }, refusals?: Array<{ index: number, call: string, kind: string, agent: string, name: string, location: string }> }, kind?: string, seed?: string, counterexample?: string }> {
  const rng = __bynkRng(spec.seed);
  const reach: __BynkHistoryReach[] = spec.handlers.map((h) => ({ handler: h.tag, steps: 0, changed: 0 }));
  // A sequence that overflows `Int` is set aside and another drawn, as a property's draw is; the
  // bound keeps an agent that always overflows from running for ever.
  let overflowed = 0;
  let overflow = "";
  const setAside = (seq: __BynkHistoryStep[]): boolean => {
    if (overflowed++ === 0) overflow = __bynkShowHistory(spec, seq);
    return overflowed <= spec.cases;
  };
  for (let c = 0; c < spec.cases; c++) {
    const seq = __bynkGenHistory(rng, spec);
    let run: any[];
    try { run = await spec.drive(seq); } catch (e) {
      if (__bynkIsOverflow(e) && setAside(seq)) { c--; continue; }
      return { pass: false, error: { message: String(e), location: spec.location }, kind: "history", seed: "0x" + (__bynkSeed >>> 0).toString(16) };
    }
    try {
      await spec.body(run);
    } catch (e) {
      if (__bynkIsOverflow(e) && setAside(seq)) { c--; continue; }
      if (!__bynkIsFailure(e)) {
        return { pass: false, error: { message: String(e), location: spec.location }, kind: "history", seed: "0x" + (__bynkSeed >>> 0).toString(16) };
      }
      const shrunk = await __bynkShrinkHistory(spec, seq);
      const seedHex = "0x" + (__bynkSeed >>> 0).toString(16);
      const shown = __bynkShowHistory(spec, shrunk);
      let detail = (e as any).message;
      let at = (e as any).location ?? spec.location;
      let violation = __bynkViolationOf(e);
      let finalRun: any[] | undefined;
      try { const __r2 = await spec.drive(shrunk); finalRun = __r2; await spec.body(__r2); } catch (e2) { if (__bynkIsFailure(e2)) { detail = (e2 as any).message; at = (e2 as any).location ?? spec.location; violation = __bynkViolationOf(e2); } }
      const firstLine = String(detail).split("\n")[0];
      const message = `history property failed after ${c + 1} runs (seed ${seedHex})\n  shrunk sequence:  ${shown}\n  ${firstLine}\n  reproduce: bynk test ${spec.file} --seed ${seedHex}`;
      return { pass: false, error: { message, location: at, violation, refusals: __bynkRefusalsOf(spec, shrunk, finalRun) }, kind: "history", seed: seedHex, counterexample: shown };
    }
    __bynkHistoryReached(spec, seq, run, reach);
  }
  const idle = __bynkHistoryNote(spec, reach);
  const aside = overflowed > 0 ? __bynkOverflowNote(overflowed, "sequence", overflow) : undefined;
  const note = aside === undefined ? idle : `${idle ?? `passed after ${__bynkGrouped(spec.cases)} runs`}; ${aside}`;
  return { pass: true, note, reached: reach };
}
