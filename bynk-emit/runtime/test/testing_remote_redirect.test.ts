// #5267: `bynk test --against` reports the route's own response. A `303` (or any redirect) is the
// answer the case asserts on (`SeeOther(_)`); the remote driver must not follow it to the page it
// points at, which is what an in-process run never does either.
import { test, after, before } from "node:test";
import assert from "node:assert/strict";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";

let server: Server;
let remote: typeof import("../src/testing/remote.ts");
const seen: string[] = [];

before(async () => {
  server = createServer((req, res) => {
    seen.push(`${req.method} ${req.url}`);
    const url = new URL(req.url ?? "/", "http://x");
    if (url.pathname === "/page") {
      res.writeHead(200, { "content-type": "text/html" }).end("<!doctype html>the page");
    } else if (url.pathname.startsWith("/redirect/")) {
      const status = Number(url.pathname.slice("/redirect/".length));
      res.writeHead(status, { location: "/page" }).end();
    } else if (url.pathname === "/echo") {
      const chunks: Buffer[] = [];
      req.on("data", (c) => chunks.push(c));
      req.on("end", () => res.writeHead(201, { "content-type": "text/plain" }).end(Buffer.concat(chunks)));
    } else {
      res.writeHead(404).end();
    }
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const port = (server.address() as AddressInfo).port;
  process.env["BYNK_TEST_TARGETS"] = JSON.stringify({ web: `http://127.0.0.1:${port}` });
  remote = await import("../src/testing/remote.ts");
});
after(() => server.close());

const call = (path: string, init?: RequestInit) =>
  remote.__bynkRemoteBinding("web").fetch(new Request(`http://worker.invalid${path}`, init));

for (const status of [301, 302, 303, 307, 308]) {
  test(`a ${status} is the answer, with its Location, not the page it points at`, async () => {
    seen.length = 0;
    const r = await call(`/redirect/${status}`, { method: status === 303 ? "POST" : "GET", body: status === 303 ? "a=1" : undefined });
    assert.equal(r.status, status);
    assert.equal(r.headers.get("location"), "/page");
    assert.deepEqual(seen.map((s) => s.split(" ")[1]), [`/redirect/${status}`], "the redirect was not followed");
  });
}

test("a response that is not a redirect, and a request body, pass through as before", async () => {
  const r = await call("/echo?x=1", { method: "POST", body: "hello" });
  assert.equal(r.status, 201);
  assert.equal(await r.text(), "hello");
  const page = await call("/page");
  assert.equal(page.status, 200);
});
