# §785. cargo-deny in CI (2026-12-01)

PR 325.

The roadmap's cargo-deny item: advisories and bans beside the
licenses cargo-about accepts. `deny.toml` gives the check the tree
`about.toml` describes, every triple a release builds, so a crate
only one platform uses is checked on the one Linux runner too.
`nikon-he` is off in every published build, so the default features
are the ones checked.

## What it runs

`cargo deny --locked check advisories bans --warn unmaintained`, a
job of its own beside `audit`, weekly with it so an advisory filed
against an unchanged lock is still seen.

- **Advisories.** The same RustSec database cargo-audit reads, with
  the same policy §272 set: a vulnerability fails, an "unmaintained"
  notice prints and passes, since there is no release to move to.
  cargo-deny has no `warn` level for its `unmaintained` setting, so
  the command line carries `--warn unmaintained`; the file's
  `unmaintained = "all"` keeps every such notice in the log, not
  only the workspace's direct dependencies. Six print today: chrono,
  pin-utils, ttf-parser, zvariant, zvariant_derive and zbus_names.
- **Bans.** No `openssl`, `openssl-sys` or `native-tls`: ureq is on
  rustls, and the builds carry no system TLS library. Multiple
  versions warn rather than fail: Slint's tree has several, and a
  deny would need a skip list that moves with every Slint release.
  Wildcards are allowed because the workspace's crates depend on
  their siblings by path with no version, which reads as one. They
  are an application's crates, not published ones, so
  `allow-wildcard-paths` cannot exempt them.

## Why cargo-audit stays

cargo-audit reads `Cargo.lock` itself; cargo-deny reads the graph
`cargo metadata` resolves. bincode 2.0.1 is in the lock only through
typed-index-collections' weak `bincode?` features by way of Slint's
compiler, and is never compiled, so cargo-deny does not see it. The
audit job keeps reporting it, as §272 describes.
