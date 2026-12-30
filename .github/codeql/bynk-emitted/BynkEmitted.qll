/**
 * Models of the Cloudflare Workers runtime that `bynk compile --target workers`
 * emits (#255). CodeQL's JavaScript/TypeScript library has no model of a
 * module Worker, so without these the stock security queries see no user input
 * in Bynk's output at all, and a scan of it passes no matter what it contains.
 *
 * Why QL rather than models-as-data: a data-extension row names code by npm
 * package (or by a `file:` path that some other file imports). The emitted
 * runtime is reached only through relative imports, and the Worker entry
 * (`workers/<ctx>/index.ts`) is imported by nothing, so neither form can name
 * it. An AST-shape model can.
 *
 * Kept deliberately small. The canaries showed what is NOT needed:
 * - no `Fetch.send` sink: `FetchProvider` ends in the global `fetch(url, …)`,
 *   which `js/request-forgery` already treats as a sink, and default call
 *   resolution follows the `deps.Fetch` wiring in `compose.ts` to it;
 * - no `Result`/`Option` flow summaries: default taint tracking already
 *   follows the emitted `{ tag, value }` codecs and their switch-unwraps.
 * What IS needed, beyond the source and the redirect sink, is `ReadBodyCappedStep`:
 * `readCapped` copies the body through a stream reader and `Uint8Array.set`, which
 * CodeQL does not follow (#4410).
 * If a canary stops firing, add the missing piece here, not before.
 */

import javascript
private import semmle.javascript.security.dataflow.ServerSideUrlRedirectCustomizations
private import semmle.javascript.security.dataflow.RequestForgeryCustomizations

/**
 * The `request` parameter of a module Worker's entry point,
 * `export default { async fetch(request, env, ctx) { … } }`. Everything the
 * emitted boundary decodes (body, query, path, headers) is read from it.
 */
class WorkerFetchRequest extends RemoteFlowSource, DataFlow::ParameterNode {
  WorkerFetchRequest() {
    exists(ExportDefaultDeclaration d, ObjectExpr o, DataFlow::FunctionNode f |
      o = d.getOperand().(Expr).getUnderlyingValue() and
      f.getFunction() = o.getPropertyByName("fetch").getInit() and
      this = f.getParameter(0)
    )
  }

  override string getSourceType() { result = "Cloudflare Worker request" }
}

/**
 * `js/server-side-unvalidated-url-redirection` takes its sources from its own
 * class (third-party-controllable request inputs), not `RemoteFlowSource`.
 */
private class WorkerRequestAsRedirectSource extends ServerSideUrlRedirect::Source instanceof WorkerFetchRequest
{ }

/**
 * A `Location` header value on a Fetch API `Response`: the `location` property
 * of `new Response(body, { headers: { location: v } })` (how
 * `httpResultToResponse` writes `HttpResult`'s 3xx variants), or
 * `headers.set/append("location", v)`.
 */
class ResponseLocationHeader extends ServerSideUrlRedirect::Sink {
  ResponseLocationHeader() {
    exists(
      DataFlow::NewNode n, DataFlow::ObjectLiteralNode init, DataFlow::ObjectLiteralNode hdrs,
      string name
    |
      n = DataFlow::globalVarRef("Response").getAnInstantiation() and
      init.flowsTo(n.getArgument(1)) and
      hdrs.flowsTo(init.getAPropertyWrite("headers").getRhs()) and
      name.toLowerCase() = "location" and
      this = hdrs.getAPropertyWrite(name).getRhs()
    )
    or
    exists(DataFlow::MethodCallNode c |
      c.getMethodName() = ["set", "append"] and
      c.getArgument(0).getStringValue().toLowerCase() = "location" and
      this = c.getArgument(1)
    )
  }
}

/**
 * `__readBodyCapped(request, cap)` (boundary.ts `readCapped`), which the emitted
 * entry uses to read a body under its `@limit(maxBody)`. It reads
 * `request.body.getReader()` chunk by chunk and copies them into a fresh
 * `Uint8Array` with `bytes.set(chunk, at)`; CodeQL models neither the stream
 * reader nor the typed-array copy as taint-preserving, so the body stopped
 * being tainted at this call and the three body canaries went unflagged (#4410).
 * Its result is the request's bytes, so it is tainted when the request is. The
 * entry then hands those bytes to `new TextDecoder().decode(…)` and `JSON.parse`,
 * so the `decode` hop is a step too. Only the entry's `__readBodyCapped` alias is
 * matched, not the bare `readCapped` inside `verifyCall`, to keep the scan's
 * reach where it was.
 */
private class ReadBodyCappedStep extends TaintTracking::SharedTaintStep {
  override predicate step(DataFlow::Node pred, DataFlow::Node succ) {
    exists(DataFlow::CallNode c |
      c.getCalleeName() = "__readBodyCapped" and
      pred = c.getArgument(0) and
      succ = c
    )
    or
    // The entry then decodes the capped bytes with `new TextDecoder().decode(bytes)`
    // before `JSON.parse`; follow that hop too rather than rely on a stock model.
    exists(DataFlow::MethodCallNode c |
      c.getMethodName() = "decode" and
      c.getReceiver().getALocalSource() = DataFlow::globalVarRef("TextDecoder").getAnInstantiation() and
      pred = c.getArgument(0) and
      succ = c
    )
  }
}

/**
 * A refined type's `Matches("…")`, as `__bynkCheck` writes it:
 * `__bynkRegExp("^(?:" + "<pattern>" + ")$", "u").test(value)`, whose whole-value match admits no
 * character that could change the host, the path's shape or the query of a URL. Only plain letter
 * and digit ranges, `-` and `_`, groups and repetition count; anything else (`.`, `/`, `:`, `\\`,
 * a negated class, any other range, such as the `+-a` of `[+-a-z]`) leaves the value tainted.
 */
class UrlSafeRefinement extends RequestForgery::Sanitizer {
  UrlSafeRefinement() {
    exists(MethodCallExpr test, DataFlow::CallNode re, string pattern, ConditionGuardNode g, Variable v |
      test.getMethodName() = "test" and
      re = test.getReceiver().flow().getALocalSource() and
      re.getCalleeName() = "__bynkRegExp" and
      pattern =
        re.getArgument(0).getStringValue().regexpCapture("(?s)\\^\\(\\?:(.*)\\)\\$", 1) and
      pattern
          .regexpReplaceAll("(?<!-)(a-z|A-Z|0-9)", "")
          .regexpMatch("([A-Za-z0-9_\\[\\](){},+*|]|-(?=[\\[\\])|]|$))*") and
      test.getArgument(0) = v.getAnAccess() and
      g.getTest() = test and
      g.getOutcome() = true and
      this.asExpr() = v.getAnAccess() and
      g.dominates(this.getBasicBlock())
    )
  }
}
