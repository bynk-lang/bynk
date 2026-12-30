/**
 * What a Bynk route reaches, across the emitted Workers of one project: the
 * stock call graph, plus the calls that leave the module (another context's
 * service, an agent) and so are strings or RPC in the generated code.
 */

import javascript

/**
 * A generated file of a Worker. A context deployed alone has `workers/<ctx>/compose.ts`; contexts
 * grouped in one Worker have `workers/<worker>/<ctx>.compose.ts` each.
 */
class WorkerFile extends File {
  string project;
  string dir;
  string rest;

  WorkerFile() {
    exists(string re | re = "((?:.*?/)?)workers/([^/]+)/(.+)\\.ts" |
      project = this.getRelativePath().regexpCapture(re, 1) and
      dir = this.getRelativePath().regexpCapture(re, 2) and
      rest = this.getRelativePath().regexpCapture(re, 3)
    )
  }

  string getProject() { result = project }

  /** Holds if this is the `kind` file (`compose`, `index`) of context `ctx`. */
  predicate isPart(string ctx, string kind) {
    rest = kind and ctx = dir
    or
    rest = ctx + "." + kind and kind = ["compose", "index"]
  }
}

/** A method of the object `compose(env)` returns: the way in to one handler. */
class Surface extends Function {
  string name;
  string context;

  Surface() {
    exists(Function compose, ObjectExpr o, Property p |
      compose.getName() = "compose" and
      compose.getFile().(WorkerFile).isPart(context, "compose") and
      o = compose.getAReturnedExpr() and
      p = o.getAProperty() and
      name = p.getName() and
      this = p.getInit()
    )
  }

  string getSurfaceName() { result = name }

  /** The context, as its folder or file name spells it: `shop-api` for `shop.api`. */
  string getContext() { result = context }
}

/** An HTTP route, `http_<METHOD>_<name>`. */
class Route extends Surface {
  Route() { name.regexpMatch("http_[A-Z]+_.*") }

  string getMethod() { result = name.regexpCapture("http_([A-Z]+)_.*", 1) }
}

/** `__callService(binding, "svc", …, "ctx")` lands in the callee Worker's `compose().svc`. */
predicate serviceCall(Function caller, Surface callee) {
  exists(CallExpr c |
    c.getCalleeName() = "__callService" and
    c.getEnclosingFunction() = caller and
    callee.getSurfaceName() = c.getArgument(1).getStringValue() and
    callee.getFile().(WorkerFile).getProject() = c.getFile().(WorkerFile).getProject() and
    callee.getContext() = c.getLastArgument().getStringValue().toLowerCase().replaceAll(".", "-")
  )
}

/** `__makeDesk(key, env).sign(…)`, or the same through a local, lands in `class Desk`'s `sign`. */
predicate agentCall(Function caller, Function callee) {
  exists(MethodCallExpr c, ClassDefinition k, string agent |
    c.getEnclosingFunction() = caller and
    c.getReceiver().flow().getALocalSource().(DataFlow::CallNode).getCalleeName() =
      "__make" + agent and
    k.getName() = agent and
    k.getFile().(WorkerFile).getProject() = c.getFile().(WorkerFile).getProject() and
    callee = k.getInstanceMethod(c.getMethodName()).getBody()
  )
}

/** A step the call graph gives: a resolved call, a closure, or a function named as a value. */
predicate localStep(Function caller, Function callee) {
  exists(DataFlow::InvokeNode c |
    c.getEnclosingFunction() = caller and callee = c.getACallee()
  )
  or
  callee.getEnclosingContainer() = caller
  or
  exists(DataFlow::InvokeNode c |
    c.getEnclosingFunction() = caller and
    callee = c.getAnArgument().getAFunctionValue().getFunction()
  )
}

predicate reachStep(Function caller, Function callee) {
  localStep(caller, callee) or serviceCall(caller, callee) or agentCall(caller, callee)
}

/** A `SignedCookie` session being issued (`Actor.issue`). */
class IssueSession extends CallExpr {
  IssueSession() { this.getCalleeName() = "__issueSessionCookie" }
}
