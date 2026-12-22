export class ExpectationError extends Error {
  location: string;
  start: number;
  end: number;
  actual?: string;
  // #5217: for a failed `&&`, `||` or `implies`: the leaf predicates that decided it, and the
  // names (and field paths) it mentions with their values, each once, in source order.
  failed?: string[];
  operands?: Array<{ expr: string; value: string }>;
  constructor(location: string, start: number, end: number, detail: string, actual?: string) {
    super(`${detail}\n  at ${location}`);
    this.location = location;
    this.start = start;
    this.end = end;
    this.actual = actual;
  }
}
// #3980: the value a failed `expect <subject> is …` (or `expect false` in a `match` arm) tested.
// `was` prints it with `__bynkShow`; it runs only on failure, and a throw while
// printing leaves the report as it was. The message shows at most 2,000 characters; `actual`
// (the `--format json` record) carries the whole text.
function __bynkCut(full: string): string {
  return full.length > 2000 ? `${full.slice(0, 2000)}… (${full.length - 2000} more characters; \`--format json\` has the whole value)` : full;
}
function __bynkWasText(label: string, was: (() => string) | undefined): { line: string, actual?: string } {
  if (was === undefined) return { line: "" };
  let full: string;
  try { full = was(); } catch { return { line: "" }; }
  return { line: `\n  ${label} was ${__bynkCut(full)}`, actual: full };
}
export function __bynkExpectFailure(location: string, start: number, end: number, detail: string, label?: string, was?: () => string) {
  const w = label === undefined ? { line: "" } : __bynkWasText(label, was);
  return new ExpectationError(location, start, end, detail + w.line, w.actual);
}
// #5217: what a failed `expect` over `&&`, `||` or `implies` says. The generated test module
// builds the report from thunks that run only on failure, in the predicate's own short-circuit
// order, so an operand the program did not evaluate is never evaluated for the report. A leaf's
// values are printed by the thunk it is given (the same printer a top-level comparison or `is`
// report uses); a throw while building leaves the plain report.
export interface __BynkReport { lines: string[]; failed: string[]; operands: Array<{ expr: string; value: string }>; actual?: string }
function __bynkIndent(lines: string[]): string[] { return lines.map((l) => "  " + l); }
function __bynkMergeOperands(...lists: Array<Array<{ expr: string; value: string }>>): Array<{ expr: string; value: string }> {
  const out: Array<{ expr: string; value: string }> = [];
  for (const list of lists) for (const o of list) if (!out.some((x) => x.expr === o.expr)) out.push(o);
  return out;
}
// A comparison leaf: `held` is whether it held. A failed one shows `expected` and `actual`, and the
// names inside its operands; one that held shows its values only.
export function __bynkRCompare(src: string, sym: string, held: boolean, left: () => string, right: () => string, names: Array<[string, () => string]> = []): __BynkReport {
  const actual = `${__bynkCut(left())} ${sym} ${__bynkCut(right())}`;
  if (held) return { lines: [`held: ${src}`, `  actual:   ${actual}`], failed: [], operands: [] };
  return {
    lines: [`failed: ${src}`, `  expected: ${src}`, `  actual:   ${actual}`],
    failed: [src],
    operands: names.map(([expr, value]) => ({ expr, value: __bynkCut(value()) })),
  };
}
// An `is` leaf on a place, or a boolean place: the value tested.
export function __bynkRWas(src: string, held: boolean, label: string, was: () => string): __BynkReport {
  return { lines: [`${held ? "held" : "failed"}: ${src}`, `  ${label} was ${__bynkCut(was())}`], failed: held ? [] : [src], operands: [] };
}
// A leaf with no value to show: a call, say, which is never evaluated again.
export function __bynkRPlain(src: string, held: boolean): __BynkReport {
  return { lines: [`${held ? "held" : "failed"}: ${src}`], failed: held ? [] : [src], operands: [] };
}
// `&&` that is false: the first conjunct that failed. A part with a `held` is evaluated to find
// out; the part without one is the last, which failed because every earlier one held.
export function __bynkRFirstFalse(parts: Array<{ held?: () => boolean; report: () => __BynkReport }>): __BynkReport {
  for (const p of parts) {
    if (p.held === undefined || !p.held()) return p.report();
  }
  throw new Error("every conjunct held again");
}
// `||` that is false: no disjunct held, and each is reported.
export function __bynkRAllFalse(parts: Array<() => __BynkReport>): __BynkReport {
  const reports = parts.map((p) => p());
  return {
    lines: ["none held:", ...reports.flatMap((r) => __bynkIndent(r.lines))],
    failed: reports.flatMap((r) => r.failed),
    operands: __bynkMergeOperands(...reports.map((r) => r.operands)),
  };
}
// `implies` that is false: the antecedent held and the consequent did not.
export function __bynkRImplies(antecedent: () => __BynkReport, consequent: () => __BynkReport): __BynkReport {
  const a = antecedent();
  const c = consequent();
  return { lines: ["the antecedent held:", ...__bynkIndent(a.lines), ...c.lines], failed: c.failed, operands: __bynkMergeOperands(a.operands, c.operands) };
}
export function __bynkExpectCompound(location: string, start: number, end: number, head: string, build: () => __BynkReport): ExpectationError {
  let report: __BynkReport;
  try { report = build(); } catch { return new ExpectationError(location, start, end, head); }
  const lines = report.lines.map((l) => `\n  ${l}`).join("");
  const operands = report.operands.map((o) => `\n  ${o.expr} was ${o.value}`).join("");
  const e = new ExpectationError(location, start, end, head + lines + operands);
  if (report.failed.length > 0) e.failed = report.failed;
  if (report.operands.length > 0) e.operands = report.operands;
  if (report.actual !== undefined) e.actual = report.actual;
  return e;
}
// #5255: the calls a failed observation (`expect Pay.authorise called once with …`) found recorded.
// `params` are the parameters of the operation the call record keeps, each with the position of its
// argument and the printer its type calls for (the one a comparison's operands use): a `Secret` or
// an `Authorization` is not among them, so it is never read. The message lists the calls, cut at
// twelve; `actual` carries all of them, in the same printed form.
export interface __BynkObservedOp { op: string; calls: Array<{ args: unknown[]; order: number; typeKey?: string }>; params: Array<{ name: string; index: number; show: (v: unknown) => string }> }
const __bynkPlural = (n: number): string => `${n} call${n === 1 ? "" : "s"}`;
// One call: `whole` prints every argument in full (`actual`); `cut` cuts each printed argument at
// 2,000 characters, as a comparison's operand is cut (the message).
function __bynkCallText(g: __BynkObservedOp, c: { args: unknown[]; typeKey?: string }): { cut: string; whole: string } {
  const text = (cutArg: boolean): string => {
    const fields = g.params.map((p) => `${p.name}: ${cutArg ? __bynkCut(p.show(c.args[p.index])) : p.show(c.args[p.index])}`);
    return __bynkShowRecord(fields) + (c.typeKey !== undefined ? ` at ${c.typeKey}` : "");
  };
  return { cut: text(true), whole: text(false) };
}
export function __bynkRObserved(groups: __BynkObservedOp[], ordered: boolean): __BynkReport {
  const shown = (items: string[], indent: string): string[] => {
    const lines = items.slice(0, 12).map((t) => indent + t);
    if (items.length > 12) lines.push(`${indent}… ${items.length - 12} more calls`);
    return lines;
  };
  if (!ordered) {
    const g = groups[0];
    const texts = g.calls.map((c) => __bynkCallText(g, c));
    const lines = texts.length === 0 ? ["recorded: no calls"] : [`recorded: ${__bynkPlural(texts.length)}`, ...shown(texts.map((t) => t.cut), "  ")];
    return { lines, failed: [], operands: [], actual: "[" + texts.map((t) => t.whole).join(", ") + "]" };
  }
  const merged = groups.flatMap((g) => g.calls.map((c) => ({ g, c }))).sort((a, b) => a.c.order - b.c.order);
  const texts = merged.map(({ g, c }) => { const t = __bynkCallText(g, c); return { cut: `${g.op} ${t.cut}`, whole: `${g.op} ${t.whole}` }; });
  const none = groups.filter((g) => g.calls.length === 0).map((g) => g.op);
  const lines = merged.length === 0
    ? [`recorded: no calls to ${none.join(" or ")}`]
    : ["recorded, in the order issued:", ...shown(texts.map((t) => t.cut), "  "), ...none.map((op) => `  (no calls to ${op})`)];
  return { lines, failed: [], operands: [], actual: "[" + texts.map((t) => t.whole).join(", ") + "]" };
}
export function __bynkExpect(cond: boolean, location: string, start: number, end: number, detail: string, label?: string, was?: () => string): void {
  if (!cond) { throw __bynkExpectFailure(location, start, end, detail, label, was); }
}
// #3980, #5217: what a failed expectation carries beyond its message and location, for the
// case's report: the whole value a failed `is` tested (`actual`), and the leaves of a failed
// `&&`, `||` or `implies` with the places they read (`failed`, `operands`). Only the members the
// error has are returned, so a later field changes this function and not the code every test
// module emits.
export function __bynkFailureDetail(e: any): { actual?: string; failed?: string[]; operands?: Array<{ expr: string; value: string }> } {
  const out: { actual?: string; failed?: string[]; operands?: Array<{ expr: string; value: string }> } = {};
  if (e.actual !== undefined) out.actual = e.actual;
  if (e.failed !== undefined) out.failed = e.failed;
  if (e.operands !== undefined) out.operands = e.operands;
  return out;
}
// #2272: the declaration an invariant or transition violation names, as a failed case
// reports it. `undefined` for any other error, so it is omitted from the report.
export function __bynkViolationOf(e: any): { kind: string, agent: string, name: string, location: string } | undefined {
  const v = e && e.invariantViolation;
  return v === undefined ? undefined : { kind: v.declaration, agent: v.agent, name: v.invariant, location: v.location };
}
// #4035: `expect <call> violates <name>`. The claim holds when the call faulted with an
// `InvariantViolation` for the named declaration. `name` is `name`, `Agent.name` or `field.index`
// (an `@unique` constraint is named by its field and key), so a violation matches when the name
// is its own, or the agent's name before it. Anything else fails with what actually happened.
//
// #5274: it also holds when the call faulted with a `BynkContractError` for a function's
// `requires`. The error carries the clause in structured fields (`contract: { kind, fn, clause }`,
// set by the guard), and the claim matches those, never the message: `fn.clause` names a clause
// wherever in the call chain it was breached, and a bare `clause` only the one of `via`, the
// function the claim's own call is (empty when the call is not a plain function call).
export function __bynkViolates(e: any, name: string, location: string, start: number, end: number, src: string, via: string = ""): boolean {
  const v = e && e.invariantViolation;
  if (v !== undefined && (v.invariant === name || `${v.agent}.${v.invariant}` === name)) return true;
  const c = e && e.name === "BynkContractError" ? e.contract : undefined;
  if (c !== undefined && c.kind === "precondition" && (name === `${c.fn}.${c.clause}` || (name === c.clause && via === c.fn))) return true;
  let what: string;
  if (v !== undefined) {
    const kind = v.declaration === "transition" ? "transition" : v.declaration === "unique" ? "unique constraint" : "invariant";
    what = `the commit was refused by ${kind} ${v.invariant}, not ${name}`;
  } else if (c !== undefined) {
    what = `the call was refused by ${c.kind} ${c.fn}.${c.clause}, not ${name}`;
  } else {
    const raised = e && typeof e === "object" && typeof e.kind === "string" ? e.kind : e instanceof Error ? (e.message === "" ? e.name : `${e.name}: ${e.message}`) : typeof e;
    what = `the call faulted, but not with a refusal: ${raised}`;
  }
  throw new ExpectationError(location, start, end, `${src}\n  ${what}`);
}
export function __bynkViolatesNone(location: string, start: number, end: number, src: string): never {
  throw new ExpectationError(location, start, end, `${src}\n  the call returned without faulting`);
}
// #4198: a `Decimal` (`{ coefficient: bigint, scale }`) and a `Bytes` (`Uint8Array`) print in
// Bynk's own form, wherever they sit, instead of throwing in `JSON.stringify` or printing
// as a bare object. `Duration` and `Instant` are plain numbers at runtime.
function __bynkShowLeaf(x: any): unknown {
  if (x !== null && typeof x === "object" && typeof x.coefficient === "bigint" && typeof x.scale === "number") {
    const neg = x.coefficient < 0n;
    let digits = (neg ? -x.coefficient : x.coefficient).toString();
    let text = digits;
    if (x.scale > 0) {
      if (digits.length <= x.scale) digits = "0".repeat(x.scale + 1 - digits.length) + digits;
      text = digits.slice(0, digits.length - x.scale) + "." + digits.slice(digits.length - x.scale);
    }
    return (neg ? "-" : "") + text + "d";
  }
  if (x instanceof Uint8Array) return `Bytes.fromHex("${Array.from(x, (b) => b.toString(16).padStart(2, "0")).join("")}")`;
  return x;
}
// #5228: a sum variant (a plain object with a string `tag`) prints as Bynk writes it, the format a
// contract failure's message uses (`contract_show.rs`): `Ok(x)` / `Err(x)` / `Some(x)`, a payload-less
// variant as its bare name (`Declined`, `None`), any other as `Circle(radius: 5)`. `Ok` and `Some`
// A payload field named `tag` lives under `$tag` in memory (#1653) and prints as `tag`. `Ok` and `Some`
// are the wrapper only with exactly the one key `value`, `Err` with exactly `error`. A record with
// a field of its own named `tag` is indistinguishable from a variant and prints as one.
// `shown` prints one payload value, given its key (the typed printer picks its shape by key).
const WRAPPER_KEY: Record<string, string | undefined> = { "Ok": "value", "Some": "value", "Err": "error" };
function __bynkShowVariant(v: any, shown: (x: unknown, key: string) => string): string | null {
  if (typeof v.tag !== "string") return null;
  const payload = Object.keys(v).filter((k) => k !== "tag");
  if (payload.length === 0) return v.tag;
  // `Ok` and `Some` wrap `value`, `Err` wraps `error`: exactly that one key, else it is a plain variant.
  const wrapped = Object.hasOwn(WRAPPER_KEY, v.tag) ? WRAPPER_KEY[v.tag] : undefined;
  if (wrapped !== undefined && payload.length === 1 && payload[0] === wrapped) return v.tag + "(" + shown(v[wrapped], wrapped) + ")";
  return v.tag + "(" + payload.map((k) => (k === "$tag" ? "tag" : k) + ": " + shown(v[k], k)).join(", ") + ")";
}
// #5438: a record prints as Bynk writes it, `{ order: "o1", amount: 2500 }`, in every report.
// `fields` are its printed `name: value` pairs.
function __bynkShowRecord(fields: string[]): string {
  return fields.length === 0 ? "{}" : `{ ${fields.join(", ")} }`;
}
export function __bynkShow(v: unknown): string {
  try {
    if (typeof v === "bigint") return String(v);
    const leaf = __bynkShowLeaf(v);
    if (typeof leaf === "string" && leaf !== v) return leaf;
    if (Array.isArray(v)) return "[" + v.map((e) => __bynkShow(e)).join(",") + "]";
    // #4120: a set and a map print as the `Set.of` and `Map.of` that builds them.
    if (v instanceof Set) return "Set.of([" + [...v].map((e) => __bynkShow(e)).join(",") + "])";
    if (v instanceof Map) {
      return "Map.of([" + [...v].map(([k, x]) => __bynkShowRecord(["key: " + __bynkShow(k), "value: " + __bynkShow(x)])).join(",") + "])";
    }
    if (v !== null && typeof v === "object" && Object.getPrototypeOf(v) === Object.prototype) {
      const variant = __bynkShowVariant(v, (x) => __bynkShow(x));
      if (variant !== null) return variant;
      return __bynkShowFields(v, {});
    }
    return JSON.stringify(v) ?? String(v);
  } catch { return String(v); }
}

