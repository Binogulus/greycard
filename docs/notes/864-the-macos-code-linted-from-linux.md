# §864. The macOS code linted from Linux

Issue 359, after §843.

An account's GitHub-hosted runners may run 20 or 40 jobs at once, but
only five on macOS, on every plan short of Enterprise. Each CI run
holds one Mac for about an hour, so five runs in flight fill them, and
over thirty days to 2026-12-10 one Mac leg in six waited more than five
minutes to start, the longest over two hours. Linux and Windows rarely
waited. Anything taken off the Mac leg frees a Mac sooner.

clippy was the Mac leg's longest step that only the Mac seemed able to
run: a median 11.3 of its 62.9 minutes, against 2.4 on Linux. About 160
blocks in the crates are behind `cfg(target_os = "macos")` or
`target_vendor = "apple"`, most of them in greycard-ui, and no other
leg lints them.

## clippy for the Mac target, on a Linux runner

The job `clippy-macos-from-linux` runs
`cargo-zigbuild clippy --all-targets --target aarch64-apple-darwin` on
Ubuntu, and the Mac leg no longer runs clippy. It still builds and runs
every test, so a change that does not compile on a Mac still fails
there.

Checking does not link, so no macOS linker or system library is needed.
What a check of that target does compile is its build scripts, and four
of them compile C: blake3, ring, lcms2-sys and libsqlite3-sys. None
uses bindgen, cmake or a framework's headers. cargo-zigbuild hands them
zig as the C compiler, with the macOS C headers zig ships. Apple's SDK
is not used: its license allows it only on Apple hardware, which rules
out osxcross.

`cargo zigbuild clippy` does not work: called through cargo as a
`zigbuild` subcommand, it takes `clippy` for an argument to its build
and fails. The binary's own subcommand, `cargo-zigbuild clippy`, is the
one that lints. zig (0.15.2, from PyPI's `ziglang`) and cargo-zigbuild
(0.24.1) are pinned.

## That it lints the macOS code, not only compiles it

A trial run (pull request 541) planted
`#[cfg(target_os = "macos")] pub fn lint_probe(v: &[u8]) -> bool { v.len() == 0 }`
in greycard-ui's library and required the job to fail on it. It failed
on `clippy::len_zero` at that line. objc2, core-foundation and the
other Mac-only dependencies were checked for the target, and so was
every workspace crate.

What it cannot see: a build script or a procedural macro runs on the
host, so a `cfg(target_os)` inside one is read as Linux here. None of
the workspace's build scripts uses one (each reads
`CARGO_CFG_TARGET_OS`, which is the target), and the workspace has no
procedural macro.

## What it saves

The Mac's clippy step was 13.9 minutes in the trial run, and 7.1 on the
same runner once greycard-slint stopped checking its library twice
under `--all-targets` (`bench = false`, pull request 546). Each Mac leg
sheds that.
The Linux job's first run, with nothing cached, took 8.3 minutes; it
runs beside the three legs and finishes well before them.
