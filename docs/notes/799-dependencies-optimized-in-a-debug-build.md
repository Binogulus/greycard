# §799. Dependencies optimized in a debug build (2026-12-03)

Issue 359.

A CI run took 63 to 85 minutes a leg, and almost none of it was the
build. On run 47042294239 the Linux leg restored its cache in full and
built the tests in 3.5 minutes; `cargo test` then ran for 58 minutes in
the dev profile. Most of that is code the workspace does not own:
image decoding and encoding, Slint and femtovg drawing the UI tests'
frames, rawler, wgpu's CPU side.

## The setting

`[profile.dev.package."*"] opt-level = 2` in the workspace
`Cargo.toml`. `"*"` means every package that is not a workspace member,
so the crates we edit keep the dev profile's opt-level 0. They compile
as fast as before and a debugger shows their locals. Debug assertions
and overflow checks are unchanged everywhere. The per-package
overrides already there (greycard-match, lzma-rust2, sha2 at 3) are
more specific and still win.

2 rather than 3: most of the gain at less compile time. greycard-match
was set to 3 when it alone was optimized, and stays so.

## What it measured

One Mac (M3 Max, 14 cores), master 18cc2dde, the CI job's environment
(`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`), each profile from
clean in its own target directory, `cargo test --no-fail-fast`:

| | before | after |
|---|---|---|
| test build from clean | 189 s | 218 s |
| target directory | 8.9 GB | 6.2 GB |
| `cargo test`, wall | 1024 s | 800 s |
| summed test time, 73 binaries | 995 s | 779 s |
| greycard-ui | 221 s | 76 s |
| greycard-edit | 140 s | 119 s |
| greycard-engine | 228 s | 205 s |
| greycard-core | 113 s | 108 s |

One run each, and the spread between runs is wide: greycard-engine
took 326 s on the same before-profile in an earlier run. greycard-ui's
drop is far outside that spread. The full table is on issue 359.

The runner has 4 cores to this machine's 14, so CI's own numbers on
the branch are the measure that counts; the ratio is what this one
says.

## What it leaves

The crates that still take the time are the workspace's own:
greycard-engine, greycard-core and greycard-edit barely moved, because
their loops are ours and still unoptimized. A test profile for CI that
raises the workspace to opt-level 1 is the next thing to measure,
then cargo-nextest; issue 359 lists the rest.
