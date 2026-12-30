//! #3825: a route that issues a session is checked for login CSRF whatever it reaches the
//! `Actor.issue` through. The fixtures `3825_issue_login_csrf` and `3825_issue_on_safe_method` drive
//! the paths inside one context (a function, a chain of them, one passed as a value). This pins the
//! ones that leave the route's context: another context's service, called by the route, by a provider
//! or by an agent.

use std::sync::atomic::{AtomicU32, Ordering};

const IDP: &str = "context idp

consumes bynk { Cookie, Clock }

type UserId = String where NonEmpty

actor Member { auth = SignedCookie(secret = \"SESSION_KEY\", ttl = 12.hours), identity = UserId }

service begin {
  on call(user: String) -> Effect[Cookie] by Caller given Clock {
    let Ok(id) = UserId.of(user) else { Member.expire() }
    Member.issue(id)
  }
}

service end {
  on call() -> Effect[Cookie] by Caller {
    Member.expire()
  }
}
";

/// `aaa` sorts, and so is checked, before the context it consumes: the answer must not depend on it.
const WEB: &str = "context aaa

consumes idp
consumes bynk { Cookie }

capability Signer {
  fn sign(user: String) -> Effect[Cookie]
  fn leave() -> Effect[Cookie]
}

provides Signer = IdpSigner {
  fn sign(user: String) -> Effect[Cookie] {
    let c <- idp.begin(user)
    c
  }

  fn leave() -> Effect[Cookie] {
    let c <- idp.end()
    c
  }
}

agent Desk {
  key id: String
  store n: Cell[Int]

  on call sign(user: String) -> Effect[Cookie] {
    let c <- idp.begin(user)
    c
  }
}

service api from http {
  on POST(\"/service\") () -> Effect[HttpResult[String]] by Visitor {
    let c <- idp.begin(\"ada\")
    Created(\"in\").withCookie(c)
  }

  on POST(\"/provider\") () -> Effect[HttpResult[String]] by Visitor given Signer {
    let c <- Signer.sign(\"ada\")
    Created(\"in\").withCookie(c)
  }

  on POST(\"/agent\") () -> Effect[HttpResult[String]] by Visitor {
    let c <- Desk(\"a\").sign(\"ada\")
    Created(\"in\").withCookie(c)
  }

  on GET(\"/safe\") () -> Effect[HttpResult[String]] by Visitor {
    let c <- idp.begin(\"ada\")
    Ok(\"in\").withCookie(c)
  }

  on POST(\"/out\") () -> Effect[HttpResult[String]] by Visitor {
    let c <- idp.end()
    Ok(\"out\").withCookie(c)
  }

  on POST(\"/leave\") () -> Effect[HttpResult[String]] by Visitor given Signer {
    let c <- Signer.leave()
    Ok(\"out\").withCookie(c)
  }
}
";

fn compile() -> (String, Vec<String>) {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bynk_issue_csrf_reach_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("idp.bynk"), IDP).unwrap();
    std::fs::write(src.join("aaa.bynk"), WEB).unwrap();
    let result = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(src.clone())
            .target(bynk_driver::project::BuildTarget::Workers),
    );
    let _ = std::fs::remove_dir_all(&dir);
    let out = result.unwrap_or_else(|failure| {
        let errors: Vec<String> = bynk_driver::project::ProjectFailure::flatten(failure)
            .into_iter()
            .map(|e| format!("{}: {}", e.category, e.message))
            .collect();
        panic!("{errors:#?}")
    });
    let compose = out
        .artefacts
        .docs
        .iter()
        .find(|(path, _)| path.ends_with("workers/aaa/compose.ts"))
        .map(|(_, doc)| doc.text().to_string())
        .expect("compose.ts of the route's Worker");
    let warnings = out
        .warnings
        .iter()
        .map(|w| w.error.category.to_string())
        .collect();
    (compose, warnings)
}

/// Whether the compose method `name` refuses a cross-site request.
fn checked(compose: &str, name: &str) -> bool {
    let start = compose
        .find(&format!("async {name}("))
        .unwrap_or_else(|| panic!("no `{name}` in:\n{compose}"));
    let rest = &compose[start..];
    let end = rest[1..].find("\n    async ").map_or(rest.len(), |i| i + 1);
    rest[..end].contains("if (!__csrfAllowed(request, [])) return HttpResult.Forbidden;")
}

#[test]
fn a_session_another_context_issues_is_checked_at_the_route_that_plants_it() {
    let (compose, warnings) = compile();
    for route in ["http_POST_service", "http_POST_provider", "http_POST_agent"] {
        assert!(checked(&compose, route), "`{route}` in:\n{compose}");
    }
    // A route that only ends a session plants nothing, whichever operation of the same capability
    // or context issues.
    for route in ["http_POST_out", "http_POST_leave"] {
        assert!(!checked(&compose, route), "`{route}` in:\n{compose}");
    }
    assert_eq!(
        warnings,
        ["bynk.actor.signed_cookie_issue_on_safe_method"],
        "the `GET`, once"
    );
}
