---
title: Issue API keys to your customers
---
**Goal:** let your customers create API keys, call your API with them, and revoke them, with no key
generation, hashing or comparison written by hand.

An `ApiKey` actor is the scheme for that. The compiler generates the key format, the store that holds each
customer's keys, the constant-time check, and the members that mint, list and revoke. Your handlers only
decide *who may ask for a key* and *what a key is allowed to do*. The scheme is experimental, so list its
names in `[unstable] allow` in `bynk.toml`:

```toml
[unstable]
allow = ["bynk.actor.ApiKey", "bynk.cloudflare.RateLimit"]
```

## The whole service

Two actors take part. A customer signs in to your console with a token (`Account`, here a `Bearer` actor,
but a signed cookie works the same) and asks for keys. The keys they get authenticate calls to your API
(`Client`). Both name the same identity type, so a key acts for the customer who minted it.

```bynk,allow=bynk.actor.ApiKey+bynk.cloudflare.RateLimit
context acme.billing

consumes bynk { Clock, ApiKeyId, ApiKeyInfo, ApiKeyLabel, ApiKeySecret }
consumes bynk.cloudflare { RateLimit }

type AccountId = String where NonEmpty && MaxLength(64)

type NewKey = {
	label: ApiKeyLabel,
}

// The customer's login to the console.
actor Account { auth = Bearer(secret = "CONSOLE_JWT_SECRET"), identity = AccountId }

// The key a customer's code presents to the API. `secret` names the pepper's variable, not a key.
actor Client {
	auth = ApiKey(
		secret = "CLIENT_KEY_PEPPER",
		previous = "CLIENT_KEY_PEPPER_PREV",
		prefix = "acme",
		ttl = 90.days
	),
	identity = AccountId
}

// Asked before the key is even checked, so a flood of made-up keys costs one counter, not a key-store request.
capability PerIp = RateLimit @limit(300) @period(60.seconds)

service console from http {
	limits {
		maxBody: 4_096,
	}

	@rateLimit(PerIp, key: clientIp)
	on POST("/keys") (body: NewKey) -> Effect[HttpResult[ApiKeySecret]] by a: Account given Clock {
		let r <- Client.mint(a.identity, body.label)
		match r {
			Ok(key) => Created(key),
			Err(_) => Conflict("this account already has 100 keys"),
		}
	}

	@rateLimit(PerIp, key: clientIp)
	on GET("/keys") () -> Effect[HttpResult[List[ApiKeyInfo]]] by a: Account given Clock {
		let keys <- Client.list(a.identity)
		Ok(keys)
	}

	@rateLimit(PerIp, key: clientIp)
	on DELETE("/keys/:id") (id: ApiKeyId) -> Effect[HttpResult[()]] by a: Account {
		let gone <- Client.revoke(a.identity, id)
		if gone { NoContent } else { NotFound }
	}
}

service api from http {
	// The key is verified before the body runs; c.identity is the account that minted it.
	@rateLimit(PerIp, key: clientIp)
	on GET("/usage") () -> Effect[HttpResult[String]] by c: Client {
		Ok(c.identity)
	}
}
```

Things to notice:

- **The rate limit is part of the setup, not an extra.** Anyone can make a well-formed key (its checksum is
  public), and every one costs the key store a request. `@rateLimit(PerIp, key: clientIp)` is asked before
  authentication. A route guarded by an `ApiKey` actor without one is the warning
  `bynk.actor.api_key_unlimited`; leave it only if your edge already limits requests.
- **`mint` is in a service handler, and `revoke` and `list` wherever an agent can be called.** `mint`
  needs the pepper, which reaches only a service handler.
- **`Account` and `Client` are different actors.** A key never opens the console, and a console login never
  calls the API: each route names exactly who it admits.
- **The handler never sees the key.** The `Authorization` header is consumed by the seam, so it is not in
  the handler's `RequestHeaders`, and a typed `headers` field cannot read it.

## A key is shown once

