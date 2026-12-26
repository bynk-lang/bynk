---
title: Publish a package
---
**Goal:** publish a package to a registry that has accounts, so other projects
can depend on it by version.

A registry's **accounts** let people sign in, claim an organisation and mint
publish tokens, with no one handing out signing keys. That is what the hosted
first-party registry serves beside its publish API.

> **The first-party registry is `https://registry.bynk-lang.dev/`.** An
> organisation no `[registries]` entry lists resolves there, and `bynk login`
> and `bynk org` use it when you name no `--registry`. Every step below also
> works against another registry that has accounts, once your project routes
> to it: name it with `--registry <name>` (its `[registries]` name). A registry
> you run yourself with `bynk registry serve` has a publish API but no
> accounts; for that, see
> [Run a private registry](/book/guides/projects-build-and-deployment/run-a-private-registry/).

For the first-party registry you can also do the account steps in a browser:
[packages.bynk-lang.dev](https://packages.bynk-lang.dev) shows every package on
it, and once you [sign in](https://packages.bynk-lang.dev/-/account) you can
claim a name, add members, mint tokens and register trusted publishers there.

## Before you start

The package needs a `[package]` table with its organisation and package name
and a `version`, and its registry dependencies must be ones the registry can
resolve. A package with a `path` or `git` dependency can't be published:
`bynk publish` refuses it. See
[Share code between projects](/book/guides/projects-build-and-deployment/share-code-between-projects/)
for the package itself.

```toml
[package]
name = "acme/money"
version = "1.0.0"
toolchain = "0.925.0"   # optional: the oldest `bynk` it compiles with
```

`toolchain` is optional. It names a released `bynk` version you have tested the
package against, as a bare version rather than a range. `bynk publish` carries it
into the registry's index, so a consumer on an older `bynk` is given another
version when one fits, or told the minimum it needs. Use a value no lower than the
`bynk` release that introduced the key: an older `bynk` does not know the key, and
refuses the package outright. See
[the minimum toolchain](/reference/tooling/manifest/#the-minimum-toolchain).

The project that publishes routes its organisation to the registry in
`[registries]`:

```toml
[registries.hosted]
index = "https://registry.example.com/"
organisations = ["acme"]
key = "ed25519:…"
```

## Sign in

```bash
bynk login --registry hosted
```

`bynk login` runs GitHub's device flow. It prints a URL and a code; approve
the code in your browser, and only a code you just asked for. The registry
keeps no password. The session token it returns lasts 30 days and is kept in
your credentials file, apart from publish tokens. `bynk logout` ends it.

## Claim your organisation

```bash
bynk org claim acme --registry hosted
```

You become the owner and first member. Which names you may claim is the
registry's policy. On the first-party registry a name comes from GitHub, in
lower case:

- **Your own login.** Signed in as `Ann`, you can claim `ann`.
- **A GitHub organisation you own.** First install the registry's GitHub App on
  it, which lets the registry read the organisation's members and nothing else.
  If the App is missing, the refusal says so. Being a member isn't enough.

A GitHub account holds one name on the registry. Some names are reserved for the
toolchain and platform (`bynk` itself, and names like `bynk-*`). For a reserved
name, or one that matches no GitHub account of yours, ask the registry's
operators: they can claim it for an owner they choose.

To hold a name you aren't publishing under yet, claim it with `--block`. A
blocked organisation serves no packages and refuses every publish, so nobody
else can register a package under that name and have your projects resolve it
by mistake.

Owners add members, who may mint publish tokens. Removing a member ends every
token they minted:

```bash
bynk org member add acme ann --registry hosted
bynk org show acme --registry hosted
```

## Mint a publish token and publish

```bash
bynk org token mint acme --registry hosted --save
bynk publish --dry-run
bynk publish
```

`token mint` makes a token that can publish, yank, or both (the default), for
1 to 365 days (90 by default). `--save` writes it to the organisation's own
slot in your credentials file, where `bynk publish` and `bynk yank` look; with
no `--save` the token is printed once, alone on stdout, so you can pipe it
into a CI secret. A token acts for one organisation.

`bynk publish --dry-run` checks and packs the package, and lists what would go
up. `bynk publish` checks it again, uploads it, and then reads the line the
registry signed back, verifying its signature and that its checksum is the
tree you sent. A package that doesn't check isn't published.

A published version never changes, and a version number is never reused:
publishing the same tree again changes nothing, and a different tree under the
same version is refused.

## If your package uses an experimental feature

You can publish a package that uses an
[experimental feature](/reference/tooling/manifest/#unstable). Every project that depends on it then
has to allow the feature in its own `bynk.toml`, because an upgrade of `bynk` can break your package
in their build. `bynk publish` prints the features your package lists. `bynk add` tells the
people who add it, and so does the package's page on
[packages.bynk-lang.dev](https://packages.bynk-lang.dev).

**Starting to need one is a breaking change.** A project that built yesterday stops building until
its owner opts in, so give that version a new major number. Dropping one breaks nobody. `bynk`
doesn't check this for you.

## The publication rule

A registry can require that everything a package depends on can be resolved
on that same registry, so a dependency can never be redirected to a stranger's
package of the same name. The first-party registry applies such a rule: each
registry dependency must have a valid `org/package` name, in an organisation
that is claimed and not blocked, and the package must have at least one
version in the dependency's range that is not withdrawn. A yanked version
still counts. A refusal is `bynk.registry.publish_refused`, with the
registry's reason, naming the dependency: publish the dependency first, then
the package that needs it. Which dependencies satisfy the rule is the
registry's policy, not the protocol's.

The rule doesn't check for yanks. A project with no lock entry for the
dependency never newly chooses a yanked version, so before you publish, check
that the dependency's range still admits a version that isn't yanked.

## Publish from CI

The first-party registry lets a GitHub Actions job publish with no long-lived
secret in CI. The job's OIDC token is exchanged for a publish token that lasts
15 minutes. Only GitHub Actions is supported.

**Register the publisher.** The organisation's owner, signed in with their
account token, registers the repository and workflow that may publish. The
registry stores the repository by GitHub's numeric id, so renaming,
transferring or recreating a repository doesn't inherit the trust. The
workflow must be a file directly in `.github/workflows/` ending in `.yml` or
`.yaml`, no longer than 200 characters. An optional GitHub environment narrows
the trust further, and an environment-bound publisher wins over an
any-environment one: protect that environment with required reviewers. Do this
on your organisation's page, from
[your account](https://packages.bynk-lang.dev/-/account) on packages.bynk-lang.dev,
which also gives you the workflow file to use. The `bynk` CLI has no command
for it yet.

**In the workflow.** Grant `id-token: write` and `contents: read`, request an
OIDC token with the audience `bynk-registry`, and send it as a bearer token to
the registry's trusted-publishing exchange, naming the organisation. Put the
publish token it returns in `BYNK_REGISTRY_<NAME>_TOKEN` (`<NAME>` is the
registry's `[registries]` name in upper case, with `-` as `_`) and run
`bynk publish`.

An exchange is refused when the repository and workflow aren't registered for
the organisation, or the organisation is blocked (`403`), or the audience is
wrong or the token has expired (`401`). Each OIDC token can be exchanged once,
and a repository is limited to 10 exchanges a minute (`429`).

For a registry without trusted publishing, mint a token with `bynk org token
mint` and store it as a CI secret in the same variable, which overrides any
saved token.

## Yank, and what a takedown does to your users

If a version is broken, **yank** it:

```bash
bynk yank acme/money 1.0.0          # yank it
bynk yank acme/money 1.0.0 --undo   # clear the yank
```

A yanked version is kept for builds whose `bynk.lock` already names it, and is
never newly chosen. Nothing is deleted.

A **takedown** is different, and the registry's operators do it, not you, for
a legal reason or confirmed malware. The version is yanked, its archive is
deleted, and its reason is recorded. A project that needs it then fails as
`bynk.registry.withdrawn`, quoting the reason, and `bynk update <alias>` moves
it to another version. A build whose tree is already in a user's
`$BYNK_HOME` keeps working until that entry is gone. A takedown can't reach
copies a registry doesn't hold: a mirror, a proxy, or a browser cache may
keep serving the archive after it is withdrawn, which is why a client reads
`withdrawn` from the index before it fetches.

## Report a problem

These routes are for the first-party registry. On a registry someone else
operates, report to that operator. For the first-party registry, report
malware, or ask for a takedown, through the route in the
[`SECURITY.md`](https://github.com/bynk-lang/bynk/blob/main/SECURITY.md) of
`bynk-lang/bynk` (it does not yet name the registry as in scope). A name
dispute (someone holds a name you have a claim to) goes to the registry's
operators: open an issue on `bynk-lang/bynk`.

## Related

- [`bynk publish`, `bynk yank`, `bynk login` and `bynk org`](/reference/tooling/bynk-cli/#bynk-publish)
  in the CLI reference.
- [Registry protocol](/reference/tooling/registry-protocol/), for the index,
  signatures and takedowns.
- [Run a private registry](/book/guides/projects-build-and-deployment/run-a-private-registry/)
- [Share code between projects](/book/guides/projects-build-and-deployment/share-code-between-projects/)
