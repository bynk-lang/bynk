---
title: Actors
---
An **actor** is a nominal boundary contract — an authentication scheme plus an
optional sealed identity — that a handler consumes on its **`by` clause**. The
compiler emits the verification at the boundary, before the body runs,
fail-closed. Actors are declared inside a `context`. For task-oriented recipes,
see [Guides — Actors & access control](/book/guides/actors/).

## Declaration

```bynk,ignore
actor <Name> { auth = <Scheme>(<config>) , identity = <Type> }   // base actor
actor <Name> = <Base> where <predicate>                          // refinement
```

## Schemes

A closed, compiler-known set. `auth = <Scheme>` with keyed config where noted.

| Scheme | Config | Identity | Protocols | Verification |
|---|---|---|---|---|
| `None` | — | `()` | any | none (anonymous; the prelude `Visitor`) |
| `Bearer` | `secret = "<ENV>"`; optional `issuer`, `audience`, `trustFrom` | a string-constructible type | `http`, `websocket` | JWT HS256 over `Authorization: Bearer …`; `sub` → identity, and the verified claims → [`claims`](#reading-claims); `401` |
| `Signature` | `secret`, `header`, optional `timestamp` + `tolerance` | none | `http` | HMAC-SHA256 over the raw body; `401` |
| `SignedCookie` | `secret = "<ENV>"`, `ttl`, optional `cookie`, `previous`, `sameSite`, `sessions` | a string-constructible type | `http`, `websocket` | a signed, expiring session cookie that Bynk issues and verifies; `sub` → identity; `401`. see [Signed cookies](#signed-cookies) |
| `Oidc` | `issuer`, `audience`, `jwks` (all URLs/ids; **no secret**); optional `trustFrom` | a string-constructible type | `http`, `websocket` | RS256/ES256 JWT verified against the provider's JWKS over `Authorization: Bearer …`; `iss`/`aud`/`exp` checked; `sub` → identity, and the verified claims → [`claims`](#reading-claims); `401` |
| `ApiKey` | `secret = "<ENV>"` (the pepper), optional `prefix`, `header` | a string-constructible type | `http` | an opaque key the service mints, stores only as a peppered hash and looks up in generated agents; the key's store answers the identity; `401`. Experimental. See [API keys](#api-keys) |
| `Internal` | — | `()`, or `CallerId` for `Caller` | `call`/`cron`/`queue` | a call's per-edge signature proves the calling context; cron and queue are platform-dispatched |
| `Foreign` | `secret = "<ENV>"`, optional `worker = "<name>"` | none | `call` | the caller, a Worker that is not Bynk, signs the call as the actor under the secret ([wire format](/reference/wire-format/#foreign-callers)); `401` unsigned, `403` where the handler does not admit it |

- **`secret`** values name an environment variable (the source the `Secrets`
  capability reads), not the key itself.
- A `Bearer` or `Oidc` actor's **`identity`** must be a context-owned,
  string-constructible type, so the minted value is sealed to the context.
- A route guarded by a `Bearer`, `Oidc`, `SignedCookie`, `Signature` or `ApiKey` actor sends
  `Cache-Control: private` on every response unless it declares its own `@cache`
  ([Authenticated responses](/reference/http/#authenticated-responses)).
- The seam **consumes** a `Bearer`, `Oidc`, `Signature` or `ApiKey` credential, as it does a `SignedCookie`'s: the
  handler's `headers: RequestHeaders` omits the `Authorization` header (so `bearer()` is `None`), or the
  signature header, and the handler sees only the identity ([Request headers](/reference/http/#request-headers)).
- On a **WebSocket**, a `Bearer` or `Oidc` token's `exp`, or a session cookie's, is checked once at the upgrade and again at every frame: a
  frame that arrives after it closes the connection with `1008 authentication expired` before
  `on message` runs ([WebSocket](/reference/websocket/#a-credential-that-expires-on-a-live-connection)).
- A `Signature` actor takes **no** `identity` and a handler using it **must** take
  a `body`, unless the actor declares an [envelope](#envelope); it is HTTP-only.
- An **`Oidc`** actor names **no secret** — its trust root is the provider's
  public JWKS. It is HTTP-only and may be a member of a sum ([a cookie or a token on one route](#a-cookie-or-a-token-on-one-route)), but
  not a refinement base; `alg: none` and symmetric `HS*` are rejected, as is a
  token whose `sub` is empty or missing. A `system` suite can show the seam does so
  (`by WrongAlgorithm`, `by NoSubject`; see
  [the failure principals](/reference/testing/#failure-principals)).
- A **`Foreign`** actor is a caller that is not Bynk, declared by the context it
  calls. Its name starts with a capital letter, so it never reads as a
  context's; it takes **no** `identity` (the actor is the identity); its
  `secret` must be a string, may not be a `BYNK_CALL_` edge key's name, and may
  not be any other actor's secret in the context. `bynk deploy` mints the
  secret, sets it on the context, and prints the `wrangler secret put` for the
  foreign Worker's operator, naming the Worker when `worker` is given.

## Signed cookies

A `SignedCookie` actor authenticates a browser from a session cookie that Bynk itself issues
and verifies, so there is no token to mint elsewhere:

```bynk,ignore
actor User {
  auth = SignedCookie(
    cookie = "__Host-session",       // optional; this is the default
    secret = "SESSION_KEY",          // env var holding the signing key
    previous = "SESSION_KEY_PREV",   // optional; accepted for verification only
    ttl = 12.hours                   // required
  ),
  identity = UserId
}
```

| Key | Meaning |
|---|---|
| `secret` | the environment variable holding the signing key (never the key). Required |
| `ttl` | how long an issued cookie is valid, a positive whole number of seconds. Required; over 30 days warns |
| `cookie` | the cookie's name; defaults to `__Host-session`; a name without the `__Host-` prefix warns |
| `previous` | the key being rotated out, accepted for verification only |
| `sameSite` | `Lax` (the default), `Strict` or `Unrestricted` |
| `sessions` | `true` keeps each session in a generated agent the seam checks on every request, so a session can be ended on the server (see [Revocable sessions](#revocable-sessions)); `false`, the default, keeps the cookie stateless |

The cookie's `Domain` and `Path` are not configurable: it is always host-only with `Path=/`.
The identity is minted from the cookie's `sub` and must be a string-constructible type the
context owns, as for `Bearer`. A `SignedCookie` secret may not be any other actor's secret.

**What the seam does.** A route guarded by a `SignedCookie` actor runs, before the body:

1. **A CSRF check**, on `POST`, `PUT`, `PATCH` and `DELETE` (a `GET` is safe and skips it, as
   do `GET`, `HEAD` and `OPTIONS` on an [`ANY`](/reference/http/#pass-through-routes) route). Only a request
   whose `Sec-Fetch-Site` is `same-origin` passes on its own. Any other (`same-site`, `cross-site`, `none`, a
   user-initiated navigation that a state-changing request is not, or an unknown value) must carry an
   `Origin` that is **exactly** one of the service's [`cors`](/reference/http/#cors) origins (scheme,
   host and port; the service must declare `credentials: true`, a sibling subdomain counts only if it is
   listed, and a wildcard or `null` never qualifies). When the browser sent no `Sec-Fetch-Site` at all, this
   request's own origin passes too. A request that reveals neither header is refused. Failure is `403`.
2. **Reading the cookie.** A missing cookie, or one sent more than once (a sign of cookie tossing
   from another path or subdomain), is `401`.
3. **Verifying it.** HMAC-SHA-256 under `secret`, or `previous` when the cookie's `kid` names it;
   the cookie must be for this actor, unexpired, issued no later than now, and valid for no longer
   than the actor's current `ttl`. Any failure is `401`. A signing key that is missing, not
   base64url, or shorter than 32 bytes faults the request (`500`, and the log names the variable),
   never a quiet accept.
4. **Minting the identity** from the verified `sub`; a `sub` that violates the identity type's
   refinement is `401`.
5. **Checking the session**, only with `sessions = true`: the cookie must carry a session id, and the
   identity's session agent must hold it live. A cookie without one, or one the agent has dropped, is
   `401`. The check runs after the signature, so a forged cookie never costs an agent call.

## Issuing and deleting the cookie

In any file of the context that declares it, a `SignedCookie` actor has two members (three with
`sessions = true`: `revokeAll`, below), so no other context can mint its identity. The calls are written with
the actor's name, and a `by u: User` binding has none of them (`.identity` only):

```bynk,fragment
on POST("/login") (body: LoginRequest) -> Effect[HttpResult[String]] by v: Visitor given Clock {
  let Ok(id) = UserId.of(body.user) else { BadRequest("bad user") }
  let c <- User.issue(id)               // Effect[Cookie]
  Created("welcome").withCookie(c)
}

on POST("/logout") () -> Effect[HttpResult[()]] by u: User {
  NoContent.withCookie(User.expire())   // Cookie
}
```

`User.issue(identity)` takes the actor's identity type and answers an `Effect[Cookie]`: the signed
cookie, valid for the actor's `ttl`. It reads the time from the [`Clock`](/reference/bynk-capabilities/),
so the handler lists `Clock` in `given` (`bynk.actor.signed_cookie_issue_needs_clock`), and a test can stub
it. It can be called in a service handler or in a `fn` of the context, where the signing key arrives, and a `fn`
lists `Clock` in its own `given` and is called as any effectful function is. It cannot be called in a provider or
an agent (`bynk.actor.signed_cookie_issue_outside_handler`). The `Cookie` it returns is built by the scheme, not by you: the configured name,
`HttpOnly`, `Secure`, `Path=/`, no `Domain`, the actor's `SameSite` and a `Max-Age` equal to `ttl`.
There are no attributes to get wrong, so you attach it with `withCookie` and nothing else.
`User.expire()` is the matching deletion (same name and path, empty, `Max-Age=0`), so a logout cannot
miss the cookie it set. It can be called in a handler or a `fn` of the context, so a helper such as
`fn clearSession() -> Cookie { User.expire() }` serves every route, in any file.

### The route that issues is checked for login CSRF

A route that issues a session cannot be guarded by that actor (the caller has no session yet), so it is
the route where **login CSRF** happens: a hostile page makes a signed-out visitor's browser post the
attacker's own credential, and the victim then works signed in as the attacker. `SameSite` does not help,
because the attacker wants the cookie set. So a non-`GET` route that calls `Actor.issue(...)` is
checked **before the body runs**, exactly as a route guarded by a signed-cookie actor is (above). It makes no
difference where the call is: in the route's own body, in a function it calls or passes on, or in another
context's service that answers the cookie:

- `Sec-Fetch-Site: same-origin` passes; `cross-site` and `same-site` are refused, as is `none`;
- with no `Sec-Fetch-Site`, `Origin` must be **exactly** one of the service's `cors` origins, or this
  request's own origin;
- a request that sends neither header is refused, `403`, and the body never runs.

The service therefore needs `cors { origins: [...], credentials: true }` for a sign-in made from another
origin. A service with no `cors` accepts an issuing request from its own origin only. There is no opt-out.
A non-browser client (a native app or a server) posting to a sign-in route must send an `Origin` listed in
`cors` or `Sec-Fetch-Site: same-origin`, or use a `Bearer` actor instead. A `GET` that issues is outside the
check and warns (`bynk.actor.signed_cookie_issue_on_safe_method`); sign in with a `POST`. A `GET` guarded by the
same actor that re-issues its caller's own session (a sliding expiry) has nothing to plant and does not warn.
An [`ANY`](/reference/http/#pass-through-routes) route that issues any other session is checked on every method,
`GET` included.

A stateless cookie (the default) **cannot be revoked** before it expires: a copy a user already took keeps
working until then. `expire` removes it from this browser; it does not invalidate the cookie. Keep the `ttl`
short, or set `sessions = true` (below) so a session can be ended on the server.

### Revocable sessions

`SignedCookie(…, sessions = true)` makes each session a server-side record. The cookie carries a session id
(`sid`), and the compiler generates an agent, `<Actor>Sessions`, keyed by the identity, that holds that
identity's live sessions with their expiry. It appears in the schema lock and is deployed and migrated like
any agent you write; its shape is the compiler's to evolve.

- `User.issue(identity)` adds a session to the identity's agent before it signs the cookie, so a cookie
  never exists for a session the agent does not know. Expired sessions are dropped as new ones are added.
- `User.expire()` ends the *current* session in the agent, then answers the deleting cookie. With
  `sessions = true` it is an `Effect[Cookie]` (bind it with `<-`) and can only be called in a service handler,
  not in a `fn`, because it needs the actor's session store (`bynk.actor.session_call_in_fn`). A handler the actor does not guard has no session to end and only gets the cookie.
- The seam asks the agent on every request, after the signature check. A session that was ended, has
  expired in the agent, or never existed is `401`, so a copy of an `expire`d cookie replayed from another
  browser is refused.

Because every authenticated request makes one agent call, `sessions` is opt-in and the stateless cookie stays
the default. A hot identity is one user's own sessions, so contention is unlikely. A cookie signed before
`sessions` was switched on carries no session id and is refused (`401`): switching it on logs everyone out.

`User.revokeAll(identity)` ends **every** session of one identity: an `Effect[()]` that takes the actor's
identity type and can only be called in a service handler, not in a `fn`, because it needs the actor's session
store (`bynk.actor.session_call_in_fn`). Use it to log out everywhere and
after a password change or an account compromise; another identity's sessions are untouched. It exists only
with `sessions = true` (a stateless actor has no sessions to revoke: `bynk.types.method_not_found`).

```bynk,fragment
on POST("/password") (body: NewPassword) -> Effect[HttpResult[()]] by u: User given Accounts {
  let _ <- Accounts.setPassword(u.identity, body)
  let _ <- User.revokeAll(u.identity)   // every session for this user, this one included
  NoContent
}
```

In a handler guarded by an [actor sum](/book/guides/actors/multiple-callers/) that has a cookie member, the
cookie arm checks the session the same way and `expire()` ends the verified session, so a sum route logs out
like a single-actor route.

Revocation takes effect on the next request, not on the response that ends it: a request already past the
seam finishes. An agent that cannot answer faults the request (`500`) rather than admitting it.

The handler never sees the credential: the router leaves the session cookie out of the handler's
`cookies` record and raw `RequestCookies` view, and a record that names it is refused
(`bynk.actor.signed_cookie_read_directly`). `bynk deploy` mints the `secret` variable when it is unset (see [Signed cookies](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#session-keys)).
A `system` suite signs in as `by User("ada")`; with `sessions = true` that is one session per principal and
case, like one browser, so a later call in the case replays the same cookie and sees a session that `expire()`
or `revokeAll` ended as `401`. It probes the seam with `by Nobody`, `by Forged` and
`by Expired`, and, with `sessions = true`, `by Revoked` (see
[the failure principals](/reference/testing/#failure-principals)); a case's own
`Sec-Fetch-Site` and `Origin` headers probe the CSRF check.

`bynk openapi` documents a route a `SignedCookie` actor guards with an `apiKey` security scheme
`in: cookie`, named after the cookie, and lists the seam's refusals as responses: `401` always and, on a
state-changing method, `403` for a cross-site request.

### What a signed cookie does and does not protect against

It **does**: reject a cookie that was forged, altered, issued for another actor, signed with a key the
seam does not hold, expired, or sent twice; refuse a cross-site state-changing request that the service
does not list, including a cross-site sign-in (login CSRF); keep the credential out of the handler (its `cookies` and `headers` views omit it); and
keep the cookie from page scripts (`HttpOnly`), from plain HTTP (`Secure`), and from sibling subdomains
(`__Host-` and no `Domain`).

It does **not**: hide the cookie's contents. The value is **signed, not encrypted**: anyone holding the
cookie can read its `sub`, so never put a secret in an identity. It cannot be revoked before `ttl`
(above). It does not stop a script already running on your own origin, and it is not a defence against a
stolen device. Rotating `secret` (moving the old value to `previous`, then dropping it) is how every
cookie is ended at once.

A `SignedCookie` actor may be a member of a sum, so one route admits a browser's session cookie or an
API client's token (below). It cannot be the base of a refinement actor, and cannot guard a
`@cache(scope: public)` route (`bynk.actor.signed_cookie_public_cache`).

### A cookie or a token on one route

```bynk,fragment
actor User      { auth = SignedCookie(secret = "SESSION_KEY", ttl = 12.hours), identity = UserId }
actor ApiClient { auth = Oidc(issuer = "https://id.example", audience = "api", jwks = "https://id.example/jwks"), identity = UserId }

service api from http {
  on POST("/orders") (body: NewOrder) -> Effect[HttpResult[Order]] by who: ApiClient | User {
    match who {
      ApiClient(c) => Ok(c)
      User(u)      => Ok(u)
    }
  }
}
```

The members are checked **in the order they are written**, and the first that verifies is the actor the
body matches on. Each arm runs its own seam, so the cookie arm's cross-site check belongs to the cookie arm:

- A request with **no session cookie** never meets it. A token client that sends only `Authorization`
  is checked by the token arm, whichever is listed first.
- A **state-changing** request with a session cookie must pass the cross-site check
  (`Sec-Fetch-Site: same-origin`, or an `Origin` among the service's credentialed `cors` origins) for
  the cookie arm to resolve. A cross-site request carrying **only** a cookie is refused `403`, and the
  same request carrying a valid token is admitted by the token arm.
- A request that no arm resolves is `401`, as for any sum, unless the cookie arm refused it as cross-site,
  which is `403`.
- A request carrying **both** a cookie and a token is resolved by the order. List the token arm first
  when clients may hold both, so an explicit token wins over an ambient cookie, and a cross-site
  page cannot succeed through the cookie by attaching a forged token.

An arm's identity is its `identity`, as in any sum, and a `Bearer` arm reads its verified claims through a
second binder ([In an actor sum](#in-an-actor-sum)). Two
cookie members, or two members of one scheme, are still refused (`bynk.actor.duplicate_sum_scheme`), but for `ApiKey` members, which are told apart by prefix ([API keys in an actor sum](#api-keys-in-an-actor-sum)), as is
a refinement in a sum (`bynk.actor.refinement_in_sum`).

## API keys

An `ApiKey` actor authenticates opaque, revocable keys that the service mints and hands to its
customers. The compiler generates the key format, the storage, the constant-time comparison and the
verification seam, so no handler writes any of it.

```bynk,fragment
actor Client {
	auth = ApiKey(secret = "CLIENT_KEY_PEPPER", previous = "CLIENT_KEY_PEPPER_PREV", prefix = "acme", ttl = 90.days),
	identity = AccountId
}
```

| Key | Meaning |
|---|---|
| `secret` | The environment variable holding the **pepper**, the key every stored hash is made with. Required. `bynk deploy` mints it when unset, as it mints a `SignedCookie` key, but never replaces a set one, even under `--force` (see [the deployed pepper](#the-deployed-pepper)) |
| `prefix` | The key's leading tag, 2 to 16 lower-case letters and digits, starting with a letter. Default `bk`. Each `ApiKey` actor in a context needs its own (`bynk.actor.api_key_prefix_shared`) |
| `header` | A header to read the key from, such as `x-api-key`. Absent, the key is read from `Authorization: Bearer <key>` |
| `previous` | The environment variable holding the pepper being rotated out, read for verification only (see [rotating the pepper](#rotating-the-pepper)). Optional, and unset outside a rotation |
| `ttl` | How long a minted key is valid, a positive whole number of seconds such as `90.days`. Absent, keys do not expire |

The config keys are a closed set (`bynk.actor.api_key_unknown_key`). The identity is a
context-owned, string-constructible type. The pepper's variable may not be another actor's `secret`
or `previous` (`bynk.actor.api_key_secret_shared`). The scheme, its types and its warning are
experimental: list the types in `[unstable] allow`.

### The deployed pepper

`bynk deploy` sets the pepper as a Worker secret, once per environment:

- **Unset:** it mints one (32 random bytes, base64url).
- **Already set:** it keeps it. **`--force` does not replace it.** `--force` replaces a
  `SignedCookie` signing key, but a set pepper is kept, and the deploy says so, because a new
  pepper ends every key issued under the old one: each stored hash was made with it. To change
  it without ending every key, [rotate it](#rotating-the-pepper).
- **Supplied:** a value you set for the variable in the environment or in `--secrets-file` replaces
  the pepper, whether or not one is set. Do this only to end every key on purpose: once the new
  pepper is set, **every key issued before is refused**, and each holder needs a new one. A supplied
  value must be unpadded base64url of at least 32 bytes.

The plan shows which: `secret set CLIENT_KEY_PEPPER (managed)` on a Worker's first deploy, `secret
keep CLIENT_KEY_PEPPER (managed; minted only if missing)` on every redeploy, `--force` included, and
`secret set CLIENT_KEY_PEPPER (supplied)` when you supply a value. The plan runs before `deploy`
signs in, so it cannot see whether the pepper is set; it states the rule instead.

Each environment (`--env`) holds its own pepper and its own key store, so a key works only in the
environment that issued it.

### Rotating the pepper

**A pepper `bynk deploy` minted cannot be rotated**, because nobody holds its value: Cloudflare never
returns a secret, so the old value cannot be moved into `previous`. To keep the option to rotate,
supply your own pepper (in the environment or `--secrets-file`) from the first deploy, and keep a
record of it. When an actor declares `previous` and its pepper is managed, the plan says so (`note
CLIENT_KEY_PEPPER: rotation needs a supplied pepper; …`). Supplying a pepper later replaces the
minted one and ends every key issued under it.

To rotate a pepper you supplied:

1. **Deploy with both.** Supply the new value as `secret` and the old one as `previous` (for
   example `CLIENT_KEY_PEPPER=<new>` and `CLIENT_KEY_PEPPER_PREV=<old>` in `--secrets-file`). The
   seam hashes a presented key under both, and the store compares the hash its record names. A key
   admitted under `previous` is re-hashed under `secret` in the same request, and `list` shows each
   key's `pepper`: `Current` once re-hashed, `Previous` until then.
2. **Wait, and sweep.** Once the deploy has fully rolled out and you have confirmed the new config,
   `Client.sweep(identity)` removes the identity's expired keys and its keys under neither pepper,
   and answers an `ApiKeySweep`: `expired` and `retired`, the counts it removed, and `previous`, how
   many still remain under `previous`, the keys that would stop working if you dropped it now. Sum
   `previous` over your identities to decide when to drop. **Do not sweep mid-rollout**: a Worker
   still on the old config sees every key already re-hashed under the new pepper as under neither,
   and its sweep would delete those keys. A mistyped `previous` has the same effect, so check that
   keys still verify before you sweep.
3. **Drop `previous`.** Remove the variable (`wrangler secret delete CLIENT_KEY_PEPPER_PREV`) and
   deploy. **Every key not used since the rotation began stops working**: its hash was made with the
   old pepper, and a stored hash cannot be re-keyed without the secret, which is never stored. Such a
   key gets the ordinary `401`, after the same work as any other refused key, and `list` shows it as
   `Retired` until a `sweep` removes it. `mint` never removes a `Retired` key, so it counts towards
   the 100-key limit until a sweep.

### Expiry and last use

With a `ttl`, a key's `expires` is its creation time plus the `ttl`. The seam compares the presented
key first and checks expiry after, so an expired key gets the same `401` after the same work as a
forged one. `mint` and `list` remove expired keys, and they no longer count towards the 100-key
limit; a `Retired` key still counts until a `sweep` ([rotating the pepper](#rotating-the-pepper)). Without a `ttl` a key never expires: review `list` from time to time, or revoke keys you no
longer recognise.

An admitted key's last use is recorded **at most once an hour**, which is enough to spot a stale key.
The check itself only reads: a refused key never writes to the store, and an admitted one writes
only when its last use is an hour old or it is being re-hashed during a rotation, in a second call
after the first.

### The key

```text
acme_3kTq9…(33 characters)_Zp0x…(43 characters)Hc81Qa
^^^^ ^^^^^^^^^^^^^^^^^^^^^ ^^^^^^^^^^^^^^^^^^^^^^^^^^^^
prefix  key id                secret             checksum
```

- **The id** is public: safe to log, to show in a console and to name a key by. It is 24 random
  bytes: a 16-byte handle naming the key's store, then an 8-byte key number in it. Nothing in it is
  derived from the identity, so a key does not reveal whose it is.
- **The secret** is 32 bytes from the platform's random generator. It is shown once, when the key is
  minted, and never stored or logged.
- **The checksum** is a CRC32 of everything before it. It is not a security control: it lets a secret
  scanner confirm a leaked key offline, and lets the seam refuse a mistyped key without a lookup.

Every field is big-endian base62 (`0-9A-Za-z`), padded with `0` to its width, so a key is at most
100 characters and has exactly one spelling. A presented key longer than 128 characters is refused
before it is parsed.

### What is stored

The service stores only `HMAC-SHA-256(pepper, secret)`, in two agents the compiler generates and
names after the actor:

- **`<Actor>Keys`**, keyed by the handle in each key's id, holds one identity's keys: the hash, the
  pepper it was made under, the label, when it was created, when it expires and when it was last
  used. It is the only agent a request asks.
- **`<Actor>KeyOwner`**, keyed by the identity, holds that identity's handle. Only `mint` uses it.

They are ordinary agents in the schema lock and the deploy migration. Their names are reserved in the
context (`bynk.actor.api_key_agent_name_reserved`), with the record `<Actor>KeyCheck` the check
answers. The pepper never reaches either: the seam and
`mint` compute the hash and send it, so a copy of the agents' storage is useless without the Worker's
secrets. One identity holds at most 100 keys.

### Verification

Before the handler runs, the seam:

1. reads the key from the actor's `header`, or from `Authorization: Bearer`. A missing key, or a
   header sent more than once, is `401`;
2. parses it: the length, the prefix, the three parts, base62 and the checksum. A malformed key is
   `401` **with no lookup**;
3. computes the hash under the pepper. A missing or short pepper faults the request, naming the
   variable and never its value;
4. asks `<Actor>Keys(handle)`, which compares the hash in constant time against the record's (under
   `previous` too while it is set). A key number its store never held, a handle no store holds, or
   a record under neither pepper is compared against a fixed dummy hash, so the work is the same as
   for a wrong secret. An expired key is refused after the compare;
5. mints the identity through the identity type's `of`;
6. runs the handler. The key's header is hidden from the handler's `headers: RequestHeaders`, and a
   typed `headers` field that reads it is `bynk.http.headers_field_consumed`.

Every refusal from step 2 on is the same `401`, with the same body and headers, whatever failed. A
key-store fault is never an admission and never a `401`, so a client does not conclude its key is
bad: an unreachable store faults the request (`500`), and a store that cannot answer in time is
`503` with `Retry-After: 1`, as on any route that calls an agent.

Nothing is cached, so a key stops working on the next request after it is removed. The price is one
Durable Object round trip on every authenticated request, and every key of one identity is checked
by that identity's one store, which runs one request at a time. Give each client process its own
key rather than sharing one at a high rate.

**Limit requests before the key is checked.** Anyone can make a well-formed key (the checksum is
public), and each one costs a key-store request. A route an `ApiKey` actor guards should carry
`@rateLimit(Limiter, key: clientIp)`, which is asked before authentication; one that does not is
the warning `bynk.actor.api_key_unlimited`. A service rate-limited at its edge can leave the
warning. A `key: identity` limit alone does not help, because a fabricated key never verifies, but
the two can sit on one route: the address limit is asked first, then the key is verified, then the
caller's limit, so one route bounds both a flood of bad keys and each client's use.

An `ApiKey` actor is HTTP only: on a WebSocket `on open` it is `bynk.actor.scheme_not_admissible`,
because the upgrade does not ask the key store, so a removed key would keep its socket. On an HTTP
route it may be a member of an actor sum.

### API keys in an actor sum

```bynk,fragment
actor Partner { auth = Bearer(secret = "PARTNER_KEY"), identity = UserId }
actor Client  { auth = ApiKey(secret = "CLIENT_KEY_PEPPER", prefix = "acme"), identity = UserId }
actor Robot   { auth = ApiKey(secret = "ROBOT_KEY_PEPPER", prefix = "beta", header = "X-Api-Key"), identity = UserId }
actor Browser { auth = SignedCookie(secret = "SESSION_KEY", ttl = 12.hours), identity = UserId }

service api from http {
  @rateLimit(PerIp, key: clientIp)
  on GET("/whoami") () -> Effect[HttpResult[String]] by who: Partner | Client | Robot | Browser {
    match who {
      Partner(p) => Ok(p)
      Client(c)  => Ok(c)
      Robot(r)   => Ok(r)
      Browser(b) => Ok(b)
    }
  }
}
```

An `ApiKey` member runs the [verification](#verification) above as its arm, in the sum's order:

- **Its arm is skipped, with no lookup, for a key without its prefix.** So several `ApiKey` actors
  share a sum, told apart by prefix, and a key never reaches another member's store. Two with one
  prefix are already refused at the actors (`bynk.actor.api_key_prefix_shared`), so the sum adds
  no second error.
- **A key never reaches a `Bearer` or `Oidc` arm**, whatever the order: a token arm reading
  `Authorization` skips a credential that starts with `Bearer <prefix>_` for any `ApiKey` member
  that reads `Authorization`. A JWT never starts that way.
- **A refused key leaves the request to the later members**, as any refused credential does in a
  sum: a later cookie arm may still resolve it, and a sum ending in `Visitor` admits it as `Visitor`.
  When no member resolves it, it is the same `401` as any other refusal in the sum.
- **A key-store fault ends the request.** It never falls through to a later arm or to `Visitor`: an
  unreachable store is `500`, and a busy one `503` with `Retry-After: 1`.
- **Every member's header is hidden** from the handler, whichever arm resolves: a refused key may
  still be a live secret.
- An `ApiKey` arm binds its identity only (`Client(c)`); a second binder is
  `bynk.types.pattern_arity`.

An `ApiKey` member reads a token, so list it before a cookie arm, as for any [token
arm](#a-cookie-or-a-token-on-one-route). The route warns `bynk.actor.api_key_unlimited` without a
`clientIp` limit, as a route the actor guards alone does.

### Minting a key

```bynk,fragment
consumes bynk { Clock, ApiKeyLabel, ApiKeySecret }

type NewKey = { label: ApiKeyLabel }

service console from http {
	@rateLimit(PerIp, key: clientIp)
	on POST("/keys") (body: NewKey) -> Effect[HttpResult[ApiKeySecret]] by u: User given Clock {
		let r <- Client.mint(u.identity, body.label)
		match r {
			Ok(key) => Created(key),
			Err(_) => Conflict("too many keys"),
		}
	}

	@rateLimit(PerIp, key: clientIp)
	on GET("/keys") () -> Effect[HttpResult[List[ApiKeyInfo]]] by u: User given Clock {
		let keys <- Client.list(u.identity)
		Ok(keys)
	}

	@rateLimit(PerIp, key: clientIp)
	on DELETE("/keys/:id") (id: ApiKeyId) -> Effect[HttpResult[()]] by u: User {
		let gone <- Client.revoke(u.identity, id)
		if gone { NoContent } else { NotFound }
	}
}
```

| Member | Type | Notes |
|---|---|---|
| `mint(identity, label)` | `Effect[Result[ApiKeySecret, TooManyKeys]]` | Needs `given Clock`. Only in a service handler, where the pepper is (`bynk.actor.api_key_mint_outside_handler`). `TooManyKeys` when the identity already holds 100 |
| `list(identity)` | `Effect[List[ApiKeyInfo]]` | Needs `given Clock`. Each key's id, label, creation time, expiry and last use; never a secret or a digest. In a service handler or an agent's handler |
| `revoke(identity, id)` | `Effect[Bool]` | `false` when the key is not that identity's, or is already gone, and then nothing changes. In a service handler or an agent's handler |
| `revokeAll(identity)` | `Effect[Int]` | The number of keys revoked. One commit empties the identity's keys, then the identity takes a new key store, so every old key is refused. In a service handler or an agent's handler |
| `sweep(identity)` | `Effect[ApiKeySweep]` | Needs `given Clock`. Removes the identity's expired keys and keys under neither pepper, and answers `{ expired, retired, previous }`: the counts removed, and how many remain under `previous` ([rotating the pepper](#rotating-the-pepper)). Run it only once a rotation deploy has fully rolled out. Only in a service handler, where the pepper is (`bynk.actor.api_key_mint_outside_handler`) |

`list`, `revoke` and `revokeAll` need no pepper, only calls to the generated key store, so an
agent's handler can call them too (an account-closure workflow can call `revokeAll`). In an agent's
handler, `list` reads each key's `pepper` against the peppers the store last saw (at its last mint,
sweep or admitted key), and says when in `pepperAsOf`, so during a rotation it can lag until that
identity's next request; call `list` through a service when the current answer matters. A provider or
a function cannot (`bynk.actor.api_key_member_in_provider`). Revoking deletes the key's record, so
the seam then refuses it exactly as it refuses a key that was never minted.

- **`ApiKeySecret`** is `{ id: ApiKeyId, key: ApiKeyValue, label: ApiKeyLabel, created: Instant,
  expires: Option[Instant] }`. `expires` is `None` when the actor has no `ttl`.
- **`ApiKeyValue`** is the key itself, a third secret kind beside `Secret` and `Authorization`: it has
  no string form, is not `Eq`, a `Key` or `Codable`, and cannot be stored, sent or interpolated
  (`bynk.types.secret_at_boundary`). Anywhere it would be printed it renders as `<secret>`. Its one
  way out is an HTTP handler returning the `ApiKeySecret` that `mint` answered,
  `Effect[HttpResult[ApiKeySecret]]`, which sends the key itself, once. A record, event or store
  field that holds an `ApiKeySecret`, and every other handler parameter or result, is refused.
- **`ApiKeyId`** is public and string-constructible, so it can be a path parameter.
- **`ApiKeyLabel`** is 1 to 64 characters, none of them a control character.
- **`ApiKeyInfo`** is `{ id: ApiKeyId, label: ApiKeyLabel, created: Instant, expires:
  Option[Instant], lastUsed: Option[Instant], pepper: ApiKeyPepper, pepperAsOf: Instant }`.
  `expires` is `None` without a `ttl`; `lastUsed` is `None` for a key never admitted. `pepperAsOf` is
  when `pepper` was true: now in a service handler, and in an agent's handler when the store last saw
  the live peppers.
- **`ApiKeyPepper`** is `Current`, `Previous` or `Retired`: which pepper a key is hashed under
  ([rotating the pepper](#rotating-the-pepper)).
- **`ApiKeySweep`** is `{ expired: Int, retired: Int, previous: Int }`: the expired and `Retired`
  keys a `sweep` removed, and the keys still under `previous`.

A key is a bearer credential: anyone holding it is the client. Nothing stops a handler from writing
the minted key somewhere unsafe before it returns it; the types make that hard, not impossible.

`bynk openapi` documents a route an `ApiKey` actor guards by the form its key takes: an `http` `bearer`
scheme whose `bearerFormat` names the prefix (`acme_…`) for the default `Authorization: Bearer <key>`, or an
`apiKey` scheme `in: header` named after the actor's `header`. A single actor and a sum member describe the
key alike, and the route lists the seam's one refusal, `401`. The generated client sends the key where the
seam reads it: pass it as `apiKeys: { <Actor>: key }` ([the client](/reference/http-client/#calling-it)).

## Envelope

A webhook's sender says what a delivery is in its headers: the kind of event, an id to recognise a
repeat by. An `envelope` clause on a `Signature` actor names such a header and gives it a type. The
clause is experimental: list `"bynk.actor.envelope"` in `[unstable] allow`.

```bynk,allow=bynk.actor.envelope
context hooks

consumes bynk { Idempotency, Claim }

type DeliveryId = String where NonEmpty && MaxLength(200)

type Push = {
	@name("ref") branch: String,
}

type PullRequest = {
	action: String,
	number: Int,
}

actor GitHub {
	auth = Signature(secret = "GITHUB_SECRET", header = "X-Hub-Signature-256")
	envelope event: String = Header("X-GitHub-Event")
	envelope delivery: DeliveryId = Header("X-GitHub-Delivery")
}

actor PushEvent = GitHub where event == "push"

actor PullEvent = GitHub where event == "pull_request"

service api from http {
	on POST("/github") (body: Push)
		-> Effect[HttpResult[String]]
		by d: PushEvent
		given Idempotency
	{
		let Claim.Claimed <- Idempotency.claim(d.delivery, 7.days) else { Ok("duplicate") }
		Ok("pushed to \(body.branch)")
	}

	on POST("/github") (body: PullRequest) -> Effect[HttpResult[String]] by PullEvent {
		Ok("\(body.action) #\(body.number)")
	}

	on POST("/github") () -> Effect[HttpResult[String]] by d: GitHub {
		Ok("ignored \(d.event)")
	}
}
```

- **`envelope <name>: <Type> = Header("<Header-Name>")`**, one per header, after `auth`. `Header` is the only
  source (`bynk.actor.envelope_source_unsupported`). Entries of an actor body are separated by commas or
  new lines, and `bynk fmt` writes an actor that has an envelope one entry to a line.
- **The binder reads the fields.** With `by d: GitHub`, `d.event` is a `String` and `d.delivery` a
  `DeliveryId`. The clauses declare a record named after the actor, `GitHubEnvelope` here, which a test
  constructs ([acting with an envelope](/reference/testing/#acting-with-an-envelope)).
- **The types are those of [typed headers](/reference/http/#typed-headers)**, read the same way. `Option[T]` makes
  a header optional. A required header that is missing, or text its type refuses, is a `400` that names the
  header.
- **The signature comes first.** The Worker verifies the signature (`401`), then reads the envelope (`400`),
  then the body (`400`). Nothing the project declares, a `Matches` included, runs on a request that is
  not signed. The headers are required whether or not the handler has a binder.
- **A handler may leave out `body`.** The signature is checked over the bytes as received, so a handler that
  needs only the headers takes no body, and the Worker never parses it.
- Two fields may not share a name or a header, none may read the signature's own headers, and `identity` and
  `claims` are reserved (`bynk.actor.envelope_name_reserved`). Only a `Signature` actor takes an envelope
  (`bynk.actor.envelope_scheme_unsupported`), and an actor that has one is not a member of a sum
  (`bynk.actor.envelope_in_sum`).

:::caution
The signature covers the body, not the headers. Someone who holds one signed delivery can send it again with
different headers. An envelope field is therefore good for choosing a handler and recognising an honest
repeat. It says nothing about who sent the request.
:::

### Several handlers on one route {#handlers-by-envelope}

`actor PushEvent = GitHub where event == "push"` is a **discriminator**: a refinement whose predicate reads
envelope fields. Handlers of one method and path may each be `by` a different discriminator of one actor,
each with its own `body` type, as in the example above. The Worker verifies the signature once, reads the
envelope, runs the handler whose predicate holds, and parses the body only as that handler declares it.

- **The last handler is `by` the actor itself** and takes every other delivery
  (`bynk.http.discriminated_route_no_catch_all`). This holds for a route with a single discriminated handler
  too. An event you do not handle is never refused for you, because senders retry an error and
  then switch the webhook off: that handler chooses the answer.
- **No request may match two handlers** (`bynk.http.discriminator_overlap_unproven`). The compiler accepts one
  shape: the predicates compare one field, with `==`, with strings that differ. `||` between such
  equalities counts, and so does one joined to other tests by `&&`. For an `Option` field, write
  `event == Some("push")` or `event == None`.
- **A discriminator selects and never admits.** A predicate reads the envelope, or `identity` and `claims`, and not
  both (`bynk.actor.predicate_mixes_admission_and_envelope`).
- **`@rateLimit` goes on the last handler** and counts every request to the route, since it is asked before the
  request is read (`bynk.http.discriminated_arm_rate_limit`).
- **The body limit** is the largest of the handlers' limits, because the signature covers the whole body.
- [`bynk openapi`](/reference/tooling/bynk-openapi/) and the generated clients leave such a route out, with a
  warning: an operation cannot describe a body that depends on a header.

## Reading claims

The binder of an `Oidc` actor, of a `Bearer` actor, and of a refinement of a
`Bearer` actor carries the verified token's claims beside its identity, as a
`TokenClaims`:

```bynk,fragment
on POST("/release") () -> Effect[HttpResult[String]] by w: Workload {
  let repository = w.claims.get("repository")     // Option[String]
  let protected = w.claims.has("environment")     // Bool
  Ok(repository.getOrElse("-"))
}
```

A `Bearer` binder reads them the same way, so a handler behind an ordinary HS256 JWT can read a
tenant, a scope or a plan:

```bynk,fragment
on GET("/reports") () -> Effect[HttpResult[String]] by u: User {
  let tenant = u.claims.get("tenant").getOrElse("default")
  Ok(tenant)
}
```

A refinement's binder (`by a: Admin`, where `actor Admin = User where claims.get("role") == Some("admin")`) carries its
base's claims, the same token's. The claims are the token's whether or not a refinement's predicate
reads them. A route with no binder (`by User`) verifies the token and reads nothing.

| Method | Returns | Reads |
|---|---|---|
| `get(name)` | `Option[String]` | the claim when it is a JSON string; `None` for any other type, or none at all |
| `getBool(name)` | `Option[Bool]` | the claim when it is a JSON boolean; `None` for any other type, or none at all |
| `getList(name)` | `Option[List[String]]` | the claim when it is a JSON array of strings, `Some([])` for an empty array; `None` for any other shape (an array holding a non-string included), or none at all |
| `has(name)` | `Bool` | whether the claim is present, of any type |

Every claim comes from a token whose signature, `iss`, `aud` and `exp` the seam
verified; a token that fails is `401` before the handler runs. The claims are
read where the token arrives and never kept: a `TokenClaims` can't be a field, or
cross a call, a message or an agent (`bynk.types.claims_at_boundary`). Read the
claim you need and keep that `String`. Only the binder of an `Oidc` or a `Bearer`
actor has `.claims` (not another scheme's, and not a sum's: the binder of `by who: A | B` is the
resolved arm, which reads claims as below).

### In an actor sum

The binder of an actor sum is the resolved arm, so it has no `.claims`. A `Bearer` or an `Oidc` arm of an
`http` handler's sum binds the verified claims with a **second pattern binder**, beside its identity:

```bynk,fragment
on GET("/who") () -> Effect[HttpResult[String]] by who: User | Visitor {
	match who {
		User(u, c) => Ok("\(u) \(c.get("tenant").getOrElse("default"))")   // c: TokenClaims
		Visitor => Ok("anonymous")
	}
}
```

The one-name form, `User(u)`, is unchanged, and an arm that binds no claims reads none. The claims are the
verified token's, as for a lone `Bearer` or `Oidc` binder: an arm resolves only after its token's signature
and checks pass, and a `Visitor` or any other arm has none. Only a `Bearer` or `Oidc` arm of an `http` sum has
the second binder: a second binder on any other arm (`Signature`, `SignedCookie` or an open one), on a sum of
another protocol, or a third on a `Bearer` or `Oidc` arm, is `bynk.types.pattern_arity`. A test supplies the
claims as the principal's second argument, as for a lone actor: `by User("ada", TokenClaims.of([…]))`.

A claim says what the token asserts, not whose data the handler may touch: an object-level check
(*is this report this tenant's?*) stays in the handler. See [Who, not whose](#who-not-whose).

## Issuer and audience for a `Bearer` token

A `Bearer` token is an HS256 signature over its claims, so any token signed with the actor's secret is
accepted, whatever it was minted for. Where several kinds of token share one secret (a web app's token and an
internal one, say), bind each to its purpose with the `iss` and `aud` claims:

```bynk,ignore
actor Learner  { auth = Bearer(secret = "AUTH_SECRET", issuer = "agilearn-web", audience = "agilearn-api"), identity = LearnerId }
actor Internal { auth = Bearer(secret = "AUTH_SECRET", audience = "agilearn-internal"), identity = LearnerId }
```

- **`issuer`**: the token's `iss` must be present and equal it.
- **`audience`**: the token's `aud` must be present and equal it, or, when `aud` is an array of strings, contain it.
  An `aud` of any other shape is refused.
- Either missing from a token, or different, is `401`, checked after the signature and the expiry, so a forged token
  says nothing about them. An actor that declares **neither** checks neither, as before: a token carrying an `iss`
  or `aud` it does not name is still accepted.
- **`trustFrom = "<ENV>"`** names an environment variable whose JSON `{ "issuer"?, "audience"? }`, when set,
  replaces the declared values, exactly as for [`Oidc`](#trust-roots-from-the-environment) (unset leaves the
  declaration, set but malformed refuses every request). It must name a variable other than the `secret`.
  An actor with `trustFrom` and **no** literal `issuer` or `audience` fails closed when the variable is unset,
  empty or supplies neither: every request is refused, and one log line names the variable, so a forgotten
  production variable is never a silent accept. With a literal on either claim, an unset variable keeps it.
- **Two `Bearer` actors on one secret** must each declare an `audience`, and different ones, and must not share
  a `trustFrom` variable, which could give both the same audience at run time
  (`bynk.actor.bearer_secret_shared`); otherwise a token minted for one is accepted by the other. Declare a
  distinct `audience` on each and mint each actor's tokens with its own, which `bynk token <Actor>` does. A
  refinement of an actor shares its base's secret by design and is exempt.
- The config keys are a closed set: `secret`, `issuer`, `audience` and `trustFrom`, each given once (a repeated
  key is `bynk.actor.bearer_bad_arg`). Any other is
  `bynk.actor.bearer_unknown_key`, because an ignored key is a check you believed you had written, and an empty or
  non-string value is `bynk.actor.bearer_bad_arg`.
- `bynk token <Actor>` mints with the declared `iss` and `aud`, and the `system` tier signs a valid principal's token
  with them. `by WrongIssuer` and `by WrongAudience` drive a route whose actor declares the claim
  ([failure principals](/reference/testing/#failure-principals)).

## Trust roots from the environment

`trustFrom = "<ENV>"` names an environment variable whose JSON, when it is set,
replaces the declared trust roots at run time:

```bynk,ignore
actor Workload {
  auth = Oidc(
    issuer = "https://token.actions.githubusercontent.com",
    audience = "bynk-registry",
    jwks = "https://token.actions.githubusercontent.com/.well-known/jwks",
    trustFrom = "WORKLOAD_OIDC_TRUST"
  ),
  identity = WorkloadId
}
```

```json
{ "issuer": "http://127.0.0.1:8123", "jwks": "http://127.0.0.1:8123/jwks", "audience": "bynk-registry" }
```

`issuer` and `jwks` are required, `audience` optional. Unset, the declaration
applies, so production behaviour is exactly what the actor says; set but
malformed, every request is refused (`401`) and the fault log says why — it never
falls back to the declaration. It is how a staging deployment trusts a staging issuer, and how a `system`
suite's `env` moves the trust roots the test driver mints for (the driver is the
issuer; see [testing an `Oidc` route](/reference/testing/#oidc-issuer)). Like a `secret`, the
variable is the operator's configuration. `trustFrom` must be a string
(`bynk.actor.oidc_trust_from_not_string`) naming a variable no actor uses as its
`secret` (`bynk.actor.oidc_trust_from_is_secret`).

## The `401` challenge

Every `401` an HTTP route (or a WebSocket upgrade) answers carries a `WWW-Authenticate`
header, as RFC 9110 §15.5.2 requires. The challenge follows the route's `by` actor and
names the context as its `realm`:

| Actor on the route | Challenge |
|---|---|
| `Bearer`, `Oidc` | `Bearer realm="<context>"`, plus `error="invalid_token"` when the request presented a bearer token (RFC 6750 §3); a request with no token gets the bare challenge, and there is never an `error_description` |
| `Signature` | `Bynk-Signature realm="<context>", header="<the actor's header>"` |
| `SignedCookie` | `Bynk-Cookie realm="<context>"` |
| `ApiKey`, the default header | `Bearer realm="<context>"`, with `error="invalid_token"` as for `Bearer` |
| `ApiKey` with `header` | `Bynk-ApiKey realm="<context>", header="<the actor's header>"` |
| a sum of actors | one challenge per member, in the sum's order |
| `Visitor`, or any other route | `Bynk realm="<context>"` |

`Bynk-Signature`, `Bynk-Cookie` and `Bynk-ApiKey` are not registered schemes: HMAC signatures, cookies and API keys in a custom header
have none, so these satisfy the RFC without implying a protocol a generic client might try
to speak. A handler's own `Unauthorized` carries the route's challenge too, and `on rejected`
keeps it when it renders a `401` body. A service with CORS adds `WWW-Authenticate` to
`Access-Control-Expose-Headers` so a browser client can read it.

## The `by` clause

```bynk,ignore
by <binder>: <Actor>            // capture the identity as <binder>.identity
by <Actor>                      // verify, capture nothing (optional binder)
by <binder>: <A> | <B> | …      // an ordered sum of peer actors, first-wins
```

- **HTTP, WebSocket and `call` require a `by` clause**, because the caller is a
  party and more than one actor is sensible. A public HTTP route writes
  `by v: Visitor` (`bynk.actor.missing_by_on_http`). An `on call` handler writes
  at least `by Caller`, the explicit "any consuming context"
  (`bynk.actor.missing_by_on_call`); `bynk check --fix=bynk.actor.missing_by_on_call`
  inserts it, and a service-header `by` covers every handler without its own.
  An `on message` handler writes at least `by Producer`, the explicit "anyone on the
  account" (`bynk.actor.missing_by_on_queue`); `bynk check --fix=bynk.actor.missing_by_on_queue`
  inserts it. A `Foreign` actor on an `on message` handler admits only messages signed under its
  secret, in [the signed-message format](/reference/wire-format/#signed-queue-messages):
  an unsigned or wrongly signed message is acknowledged, reported and never handled, and a
  replayed one likewise. A refinement of `Producer` (`actor Shop = Producer where
  IsContext(shop)`) admits only messages a Bynk producer in one of those contexts signed, and a
  `Queue` instance in such a context signs what it sends with nothing written. Hover on a
  `Producer` refinement, or on its name in a `by` clause, lists the contexts it admits and says
  it requires signatures. A `Foreign` actor or a
  refinement beside an unsigned one, or alone with a binder, is `bynk.actor.queue_actor_not_enforced`.
  Foreign actors and refinements may share a sum, `by who: Legacy | Shop`; a refinement's member carries
  the sending context's name. An email `on message` handler writes at least `by Sender`, the explicit
  "any mail" (`bynk.actor.missing_by_on_email`); `bynk check --fix=bynk.actor.missing_by_on_email`
  inserts it. The platform-only protocol defaults: cron → `Scheduler`. An agent's
  `on call` operations are reached only from inside
  their own context, so they name no caller.
- **Multi-actor sums** resolve first-wins; the body `match`es the resolved actor.
  Peers are distinguished by scheme (no duplicates), a `None` catch-all is last,
  refinements are not members, and total failure is `401`. `SignedCookie` and `Oidc` actors may be
  members ([a cookie or a token on one route](#a-cookie-or-a-token-on-one-route)), and so may
  `ApiKey` actors, several of them when their prefixes differ ([API keys in an actor
  sum](#api-keys-in-an-actor-sum)). On `call`, a
  sum admits a Bynk context (`Caller`, or one refinement over it) and declared
  foreign callers, each told apart by name: `by who: Caller | Legacy | Ledger`.
  A sum has at most one `Internal` member (`bynk.actor.duplicate_sum_scheme`).
  Several `Foreign` peers may share a sum; each has its own secret.
- **Refinement actors** (`<Admin> = <User> where <pred>`) add an authorisation
  invariant over a `Bearer` base: scheme failure is `401`, predicate failure is
  `403`. The predicate is an ordinary pure `Bool` expression over `identity` (the base
  actor's identity) and `claims` (a `TokenClaims`): comparisons, `&&`/`||`/`!`, `is`
  patterns and built-in methods, for instance `claims.get("role") == Some("admin")` or
  `claims.getList("groups") is Some(gs) && gs.contains("staff")`. It cannot perform an
  effect or call a function of your own (`bynk.actor.impure_predicate`) and must be a
  `Bool` (`bynk.actor.not_bool`). Evaluation fails closed: a predicate that throws is
  `403`, never an admission. The seam runs in a fixed order — verify (`401`), project the
  identity (`401`), evaluate the predicate (`403`) — and projects the identity only when the
  handler has a binder or the predicate reads `identity`; so a token that fails both the
  predicate and the identity's own refinement is `401` (the identity's own refinement is
  checked before the predicate). The closed `hasClaim("n")` and `claimEquals("n","v")` forms are **retired**: a call to
  either, in any form (bare, qualified or as a method, with a literal argument or not, anywhere in the
  predicate), is the error `bynk.actor.claim_predicate_retired`, so nothing is built from it.
  `claimEquals("n","v")` is exactly `claims.get("n") == Some("v")`, and the fix writes that, each
  rewritten operand in brackets, for a predicate made only of `claimEquals`, `&&`, `||` and `!`.
  `hasClaim("n")` was JavaScript truthiness over any JSON value (`true`, a non-empty string, a
  non-zero number, and every array and object, `[]` included), so **no single rewrite means the same
  and none is applied for you, in any predicate that contains one**: write the test for the claim's
  actual type (`claims.getBool("n") == Some(true)`, `claims.getList("n") is Some(_)`,
  `claims.has("n")` for presence alone), and check the tokens your identity provider issues first.
  A refinement of an `Oidc` actor takes the same predicate over the token's `identity` and `claims`. An `Admin` is usable wherever its base is.
  A refinement of a `Signature` actor with an envelope [chooses a handler](#handlers-by-envelope) instead.
  `Caller` is a refinement base too, with its own predicate (next bullet).
- **Refinements over `Caller`** (`actor Admin = Caller where IsContext(shop.admin)`)
  name the contexts that may call a service. `IsContext(<context>, …)` takes one
  or more qualified context names, written as names rather than strings; each
  must be a context of the project (`bynk.actor.unknown_context`). The
  predicate is admissible only over `Caller` or `Producer` (claim
  expressions belong to a `Bearer` or `Oidc` actor, and `IsContext` over one of those is
  `bynk.actor.refinement_predicate_unsupported`), and composes with `&&`, `||`
  and `!`, so `!IsContext(shop.legacy)` is a deny-list. The refinement inherits
  `Caller`'s scheme, its identity (`CallerId`) and its admissibility (`on call`
  only). A call from a context it does not admit is
  `bynk.actor.caller_not_admitted` at the call, in a case's `by Admin("…")` too;
  the callee also answers such a call `403` (wire format check 6). See
  [Restrict who may call](/book/guides/actors/cross-context-callers/#restrict-who-may-call).
- **Refinements over `Sender`** (`actor Authenticated = Sender where Dmarc(DmarcPass)`)
  admit only mail whose DMARC verdict is one of those listed, and the Worker
  refuses other mail with the reason `sender not authenticated` before the handler
  runs (a refusal, not a fault, so it is logged by outcome only). `Dmarc(<verdict>, …)`
  takes `DmarcPass`, `DmarcFail` or `DmarcNone`, composes with `&&`, `||` and `!`
  (`!Dmarc(DmarcFail)` admits a pass or no verdict), and is admissible only over
  `Sender`; over another base it is `bynk.actor.refinement_predicate_unsupported`.
  The refinement inherits `Sender`'s scheme and `SenderIdentity`, so `by s: Authenticated`
  binds the same record. `Sender` and its refinements share the `Internal` scheme, so at
  most one of them appears in a sum. Hover on the refinement, or on its name in a `by`
  clause, lists the verdicts it admits and says the Worker refuses the rest before the
  handler runs; a unit that declares its own actor named `Sender` shadows the prelude one,
  and then hover says nothing of the kind.
- **`Caller`** (on `on call`) yields the calling context's qualified name as
  `CallerId`. It admits Bynk contexts only: a foreign caller is admitted by its
  own actor, never by `Caller`, so a handler that names only `Caller` refuses
  one (`403`).

## Prelude actors

| Name | Scheme | Identity | For |
|---|---|---|---|
| `Visitor` | `None` | `()` | anonymous HTTP routes |
| `Caller` | `Internal` | `CallerId` | the calling context (`on call`) |
| `Scheduler` | `Internal` | `()` | cron |
| `Producer` | `Internal` | `()` | queue |
| `Sender` | `Internal` | `SenderIdentity` (minted by the Worker; `()` in a suite today) | [inbound email](/reference/inbound-email/#the-sender) |

## Diagnostics

All `bynk.actor.*` codes are in the [diagnostic index](/reference/diagnostics/) — among
them `missing_by_on_http`, `scheme_not_admissible`, `signature_requires_body`,
`sum_requires_binder`, `duplicate_sum_scheme`, `unreachable_sum_arm`,
`caller_not_admitted`, `unknown_context`,
`refinement_base_unsupported`, `refinement_predicate_unsupported`,
`oidc_missing_issuer`, `oidc_missing_audience`, `oidc_missing_jwks`,
`oidc_identity_not_string_constructible`,
`foreign_missing_secret`, `foreign_reserved_secret`,
`foreign_name_is_context_name`, `foreign_identity_unsupported`,
`foreign_secret_not_string`, `foreign_duplicate_secret`, the `signed_cookie_*` family
(among them `signed_cookie_issue_on_safe_method`, a warning), the `api_key_*` family (among
them `api_key_unlimited`, a warning), and the `envelope_*` family. The rules for several handlers on one
route are `bynk.http.discriminat*` codes.

## Who, not whose

An actor answers **who** is at the boundary — it authenticates a party and seals
its identity. It deliberately does **not** answer **whose** a given object is:
object-level authorisation (may *this* user read *this* record?) is domain logic
in the handler body, by design. A `where`-clause invariant narrows *who* (a claim
the party carries), never *whose*.

The normative rules are [Specification §5.7a](/reference/spec/static-semantics/); the
emitted verification is [§7.3.4a](/reference/spec/emission/).
