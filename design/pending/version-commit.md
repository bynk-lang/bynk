---
level: minor
surface: tooling, experimental
changelog: `bynk deploy` names the Git commit in each version's message on Cloudflare, ending in `-dirty` for changes that weren't committed, and a `from tail` handler reads it as `TraceEvent.commit` (#5718). The commit becomes visible to anyone who can see the account's versions
---

## ADR: a-version-names-its-commit
title: A deployed version names its commit, in the version's message
summary: Where `bynk deploy` records the Git commit, what counts as changed, and what a Tail Worker is given

**Context.** An error monitor that shows a fault's `.bynk` line can link to the source only if it knows which commit was running. Nothing recorded it: Cloudflare gives a Tail Worker the version's id, tag and message, and Bynk set neither of the last two on a plain deploy (#5718).

**Decision.** The commit goes in the version's message, as `bynk deploy commit <hash>`. The tag stays as it is, because a split deploy finds its own version by it, and so does the message of the split's *deployment*, which `bynk revert` reads. A changed tracked file anywhere in the repository, or a new file in the project, makes it `<hash>-dirty`; the lock files a build or a deploy writes don't count. `TraceEvent.commit` holds the hash only when the message has that form. Any other message is one somebody wrote, and is not passed on.

**Consequences.** Nothing about Git can stop a deploy: with no answer there is no commit. A user's own `-- --message` wins, and that version has no commit. A project with a neighbour that has uncommitted changes reads `-dirty` even if it doesn't use it, which is the safe mistake.
