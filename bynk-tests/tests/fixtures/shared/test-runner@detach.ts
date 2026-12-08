  // bynk:shared-begin test-runner#detach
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
        const detached = (globalThis as unknown as { __bynkDetachedReports?: { kind: string; site: string; type: string | null; variant: string | null }[] }).__bynkDetachedReports?.splice(0) ?? [];
        if (r.pass) {
          passed++;
          emit({ type: "case", suite, name: r.name, outcome: "pass", detached_failures: (detached.length > 0 ? detached.length : undefined), detached: (detached.length > 0 ? detached : undefined), logs: r.logs, durationMs: r.durationMs });
        } else {
          failed++;
          emit({ type: "case", suite, name: r.name, outcome: "fail", message: r.error && r.error.message, location: r.error && r.error.location, violation: r.error && r.error.violation, refusals: r.error && r.error.refusals, actual: r.error && r.error.actual, detached_failures: (detached.length > 0 ? detached.length : undefined), detached: (detached.length > 0 ? detached : undefined), logs: r.logs, durationMs: r.durationMs });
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
        const detached = (globalThis as unknown as { __bynkDetachedReports?: { kind: string; site: string; type: string | null; variant: string | null }[] }).__bynkDetachedReports?.splice(0) ?? [];
        if (r.pass) { passed++; __bynkOut(`  \u2713 ${r.name}`); } else { failed++; __bynkOut(`  \u2717 ${r.name}`); if (r.error) __bynkOut(`    ${r.error.message}`); }
        for (const d of detached) __bynkOut(`    ! a detached effect ${d.kind === "err" ? `returned Err (${d.type}${d.variant === null ? "" : `.${d.variant}`})` : "faulted"} at ${d.site}`);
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
