import type { ServiceBinding as __ServiceBinding } from "../boundary.ts";

export const __bynkTargets: { readonly [worker: string]: string | undefined } = globalThis.JSON.parse((globalThis as { process?: { env?: globalThis.Record<string, string | undefined> } }).process?.env?.["BYNK_TEST_TARGETS"] ?? "{}");
export const __bynkSecrets: { readonly [name: string]: string | undefined } = globalThis.JSON.parse((globalThis as { process?: { env?: globalThis.Record<string, string | undefined> } }).process?.env?.["BYNK_TEST_SECRETS"] ?? "{}");
// #5700: with `--deployed`, the build each Worker must answer from, and how long in all the run
// waits for each Worker to do so. The two header names are the runtime's (`build_check.ts`).
export const __bynkBuilds: { readonly environment?: string; readonly wait_ms?: number; readonly workers?: { readonly [worker: string]: string | undefined } } = globalThis.JSON.parse((globalThis as { process?: { env?: globalThis.Record<string, string | undefined> } }).process?.env?.["BYNK_TEST_BUILDS"] ?? "{}");
export const __bynkBuildWaited: { [worker: string]: number } = {};
// Cloudflare's own page for an address it finds no Worker for (1042, a `404`) or whose script it
// can't load (1104, a `500`), which a new Worker's address still answers now and then for up to two
// minutes. No Worker ran, so even a write may be sent again. A Bynk Worker that passes such a page on
// adds its security headers to it, so a page with them is not Cloudflare's own. If Cloudflare rewords
// the pages the write fails its case instead, which is the safe side.
export async function __bynkNoWorkerRan(response: globalThis.Response): Promise<boolean> {
  if (response.headers.has("x-content-type-options")) return false;
  const page = response.status === 404
    ? /^error code: 1042\s*$|<title>Page not found<\/title>\s*<link rel="icon"[^>]*href="https:\/\/workers\.cloudflare\.com\/favicon\.ico"/
    : response.status === 500 ? /^error code: 1104\s*$|<title>Script not found \| [^<|]* \| Cloudflare<\/title>/ : undefined;
  return page !== undefined && page.test(await response.clone().text());
}
export async function __bynkFromBuild(worker: string, build: string, method: string, send: (method: string, build: string) => Promise<globalThis.Response>): Promise<globalThis.Response> {
  const safe = method === "GET" || method === "HEAD" || method === "OPTIONS";
  const budget = __bynkBuilds.wait_ms ?? 120_000;
  // A write is sent once the build has answered a `HEAD` of the same path, so that a Worker still
  // starting up, or a version too old to refuse, is waited out by requests that change nothing.
  let probing = !safe;
  for (let pause = 100; ; pause = globalThis.Math.min(pause * 2, 1_000)) {
    const from = globalThis.performance.now();
    const response = await send(probing ? "HEAD" : method, build);
    if (response.headers.get("X-Bynk-Build") === build) {
      if (!probing) return response;
      probing = false;
      pause = 50;
      continue;
    }
    const refused = response.status === 412 && response.headers.has("X-Bynk-Build-Refused");
    // An upgrade can't carry the confirmation, so it is taken as it comes.
    if (response.status === 101) return response;
    const got = refused ? "another build answered" : `the last answer, a ${response.status}, did not say which build gave it`;
    if (!safe && !probing && !refused && !(await __bynkNoWorkerRan(response))) {
      throw new globalThis.Error(`the Worker \`${worker}\` answered a ${method} with ${response.status} without saying it is build \`${build}\`, the one last deployed to \`${__bynkBuilds.environment}\`; the ${method} may have run on another build, so it is not sent again`);
    }
    await response.body?.cancel();
    if ((__bynkBuildWaited[worker] ?? 0) >= budget) {
      throw new globalThis.Error(`the Worker \`${worker}\` did not answer from build \`${build}\`, the one last deployed to \`${__bynkBuilds.environment}\`, within ${budget / 1_000} s: ${got}`);
    }
    await new globalThis.Promise((done) => globalThis.setTimeout(done, pause));
    __bynkBuildWaited[worker] = (__bynkBuildWaited[worker] ?? 0) + (globalThis.performance.now() - from);
  }
}
export function __bynkRemoteBinding(worker: string): __ServiceBinding {
  return {
    fetch: async (req: globalThis.Request): Promise<globalThis.Response> => {
      const base = __bynkTargets[worker];
      if (base === undefined) throw new globalThis.Error(`the test target names no URL for the Worker \`${worker}\``);
      const url = new globalThis.URL(req.url);
      const body = req.method === "GET" || req.method === "HEAD" ? undefined : await req.arrayBuffer();
      const to = base.replace(/\/+$/, "") + url.pathname + url.search;
      // #5267: the route's own answer, as an in-process run reports it: a redirect (`SeeOther(_)`) is the
      // response a case asserts on, so it is not followed to the page it points at.
      const build = __bynkBuilds.workers?.[worker];
      if (build === undefined) return globalThis.fetch(to, { method: req.method, headers: req.headers, body, redirect: "manual" });
      return __bynkFromBuild(worker, build, req.method, (method, named) => {
        const headers = new globalThis.Headers(req.headers);
        headers.set("X-Bynk-Build", named);
        if (method !== req.method) headers.delete("content-type");
        return globalThis.fetch(to, { method, headers, body: method === req.method ? body : undefined, redirect: "manual" });
      });
    },
  };
}
