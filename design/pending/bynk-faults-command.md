---
level: patch
surface: tooling, experimental
changelog: `bynk faults` lists the faults of a project's deployed Workers, each at its `.bynk` line, from its copy of Bynk Faults; `[faults] url` in `bynk.toml` says where that is (experimental)
---

## ADR: faults-command-reads-bynk-faults
title: `bynk faults` reads a project's own copy of Bynk Faults
summary: Where the command gets faults from, where its address and key are kept, and why it only reads

**Context.** Bynk Faults collects the faults of a project's Workers and has a read-only
API with a key of its own. To see a fault, a developer had to leave the editor and the
terminal for its web page.

**Decision.** `bynk faults` is a client of that API, and is experimental.

- The address is `[faults] url` in `bynk.toml`, because it belongs to the project and
  other tools can read it there. It is only a scheme and a host, checked with the rest
  of the manifest. `--url` reads another copy.
- The key comes only from `BYNK_FAULTS_KEY`. It is sent to that address and never
  through a redirect.
- It only reads. Marking a fault as fixed stays on its page, behind the sign-in, so a
  key kept in a shell or an editor can't hide a fault.
- A fault's message is shown only with `--message`, because it can hold users' data.
  Control characters are taken out of everything it prints as text.
- An empty list says which Workers were heard from and whether Bynk Faults itself had
  trouble.

**Consequences.** The command depends on `/api/v1` of a separate project, whose fields may
be added to but not renamed. `bynk.toml` can name one copy, so a second environment's
needs `--url`. A copy behind Cloudflare Access can't be read yet. `bynk mcp` and the
editor can build on the same setting.
