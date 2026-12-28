// #5700: with `--deployed`, the remote driver takes an answer only from the expected build. The
// server plays a deploy settling: each request takes the next answer from `plan`, the last repeating.
import { test, after, before, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";

type Answer = "new" | "refuse" | "old" | "passed on" | keyof typeof PAGES;

// What Cloudflare answered for a Worker deployed seconds before (28 Dec 2026), cut to their heads. It
// sends the plain ones to a client that is not a browser, and the HTML ones to Node's `fetch`.
const PAGES = {
  missing: [404, "error code: 1042\n"],
  unloaded: [500, "error code: 1104\n"],
  "missing, as HTML": [404, '<!DOCTYPE html>\n<html class="no-js" lang="en-US">\n  <head>\n    <meta charSet="utf-8"/>\n    <meta http-equiv="refresh" content="30">\n    <title>Page not found</title>\n    <link rel="icon" type="image/png" href="https://workers.cloudflare.com/favicon.ico" sizes="48x48"/>\n'],
  "unloaded, as HTML": [500, '<!DOCTYPE html>\n<html class="no-js" lang="en-US">\n<head>\n<title>Script not found | web.example.workers.dev | Cloudflare</title>\n'],
} as const;
let server: Server;
let remote: typeof import("../src/testing/remote.ts");
let plan: Answer[] = [];
const seen: string[] = [];

before(async () => {
  server = createServer((req, res) => {
    const answer = plan.length > 1 ? plan.shift()! : plan[0]!;
    const chunks: Buffer[] = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      const body = Buffer.concat(chunks).toString();
      seen.push(`${req.method} ${answer}${body === "" ? "" : ` ${body}`}`);
      assert.equal(req.headers["x-bynk-build"], "aaaa");
      if (answer === "new") res.writeHead(500, { "x-bynk-build": "aaaa" }).end("broken");
      else if (answer === "refuse") res.writeHead(412, { "x-bynk-build-refused": "1" }).end();
      else if (answer === "old") res.writeHead(200).end("fine");
      else if (answer === "passed on") res.writeHead(404, { "x-content-type-options": "nosniff" }).end("error code: 1042\n");
      else res.writeHead(PAGES[answer][0]).end(PAGES[answer][1]);
    });
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const port = (server.address() as AddressInfo).port;
  process.env["BYNK_TEST_TARGETS"] = JSON.stringify({ web: `http://127.0.0.1:${port}` });
  process.env["BYNK_TEST_BUILDS"] = JSON.stringify({ environment: "staging", wait_ms: 600, workers: { web: "aaaa" } });
  remote = await import("../src/testing/remote.ts");
});
after(() => server.close());
beforeEach(() => {
  seen.length = 0;
  delete remote.__bynkBuildWaited["web"];
});

const call = (method: string, body?: string) => remote.__bynkRemoteBinding("web").fetch(new Request("http://worker.invalid/x", { method, body }));

test("a read is sent again past refusals, an older version's answer and a missing Worker", async () => {
  plan = ["refuse", "old", "missing", "new"];
  const r = await call("GET");
  assert.deepEqual([r.status, await r.text()], [500, "broken"], "the new build's own answer, broken or not");
  assert.deepEqual(seen, ["GET refuse", "GET old", "GET missing", "GET new"]);
});

test("a write waits for the build, then is sent once", async () => {
  plan = ["old", "new", "new"];
  assert.equal((await call("POST", "a")).status, 500);
  assert.deepEqual(seen, ["HEAD old", "HEAD new", "POST new a"]);
});

test("a refused write is sent again with its body, since no handler ran", async () => {
  plan = ["new", "refuse", "new"];
  assert.equal((await call("POST", "a")).status, 500);
  assert.deepEqual(seen, ["HEAD new", "POST refuse a", "POST new a"]);
});

for (const page of Object.keys(PAGES) as (keyof typeof PAGES)[]) {
  test(`a write Cloudflare ran no Worker for is sent again (${page})`, async () => {
    plan = ["new", page, "new"];
    assert.equal((await call("POST", "a")).status, 500);
    assert.deepEqual(seen, ["HEAD new", `POST ${page} a`, "POST new a"]);
  });
}

test("a Worker passing on such a page did run, so the write is not sent again", async () => {
  plan = ["new", "passed on"];
  await assert.rejects(call("POST", "a"), /answered a POST with 404/);
  assert.deepEqual(seen, ["HEAD new", "POST passed on a"]);
});

test("a write answered without a build fails, and is not sent twice", async () => {
  plan = ["new", "old"];
  await assert.rejects(call("POST", "a"), /answered a POST with 200 without saying it is build `aaaa`.*`staging`.*not sent again/);
  assert.deepEqual(seen, ["HEAD new", "POST old a"]);
});

test("the wait is bounded, and shared by every request to the Worker", async () => {
  plan = ["refuse"];
  await assert.rejects(call("GET"), /did not answer from build `aaaa`, the one last deployed to `staging`, within 0\.6 s: another build answered/);
  seen.length = 0;
  plan = ["old"];
  await assert.rejects(call("GET"), /the last answer, a 200, did not say which build gave it/);
  assert.equal(seen.length, 1, "the second request does not wait again");
});
