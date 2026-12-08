  // bynk:shared-begin test-runner#generative
  let passed = 0;
  let failed = 0;
  const PREFIX = "system \u00b7 ";
  const active = modules.filter((m) => selected(m.name.startsWith(PREFIX) ? m.name.slice(PREFIX.length) : m.name));
  if (process.env.BYNK_TEST_FORMAT === "ndjson") {
    const emit = (o: unknown) => __bynkOut(globalThis.JSON.stringify(o));
    emit({ type: "run-begin", suites: active.length });
    for (const m of active) {
      const integration = m.name.startsWith(PREFIX);
      const suite = integration ? m.name.slice(PREFIX.length) : m.name;
      const kind = integration ? "integration" : "unit";
      emit({ type: "suite-begin", name: suite, kind, tests: planned(m.names) });
      function report(r: Result) {
        if (r.pass) {
          passed++;
          emit({ type: "case", suite, name: r.name, outcome: "pass", logs: r.logs, durationMs: r.durationMs });
        } else {
          failed++;
          emit({ type: "case", suite, name: r.name, outcome: "fail", message: r.error && r.error.message, location: r.error && r.error.location, violation: r.error && r.error.violation, refusals: r.error && r.error.refusals, actual: r.error && r.error.actual, kind: r.kind, seed: r.seed, counterexample: r.counterexample, logs: r.logs, durationMs: r.durationMs });
        }
      }
      await runSelected(m.run, report);
      emit({ type: "suite-end", name: suite, unattributed_logs: __bynkLogsTake() });
    }
    emit({ type: "run-end", passed, failed, unmatched: unmatched() });
  } else {
    __bynkOut("Running tests...\n");
    for (const m of active) {
      __bynkOut(`${m.name}:`);
      function report(r: Result) {
        if (r.pass) { passed++; __bynkOut(`  \u2713 ${r.name}`); } else { failed++; __bynkOut(`  \u2717 ${r.name}`); if (r.error) __bynkOut(`    ${r.error.message}`); }
        __bynkLogsPrint(r);
      }
      await runSelected(m.run, report);
      __bynkLogsPrintUnattributed(__bynkLogsTake());
      __bynkOut("");
    }
    __bynkOut(`${passed} passed, ${failed} failed.`);
    reportUnmatched();
  }
  if (failed > 0 || unmatched() !== undefined) process.exit(1);
  // bynk:shared-end