// #4229: a `Duration` as the largest unit literal that holds it exactly (`3.seconds`,
// `1.hour`, `1500.milliseconds`), an integral count only; anything else prints as the number.
export function __bynkShowDuration(ms: number): string {
  if (!Number.isInteger(ms)) return String(ms);
  const units: Array<[number, string, string]> = [
    [86400000, "day", "days"],
    [3600000, "hour", "hours"],
    [60000, "minute", "minutes"],
    [1000, "second", "seconds"],
  ];
  if (ms === 0) return "0.seconds";
  const abs = Math.abs(ms);
  for (const [size, one, many] of units) {
    if (abs % size === 0) {
      const n = ms / size;
      return `${n}.${Math.abs(n) === 1 ? one : many}`;
    }
  }
  return `${ms}.${abs === 1 ? "millisecond" : "milliseconds"}`;
}
function __bynkShowFields(v: any, shapes: Record<string, any>): string {
  return __bynkShowRecord(Object.keys(v).map((k) => k + ": " + (shapes[k] != null ? __bynkShowTyped(v[k], shapes[k]) : __bynkShow(v[k]))));
}
// A variant printed with each payload field beside its own shape (a field without one prints blind).
function __bynkShowTypedVariant(v: any, shapes: Record<string, any>): string {
  const shown = (x: unknown, k: string) => (shapes[k] != null ? __bynkShowTyped(x, shapes[k]) : __bynkShow(x));
  return __bynkShowVariant(v, shown) ?? __bynkShowFields(v, shapes);
}
// A value printed beside the shape of the `Duration`s and `Instant`s in its type
// (`bynk-emit/src/testgen/show_shape.rs`): `"D"`, `"I"`, `["l", s]`, `["o", s]`,
// `["res", ok, err]`, `["r", { f: s }]`, `["s", { Variant: { f: s } }]`.
export function __bynkShowTyped(v: unknown, shape: any): string {
  try {
    if (shape === "D" && typeof v === "number") return __bynkShowDuration(v);
    if (shape === "I" && typeof v === "number") return `Instant.fromEpochMillis(${v})`;
    if (Array.isArray(shape)) {
      const obj = v as any;
      switch (shape[0]) {
        case "l": if (Array.isArray(v)) return "[" + v.map((e) => __bynkShowTyped(e, shape[1])).join(",") + "]"; break;
        case "o":
          if (obj !== null && typeof obj === "object" && obj.tag === "None") return "None";
          if (obj !== null && typeof obj === "object" && obj.tag === "Some") return "Some(" + __bynkShowTyped(obj.value, shape[1]) + ")";
          break;
        case "res": if (obj !== null && typeof obj === "object") return __bynkShowTypedVariant(obj, { value: shape[1], error: shape[2] }); break;
        case "r": if (obj !== null && typeof obj === "object") return __bynkShowFields(obj, shape[1]); break;
        case "s": if (obj !== null && typeof obj === "object") return __bynkShowTypedVariant(obj, shape[1][obj.tag] ?? {}); break;
      }
    }
  } catch { /* fall through to the type-blind printer */ }
  return __bynkShow(v);
}
