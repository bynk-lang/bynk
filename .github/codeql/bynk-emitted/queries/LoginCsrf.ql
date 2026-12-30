/**
 * @name Route can issue a session without the cross-site check
 * @description A non-GET route that reaches `Actor.issue` must refuse a
 *              cross-site request before its handler runs.
 * @kind problem
 * @problem.severity error
 * @security-severity 8.0
 * @precision high
 * @id bynk/emitted-login-csrf
 * @tags security
 *       external/cwe/cwe-352
 */

import javascript
import BynkReach

/** `n` is reached only when `__csrfAllowed` said yes. */
predicate checked(AstNode n) {
  exists(ConditionGuardNode g |
    g.getTest().(CallExpr).getCalleeName() = "__csrfAllowed" and
    g.getOutcome() = true and
    g.dominates(n.getFirstControlFlowNode().getBasicBlock())
  )
}

/**
 * An identity-limited route is split in two: `<route>__verify` admits the caller and the entry runs
 * the limiter before `<route>`. The check then belongs to the first half: every `Ok` it returns must
 * be checked, and the entry must call it ahead of the second.
 */
predicate checkedByVerifyStep(Route r) {
  exists(Surface verify |
    verify.getFile() = r.getFile() and
    verify.getSurfaceName() = r.getSurfaceName() + "__verify" and
    forex(ReturnStmt ret |
      ret.getContainer() = verify and
      ret.getExpr().(ObjectExpr).getPropertyByName("tag").getInit().getStringValue() = "Ok"
    |
      checked(ret)
    ) and
    forex(MethodCallExpr run |
      run.getFile().getParentContainer() = r.getFile().getParentContainer() and
      run.getFile().(WorkerFile).isPart(r.getContext(), "index") and
      run.getMethodName() = r.getSurfaceName()
    |
      exists(MethodCallExpr first |
        first.getMethodName() = verify.getSurfaceName() and
        first.getContainer() = run.getContainer() and
        first.getBasicBlock().(ReachableBasicBlock).dominates(run.getBasicBlock())
      )
    )
  )
}

from Route r, CallExpr handler, DataFlow::InvokeNode node, Function first, IssueSession issue
where
  r.getMethod() != "GET" and
  handler.getEnclosingFunction() = r and
  node.getInvokeExpr() = handler and
  first = node.getACallee() and
  reachStep*(first, issue.getEnclosingFunction()) and
  not checked(handler) and
  not checkedByVerifyStep(r)
select handler, "Route " + r.getSurfaceName() + " can $@ with no cross-site check.", issue,
  "issue a session"
