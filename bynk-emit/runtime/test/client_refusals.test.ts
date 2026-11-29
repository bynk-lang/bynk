// #4647: a refusal the generated client makes on the way out says what was wrong, never the caller's
// value. A header may be a bearer token or an API key, a cookie a session, and a refusal gets logged.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  __call,
  __cookieString,
  __eventSource,
  __headerRecord,
  __invalid,
  type BoundaryError,
  type CallFailure,
} from "../src/client/http_client.ts";
import { Ok } from "../src/result.ts";

const SECRET = "Bearer s3cret-token-VALUE";
const route = { method: "GET", path: "/things/:id", replies: { 200: [{ kind: "Ok", body: "none" as const }] } };

/** The `actual` of a failure's structural mismatch, which must hold no secret. */
function actualOf(failure: unknown): string {
  const f = failure as CallFailure;
  assert.equal(f.kind, "Invalid", JSON.stringify(f));
  const error = (f as { error: BoundaryError }).error;
  assert.equal(error.kind, "StructuralMismatch");
  return (error as { actual: string }).actual;
}

/** What the refusal a throwing `thunk` makes holds: its boundary error, as the call would return it. */
function refusal(thunk: () => unknown): BoundaryError {
  try {
    thunk();
  } catch (e) {
    const failure = __invalid(e);
    return (failure as { error: BoundaryError }).error;
  }
  throw new Error("expected a refusal");
}

const hold = (error: BoundaryError, ...secrets: string[]): void => {
  const text = JSON.stringify(error);
  for (const secret of secrets) assert.ok(!text.includes(secret), `the refusal does not hold ${secret}: ${text}`);
};

test("a typed cookie that is not RFC 6265 text is refused without its value", () => {
  const error = refusal(() => __cookieString({ sid: "abc; admin=1 s3cret" }, [{ name: "sid" }]));
  assert.equal(error.kind, "StructuralMismatch");
  assert.equal((error as { path: string }).path, "cookies.sid", "the declared field's name is kept");
  assert.equal((error as { actual: string }).actual, "an invalid cookie value");
  hold(error, "s3cret", "admin=1", "abc");
});

test("a typed header with a control character is refused without its value", () => {
  const error = refusal(() => __headerRecord({ authorization: "Bearer tok-s3cret\r\nx-injected: 1" }, [{ name: "authorization" }]));
  assert.equal((error as { path: string }).path, "headers.authorization");
  assert.equal((error as { actual: string }).actual, "an invalid header value");
  hold(error, "tok-s3cret", "x-injected");
});

test("a header list item holding a comma or quote is refused without its value", () => {
  const error = refusal(() => __headerRecord({ "x-keys": ["good", 'k3y-s3cret,"bad'] }, [{ name: "x-keys" }]));
  assert.equal((error as { actual: string }).actual, "an invalid header list item");
  hold(error, "k3y-s3cret", "good");
});

test("a failure while building a request reports its kind, never its text", () => {
  const thrown = new TypeError(`cannot encode the request for ${SECRET}`);
  const failure = __invalid(thrown);
  assert.equal(actualOf(failure), "TypeError");
  hold((failure as { error: BoundaryError }).error, "s3cret-token-VALUE");
  assert.equal(actualOf(__invalid("a thrown string " + SECRET)), "string", "a thrown non-Error is its type");
});

test("a path segment that cannot be sent is refused as a class, in a call and an event source", async () => {
  const send = (async () => new Response(null, { status: 200 })) as typeof globalThis.fetch;
  for (const id of [".", ".."]) {
    const call = await __call({ baseUrl: "https://api.example.com", fetch: send }, undefined, route, () => Ok({ params: { id } }));
    assert.equal(actualOf(call), "an invalid path segment");
    const source = __eventSource({ baseUrl: "https://api.example.com" }, route, () => Ok({ params: { id } }));
    assert.equal(actualOf(source), "an invalid path segment");
  }
});

test("typed headers on an event source are refused without their values", () => {
  const source = __eventSource({ baseUrl: "https://api.example.com" }, route, () =>
    Ok({ params: { id: "1" }, headers: { authorization: SECRET } }),
  );
  assert.equal(actualOf(source), "a typed header");
  hold((source as { error: BoundaryError }).error, "s3cret-token-VALUE");
});

test("typed cookies are refused without their values: on an event source, and in a browser call", async () => {
  const source = __eventSource({ baseUrl: "https://api.example.com" }, route, () =>
    Ok({ params: { id: "1" }, cookies: "sid=s3ssion-secret" }),
  );
  assert.equal(actualOf(source), "typed cookies");
  hold((source as { error: BoundaryError }).error, "s3ssion-secret");

  const had = Object.getOwnPropertyDescriptor(globalThis, "document");
  try {
    Object.defineProperty(globalThis, "document", { value: {}, configurable: true });
    const send = (async () => new Response(null, { status: 200 })) as typeof globalThis.fetch;
    const call = await __call({ baseUrl: "https://api.example.com", fetch: send }, undefined, route, () =>
      Ok({ params: { id: "1" }, cookies: "sid=s3ssion-secret" }),
    );
    assert.equal(actualOf(call), "typed cookies");
    hold((call as { error: BoundaryError }).error, "s3ssion-secret");
  } finally {
    if (had === undefined) Reflect.deleteProperty(globalThis, "document");
    else Object.defineProperty(globalThis, "document", had);
  }
});
