# §829. Round the viewport wide mean to f16 in integer arithmetic (2026-12-06)

The Black & White wide mean is rounded to `f16` where it is computed so
that the per-pixel path, the cached `wide_mean` texture, and CPU export
(`half_of` in `finish.rs`) agree on the same value. The viewport shader
used WGSL's `quantizeToF16`, which fast-math compilers on Metal and DX12
can drop.

## What failed

- On an Apple M1 Pro (Metal), `the_shader_is_the_cpu_over_random_edits`
  failed 8 of 400 edits on `master` (seed `0x67726579`: edits 0, 17, 67,
  148, 231, 238, 293, and 356) by 2.7 to 32.8 levels. Every failing edit
  had Black & White enabled.
- Inspecting edit 148 at its worst pixel showed the wide mean lightness
  entering `mix_color` as `0.248963` (not representable in `f16`), vs
  `0.249023` on the CPU. That ~1/4000 difference was amplified to 33
  levels by Black & White weights, blacks, and a steep point curve.
- On an RTX 5070 Ti (DX12), the same test failed 12 of 400 edits by up
  to 35.82 levels.

## Why

`wgpu` compiles Metal shaders with Apple's default fast-math mode
enabled. Switching Metal's math mode to `safe` fixed all 8 edits, while
`relaxed` failed identically to `fast`. The compiler treats
`f32 -> f16 -> f32` (`quantizeToF16`) as a no-op under fast math and
removes both conversions, leaving the per-pixel wide mean unrounded.
DX12's shader compiler drops the same round trip.

This also explains why the cached `wide_mean` texture and the per-pixel
wide mean differed by a level on Metal in
[a black and white weight read from a wide mean](802-a-black-and-white-weight-read-from-a-wide-mean.md):
the texture stored `f16` values while the per-pixel path stayed in full
`f32`.

## What changed

Replaced `quantizeToF16` in `viewport.wgsl`'s `half_of` with integer bit
manipulation (`half_of_one`), matching `half_nearest` in
`greycard-gpu/src/half.wgsl`
([the viewport's half floats round to nearest](553-the-viewports-half-floats-round-to-nearest.md))
except that values rounding to an `f16` subnormal flush to `+0.0` (as
`finish.rs::half_of` does). Because the rounding runs purely on `u32`
bits, float fast-math modes cannot eliminate it.

## Verification

- Verified the same Rust integer implementation against
  `finish.rs::half_of` across every non-NaN `f32` (all 4,278,190,082
  values from `0.0` to `inf` of both signs): zero mismatches.
- On M1 Pro (Metal), all 400 random edits pass with existing tolerances.
  In `the_wide_mean_held_draws_what_the_mean_worked_out_draws`, byte
  differences between cached and per-pixel draws drop from 809 bytes
  across 21 of 27 draws to 0 bytes.
- On RTX 5070 Ti (DX12), all 400 edits pass (max 1.26 levels, down from
  35.82). Vulkan (1.26 levels) and Mesa lavapipe (2.08 levels) continue
  to pass unchanged.
- Frame time on a 4K Black & White frame (per-pixel wide mean + readback,
  three runs of 60 frames on M1 Pro): 13.2–14.8 ms after vs 13.4–14.0 ms
  before (within noise).
