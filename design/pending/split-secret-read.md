---
level: patch
surface: tooling
changelog: `bynk deploy --secret NAME` during a gradual deployment now says the secret is part of the problem (`bynk.split.secrets`) when a handler reads it with `Secrets.get`, not only when an actor declares it
---
