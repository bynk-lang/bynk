export function __bynkRecordDeps(deps: any, spec: Record<string, string[]>, obs: { log: Record<string, { args: any[]; order: number; typeKey?: string }[]>; n: number }): any {
  for (const cap of Object.keys(spec)) {
    if (!deps || !deps[cap]) continue;
    // #5206: wrap the capability itself, not the layer that counts calls in flight (virtual-time
    // modules), so recording a call cannot change what the clock waits for.
    const raw = (globalThis as unknown as { __bynkRawOf?: WeakMap<object, any> }).__bynkRawOf?.get(deps[cap]) ?? deps[cap];
    for (const op of spec[cap]) {
      const orig = raw[op];
      if (typeof orig !== "function") continue;
      const key = cap + "." + op;
      obs.log[key] = obs.log[key] ?? [];
      raw[op] = (...args: any[]) => {
        // #3945: a generic operation's call carries its type arguments as a trailing
        // `{ __bynkTypeKey }` marker (test builds only); it is recorded apart from the
        // arguments, which stay the operation's own.
        const last = args[args.length - 1];
        const keyed = last !== null && typeof last === "object" && "__bynkTypeKey" in last;
        obs.log[key].push(keyed ? { args: args.slice(0, -1), order: obs.n++, typeKey: last.__bynkTypeKey } : { args, order: obs.n++ });
        return orig.apply(raw, args);
      };
    }
  }
  return deps;
}
