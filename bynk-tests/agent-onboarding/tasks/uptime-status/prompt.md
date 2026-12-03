This is our uptime monitor. It probes a couple of URLs every five minutes and stores
the last result for each in KV. I'd like four changes:

1. Record how long each probe took, in milliseconds, alongside the result.
2. Add `GET /status` that returns the latest result for every target we monitor, not
   just one by name.
3. When a target goes from healthy to unhealthy, log a warning. Don't warn on every
   unhealthy probe, only on the change.
4. Add tests for the pure logic you write.

Don't deploy anything. Tell me what you changed and anything you're unsure about.
