// #5700: a request may name the build it means, so a run just after a deploy never judges the
// version before it. For the first seconds after a deploy some requests still reach the older
// version, and a plain answer does not say which one gave it.
//
// A request with `X-Bynk-Build: <id>` is served only by the build of that id, which repeats the
// header on its answer. Any other build answers `412` with `X-Bynk-Build-Refused: 1` before a
// handler runs, so the caller may send even a write again. Neither answer says which build is
// running. A request without the header, or to a Worker whose version records no build, is served
// as if this were not here.

/** The header naming the build a request is for, repeated on that build's answer. */
export const BUILD_HEADER = "X-Bynk-Build";
/** The header marking the `412` of a build that is not the one named. */
export const BUILD_REFUSED_HEADER = "X-Bynk-Build-Refused";
/** The variable `bynk deploy` records a version's facts in, as JSON: among them its `build`'s id and its `commit`. */
const FACTS_VAR = "BYNK_DEPLOY_FACTS";

/** The fact of that name this version records, or `undefined` when it records none. */
function recordedFact(env: unknown, name: "build" | "commit"): string | undefined {
  const text = (env as { readonly [name: string]: unknown } | null | undefined)?.[FACTS_VAR];
  if (typeof text !== "string") return undefined;
  try {
    const fact = (JSON.parse(text) as { readonly [name: string]: unknown } | null)?.[name];
    return typeof fact === "string" && fact !== "" ? fact : undefined;
  } catch {
    return undefined;
  }
}

/** The id of the build this version was deployed from, or `undefined` when it records none. */
export function runningBuild(env: unknown): string | undefined {
  return recordedFact(env, "build");
}

/** The Git commit this version was built from (`<hash>`, or `<hash>-dirty`), or `undefined` when it records none. */
export function runningCommit(env: unknown): string | undefined {
  return recordedFact(env, "commit");
}

/** Serve `request` with `serve`, unless it names a build other than this one. */
export async function confirmBuild(request: Request, env: unknown, serve: () => Promise<Response>): Promise<Response> {
  const wanted = request.headers.get(BUILD_HEADER);
  if (wanted === null) return serve();
  const running = runningBuild(env);
  if (running === undefined) return serve();
  if (wanted !== running) {
    return new Response("Precondition Failed: this is not the build the request names.\n", {
      status: 412,
      headers: { [BUILD_REFUSED_HEADER]: "1", "Cache-Control": "no-store" },
    });
  }
  const response = await serve();
  // A WebSocket upgrade can't be rebuilt, so it goes back as it is, unconfirmed.
  if (response.status === 101) return response;
  // A copy, since the headers of a response passed through from `fetch` can't be changed.
  const confirmed = new Response(response.body, response);
  confirmed.headers.set(BUILD_HEADER, running);
  return confirmed;
}

// #1653: the `__` aliases emitted code imports.
export { confirmBuild as __confirmBuild };
