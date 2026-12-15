# §843. The CI's tests under nextest

Issue 359, after §805.

`cargo test` runs the workspace's 67 test binaries one after another.
Inside a binary the tests share the cores, but a binary with a dozen
tests uses a dozen threads at most, and a large one ends on its few
long tests with the other cores idle: greycard-edit's two join-matrix
tests and greycard-core's `stack::bed` tests each run for minutes
after everything beside them has finished. cargo-nextest runs each
test as a process of its own and draws them from every binary at once,
so a core is idle only when nothing is left to start.

## The setting

The CI's test step is `cargo nextest run --locked --profile ci`, with
nextest installed as a prebuilt binary at a pinned version
(`taiki-e/install-action`). `.config/nextest.toml` holds the profile:
every failure reported and not the first alone, a failure's output
repeated at the end, and a test stopped at thirty minutes, which names
a hung test where the job's timeout named nothing.

`cargo test` is unchanged and is still what a contributor without
nextest runs, and what `CLAUDE.md` and the pre-push hook ask for.

nextest runs no doctests. The workspace has none (`cargo test --doc`
finds 0 in each of its 16 libraries), and the CI runs
`cargo test --doc` after nextest so one added later is still run.

## What a process a test might have broken, and did not

Run on one Mac under the CI's environment, 7242 tests: all pass but
`text_pixel_grid::a_label_moves_whole_or_not_at_all`, which fails
there under `cargo test` too (issue 371). No test needed a group, a
thread limit or a change.

- **The locks.** A dozen statics hold tests to one at a time
  (`GLOBALS` in `gpu_marker.rs`, `LENS_NAME` in the library's index,
  `ONE_AT_A_TIME` over the looks' and profiles' caches, `ONE` over the
  counting allocators, and the like). Each guards state of the process:
  the environment, a static cache, an allocator's count. A process a
  test has that state to itself, so the locks hold trivially. None
  guards a file or a port that two processes could share.
- **Scratch directories** carry the process id or a name of the test's
  own, and so stay apart.
- **The environment.** greycard-ui's tests set and clear variables
  (`WGPU_BACKEND`, `XDG_STATE_HOME`, `SLINT_SCALE_FACTOR`); in a
  process of their own they can no longer be seen by a neighbour.
- **GPU devices.** No binary shares a device among its tests: every
  GPU test calls `Context::own()`, so nextest makes no more devices
  than `cargo test` did, only more of them alive together. Metal took
  fourteen at once, and lavapipe and WARP the runners' few (below).
- **ONNX Runtime.** A binary loaded the library once for all its
  tests; now each test that opens it loads it again. That is a
  `dlopen`, not a model: the tests that run without `GREYCARD_MODELS`
  open a missing file and read the build's fingerprint, and none holds
  a session for its binary.
- **Order.** nextest starts tests in the binaries' order but finishes
  them in any; nothing leaned on it.

One test that times itself,
`look_rename::tests::landing_ten_thousand_sidecars_is_one_pass`,
failed once (a ratio of 10.6 against a bound of 9) while two other
builds had the machine at a load of a hundred, and passed alone and in
a second run of greycard-ui's tests under the same load; under
`cargo test` on the same machine it failed the same way, at 9.1. It
is a wall-clock test on a loaded machine, not a dependency on its
neighbours, and is left alone; if it fails on a runner, a
`threads-required` override in the `ci` profile gives it the machine.

## What it measured

Nothing, by itself. The Mac the tests ran on was shared with other
builds, so nothing was timed there; the measure is pull request 482's
own legs (run 48005853808) and the same commit's push run on the fork,
against master's last twelve green runs, all after §805. The test
step, in minutes, nextest's with its install (seconds) and the
`cargo test --doc` step (under half a minute):

| leg | master, 12 runs | the pull request | the fork |
|---|---|---|---|
| ubuntu-24.04 | 55 to 88, median 68 | 53.4 | 58.1 |
| macos-15 | 47 to 65, median 55 | 56.7 | 41.2 |
| windows-2025 | 42 to 68, median 64 | 66.1 | 57.4 |

All six sit inside master's spread or at its edge. Linux on master
falls in two clusters, about 57 and about 86 minutes, so two fast
samples there say nothing.

The reason is in nextest's own log. Each test's time summed, over the
run's wall time: 11,486 s over 3,016 s on Linux, 8,384 s over 2,801 s
on the Mac, 13,951 s over 3,498 s on Windows, or 3.8, 3.0 and 4.0,
about the cores a runner has. The suite is two to four core-hours of
work a leg and the cores were busy throughout; `cargo test` already
kept them so inside the large binaries, greycard-engine alone being a
third of the work, and the idle tails nextest reclaims are small
beside that. Fourteen cores have idle time to give back; four do not.

A process a test broke nothing on the runners either: 7,278 tests
pass on Linux, 7,242 on the Mac and 7,198 on Windows with no group or
limit, lavapipe and WARP with several devices alive at once included.

## What it is for, then

Not speed on one runner. It is what sharding stands on: `cargo
nextest run --partition` over a matrix, with `cargo nextest archive`
so the shards share one build, cuts the wall time without cutting the
work, where everything else on issue 359's list cuts the work. And
its log times every test, which `cargo test` does not: on Linux the
slowest were greycard-viewport's
`the_shader_is_the_cpu_over_random_edits` (340 s) and
`a_reduced_picture_draws_each_box_where_the_whole_picture_has_it`
(285 s), `stack::bed::a_deep_stack_keeps_its_faint_texture` (207 s)
and the two join-matrix tests (206 s and 179 s).

Without sharding the switch changes how the CI reports and not how
long it takes.