`mint` answers an `ApiKeySecret`: the key's public `id`, its `label`, when it was created and when it
expires, and the key itself. **The key is shown once, in that response, and never again.** Only a hash of
it is stored, so nothing can show it later: not `list`, not you, not a support request. Tell your customers
to copy it when it appears. A customer who loses a key mints another and revokes the old one by its `id`,
which is public and safe to log.

```
acme_3kTq9…_Zp0x…Hc81Qa
```

A key starts with your `prefix`, so a leaked one is recognisable, and ends with a checksum, so a secret
scanner can confirm a match without asking your service. A key is a bearer credential: whoever holds it is
the customer until it is revoked or expires. `ttl = 90.days` makes every key expire; without `ttl` a key
never does, and you should review `list`'s `lastUsed` times to retire the stale ones instead.

The `ApiKeyValue` type that holds the key cannot be stored, logged or interpolated. The only way out is a
handler returning the `ApiKeySecret` that `mint` answered, as `POST /keys` does.

## What a customer's code does

A customer sends the key as `Authorization: Bearer <key>`, which is what every HTTP client, proxy and log
scrubber already treats as a credential:

```
curl -H "Authorization: Bearer $ACME_KEY" https://api.example.com/usage
```

If you must match an existing contract, name a header instead: `header = "x-api-key"`. The key is then sent
raw in that header. `bynk openapi` documents whichever form you chose, and
the [generated client](/reference/http-client/#calling-it) takes the key as an option and sends it in the right header:

```ts
const api = createClient({
  baseUrl: "https://api.example.com",
  apiKeys: { Client: process.env.ACME_KEY! },
});
```

The client refuses to send a key over plain `http://` to anywhere but this machine, and a refusal never
prints the key. **An API key belongs on a server**, never in a browser bundle: anything in a bundle is
public.

## Revoke a key

`DELETE /keys/:id` revokes one key, and the next request that presents it is refused with `401`. `revoke`
takes the account as well as the key's `id`, so one customer can never revoke another's key: it answers
`false` and changes nothing. To end every key an account has, for example when you close it or suspect a
leak, call `Client.revokeAll(identity)`, which answers how many it ended and also gives the account a
fresh key store, so an id that leaked reaches nothing live.

## Rotate the pepper

The pepper is the secret the stored hashes are made with, held in the environment variable `secret`
names (`CLIENT_KEY_PEPPER`). Rotate it if you suspect it leaked, or on a schedule. Do not drop it without
rotating: every key would stop working.

1. **Supply your own pepper from the first deploy.** `bynk deploy` mints one when none is set, but cannot
   rotate a pepper it minted, because nobody holds its value. Supply a value of at least 32 bytes, as
   unpadded base64url, and keep a record of it.
2. **Deploy with both.** Set the new value as `CLIENT_KEY_PEPPER` and move the old one to
   `CLIENT_KEY_PEPPER_PREV`, the variable `previous` names. Keys made under either verify, and a key made
   under the old one is re-hashed under the new one the next time it is used.
3. **Sweep, then drop.** Once the deploy has rolled out, `Client.sweep(identity)` reports how many of an
   account's keys remain under the old pepper. Sum it over your accounts. When the count is low enough to
   accept, remove `CLIENT_KEY_PEPPER_PREV` and deploy. **Every key not used since the rotation began stops
   working**, with the same `401` as a revoked one.

See [the reference](/reference/actors/#rotating-the-pepper) for the sweep and the deployed pepper.

## What it does and does not protect against

- **Does:** a copy of your key store is useless without the pepper; a key's check takes the same work
  whether or not it exists, so it reveals nothing about which keys do; a revoked key is refused on the
  next request; and a key shows up in no log, trace or error.
- **Does not:** protect a key its owner leaks. Anyone holding a key is its customer until you revoke it.
- **Costs:** one key-store request on every authenticated call, and one account's calls are served one at a
  time by its store. Give each client process its own key rather than sharing one at a high rate.

**See also:** [Reference — API keys](/reference/actors/#api-keys),
[Serve several kinds of caller from one route](/book/guides/actors/multiple-callers/) (an `ApiKey` actor can
be a member of a sum), and [the HTTP reference](/reference/http/).
