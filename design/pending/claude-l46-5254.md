---
level: patch
changelog: A suite on an adapter can now observe a capability call (`expect Secrets.get called once`, `expect Fetch.send called once with req.url == "…"`, `Greeter.hello called once`) instead of failing with a TypeScript TS2304 error ("Cannot find name '__obs'"), as a suite on a context can
---
