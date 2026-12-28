// #5700: a request that names a build is served only by that build.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BUILD_HEADER, BUILD_REFUSED_HEADER, confirmBuild, runningBuild } from "../src/build_check.ts";

const env = { BYNK_DEPLOY_FACTS: '{"v":1,"build":"aaaa"}' };
const named = (build?: string) => new Request("https://w.example/x", { headers: build === undefined ? {} : { "x-bynk-build": build } });

test("the named build serves the request and says so, keeping the answer as it was", async () => {
  const r = await confirmBuild(named("aaaa"), env, async () => new Response("made", { status: 201, headers: { "x-own": "1" } }));
  assert.deepEqual([r.status, r.headers.get("x-own"), r.headers.get(BUILD_HEADER), await r.text()], [201, "1", "aaaa", "made"]);
});

test("another build refuses before the handler runs, and does not say which build it is", async () => {
  let ran = false;
  const r = await confirmBuild(named("bbbb"), env, async () => ((ran = true), new Response()));
  assert.equal(ran, false);
  assert.equal(r.status, 412);
  assert.equal(r.headers.get(BUILD_REFUSED_HEADER), "1");
  assert.ok(!JSON.stringify([...r.headers]).includes("aaaa") && !(await r.text()).includes("aaaa"));
});

test("a request that names no build gets the handler's own response, untouched", async () => {
  const own = new Response("x");
  assert.equal(await confirmBuild(named(), env, async () => own), own);
  assert.equal(own.headers.has(BUILD_HEADER), false);
});

test("a version that records no build serves the request, unconfirmed", async () => {
  for (const none of [{}, undefined, null, { BYNK_DEPLOY_FACTS: "{" }, { BYNK_DEPLOY_FACTS: "null" }, { BYNK_DEPLOY_FACTS: '{"v":1}' }, { BYNK_DEPLOY_FACTS: '{"build":""}' }]) {
    assert.equal(runningBuild(none), undefined);
    const own = new Response("x");
    assert.equal(await confirmBuild(named("aaaa"), none, async () => own), own);
  }
});

test("an answer with no body, and one whose headers can't be changed, are confirmed too", async () => {
  const empty = await confirmBuild(named("aaaa"), env, async () => new Response(null, { status: 204 }));
  assert.deepEqual([empty.status, empty.headers.get(BUILD_HEADER)], [204, "aaaa"]);
  const redirect = await confirmBuild(named("aaaa"), env, async () => Response.redirect("https://w.example/y", 303));
  assert.deepEqual([redirect.status, redirect.headers.get("location"), redirect.headers.get(BUILD_HEADER)], [303, "https://w.example/y", "aaaa"]);
});
