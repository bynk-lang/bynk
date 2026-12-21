---
level: patch
changelog: The generated client and OpenAPI document list a status a handler reaches through a helper `fn` that answers an `HttpResult`
---

`bynk client` and `bynk openapi` now follow a call from a handler into a project `fn` that
answers an `HttpResult`, through however many calls, so a status only a helper constructs is a
reply of the route. A route that calls something whose body the generator cannot read (a
method answering an `HttpResult`) is left out of the client with the reason, rather than
listed with a set known to be incomplete.
