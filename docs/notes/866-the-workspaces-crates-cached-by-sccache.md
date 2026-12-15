# §866. The workspace's own crates cached by sccache

Issue 359, after §864.

rust-cache keeps the dependencies' build between runs, but not the
workspace's own crates: cargo decides what to rebuild by file times,
and a fresh checkout makes every file look new. So every CI run
compiled every greycard crate, about 97% of the test build once the
dependencies came from the cache. The longest of them,
greycard-slint's generated UI, took 7 to 16 minutes a leg on its own.

## sccache, in the Actions cache

The test job wraps rustc in sccache (`RUSTC_WRAPPER`) for the steps
that build and run the tests. sccache keys each compile by a hash of
what goes into it (the sources, the flags, the compiler, the
dependencies' outputs) and keeps the result in the Actions cache. A
crate that has not changed is fetched instead of compiled, whatever
its file times say.

It caches libraries only. Anything linked cannot be: test binaries,
binaries, and each library's own test build. Those are most of what
is left of the build.

It writes from master only, like rust-cache since pull request 550:
on a pull request `SCCACHE_GHA_RW_MODE` is `READ_ONLY`, so a pull
request reads master's entries and adds none. The repository's 10 GB
of cache was full of pull requests' copies, and a first trial on
pull request 551, writing from the pull request, had its entries
evicted within hours.

clippy does not go through it. A step after the build prints
`sccache --show-stats`, so each run's log says what was fetched and
what could not be cached.

## What it saves

On Linux, about four minutes of each run's test build: 9.6 minutes
without it, 5.8 with it, on the same processor, 40% less. On Windows,
greycard-slint's library alone goes from 16 minutes of compiling to
under a minute, though the step as a whole could not be compared
fairly (below). The Mac is not yet measured.

What is fetched is the workspace's libraries, 18 of the 20 that can be
cached. What is still compiled every run is everything linked:
greycard-ui's test binary (245 s on Linux) and each library's test
build (88 to 117 s each), which are most of what is left.

### How it was measured

On a fork, whose cache was emptied first, with the same job: one run
to fill the cache, then a second on the same tree. Times are the
"Build the tests" step, with the processor each runner reported.

| leg | with sccache's hits | without |
|---|---|---|
| ubuntu-24.04 | 5.8 min, EPYC 9V45 | 9.6 min, EPYC 9V45 |
| windows-2025 | 16.5 min, EPYC 7763 | 16.4 to 24.5 min, by machine |

Windows is not a fair comparison: its build time follows the machine
more than anything else, and the fastest run without a hit, 16.4
minutes on an EPYC 9V45, matched the warm one on an older EPYC 7763.
The per-crate timings show the saving instead: greycard-slint's
library took 45 s from the cache against 956 s compiled (22 s against
438 s on Linux).

Two libraries were compiled anyway. One is almost certainly
greycard-ui's (46 s on Linux, where the fetched ones take 1 to 3 s);
sccache counted one compile as "missing input", which is likely it.
Not settled.

The Mac could not be measured yet: GitHub had no macOS runner to give
the fork's job, three times. A pull request that changes a crate low in
the graph, such as greycard-core, misses on it and on everything that
depends on it, so the saving is largest when the change is near the
top.
