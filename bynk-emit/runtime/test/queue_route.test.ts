// #4652 follow-up (#3898): a Worker routes a batch from one of its own queues by the queue's exact
// name in the environment `bynk deploy` names in `__BYNK_ENVIRONMENT`, never by a prefix, and a
// batch no route takes is retried, never acknowledged. The routing vectors are the ones
// `bynk_project::environment`'s `the_queue_routing_vectors_hold` checks.
import assert from "node:assert/strict";
import { test } from "node:test";
import { queueRoute, settleUnrouted } from "../src/queue_admit.ts";

test("#4652 a queue routes only its own name in the Worker's environment", () => {
  const declared = ["jobs", "jobs-high", "mail"];
  // `default`: the variable is absent, empty or not a string.
  assert.equal(queueRoute(declared, "jobs", {}), "jobs");
  assert.equal(queueRoute(declared, "jobs-high", undefined), "jobs-high");
  assert.equal(queueRoute(declared, "jobs-high", { __BYNK_ENVIRONMENT: "" }), "jobs-high");
  assert.equal(queueRoute(declared, "jobs", { __BYNK_ENVIRONMENT: 7 }), "jobs");
  // A named environment: `<queue>-<environment>`, exactly.
  const staging = { __BYNK_ENVIRONMENT: "staging" };
  assert.equal(queueRoute(declared, "jobs-staging", staging), "jobs");
  assert.equal(queueRoute(declared, "jobs-high-staging", staging), "jobs-high");
  assert.equal(queueRoute(declared, "mail-staging", staging), "mail");
  // `jobs-high` in `default` is never `jobs` in an environment called `high`, nor the reverse.
  assert.equal(queueRoute(declared, "jobs-high", { __BYNK_ENVIRONMENT: "high" }), "jobs");
  assert.equal(queueRoute(["jobs"], "jobs-high", {}), undefined);
  // A name not deployed in the Worker's environment routes nowhere: no prefix, no other environment.
  assert.equal(queueRoute(declared, "jobs", staging), undefined);
  assert.equal(queueRoute(declared, "jobs-prod", staging), undefined);
  assert.equal(queueRoute(declared, "jobs-staging-x", staging), undefined);
  // bynk-bot's review of #4684: a group routes its members' event queues by this rule, and the
  // deploy names one in a named environment with its hash kept and its slug cut.
  const long = "bynk-dl-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-bbbbbbbb-0123abcd";
  const grouped = ["jobs", long];
  const cut = "bynk-dl-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-0123abcd-staging";
  assert.equal(queueRoute(grouped, cut, staging), long);
  assert.equal(queueRoute(grouped, `${long}-staging`, staging), undefined);
  assert.equal(queueRoute(grouped, long, {}), long);
});

test("#4652 an unrouted batch is retried and reported, never acknowledged", async () => {
  const calls: string[] = [];
  const waited: Promise<unknown>[] = [];
  const logged: unknown[][] = [];
  const error = globalThis.console.error;
  globalThis.console.error = (...args: unknown[]) => {
    logged.push(args);
  };
  const batch = {
    queue: "jobs-staging",
    retryAll: () => calls.push("retryAll"),
    ackAll: () => calls.push("ackAll"),
  };
  try {
    settleUnrouted(batch, { waitUntil: (p) => waited.push(p) });
    // In-process (no `ctx`), it is still retried.
    settleUnrouted(batch, undefined);
  } finally {
    globalThis.console.error = error;
  }
  assert.deepEqual(calls, ["retryAll", "retryAll"]);
  assert.equal(waited.length, 1);
  await assert.rejects(waited[0], /queue jobs-staging delivered a batch no consumer of this Worker takes/);
  // The name only: nothing of a message reaches the log.
  assert.deepEqual(logged, [["queue jobs-staging unrouted"], ["queue jobs-staging unrouted"]]);
});
