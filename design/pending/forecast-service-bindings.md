---
level: patch
surface: tooling
changelog: `bynk forecast` can leave out the request charge for routes that another Worker calls through a service binding, which Cloudflare doesn't bill as requests: set `service_binding = true` in `[defaults]` or on a route
---
