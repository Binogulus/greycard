# §830. Pin the quotient in CA green interpolation (2026-12-06)

[A bound that scales with the fit](797-a-bound-that-scales-with-the-fit.md)
left open why Metal's CA correction differed from the CPU reference near
clipped patches, pointing to green interpolation. The divergence comes
from a single expression in `interpolate_green`.

## What failed

On `master`, three CA reference tests failed on an Apple M1 Pro (Metal):

- `tests/ca.rs`: `a_synthetic_mosaic_matches_the_reference` and
  `the_other_patterns_and_options_match_the_reference` failed their mean
  difference bound (3.784e-5 and 3.640e-5 vs 1e-6).
- `tests/ca_xtrans.rs`: `an_aberrated_mosaic_matches_the_reference`
  stepped at 20 of 128,000 samples (by up to 1.35e-3) because X-Trans CA
  runs the Bayer `interpolate_green` kernel on its stand-in mosaic.

Running the GPU's second pass on the GPU's first-pass output matched the
CPU reference's second pass on the same input to 4.8e-10 mean, so each
pass on its own agreed with the reference. The first passes differed at
three red sites on the top row of the clipped patch (row 70, columns
168, 176, and 178) by up to 2.7e-3, where the CPU leaves the sample at
exactly 1.0 and the GPU shifted it. Those three samples moved one tile's
second-pass vote from 0.104 px to 0.018 px, shifting the polynomial fit
and roughly a fifth of the output samples.

The same two Bayer tests also failed on an RTX 5070 Ti under DX12.

## Why

`interpolate_green` ends with:

```wgsl
v = up + weighted / (wtu + wtd + wtl + wtr);
```

Under Metal and DX12 fast math, the compiler can fuse the division and
addition (for example, via reciprocal multiply-add) instead of rounding
the quotient to `f32` before adding `up`.

At those three red sites on the top row of the clipped plateau, `up` is
around 0.5 while the other three green neighbors are 1.0 (with zero
differences and weights `1 / EPS^2`). The CPU's two rounded operations
land at exactly 1.0, so `old = g0 - v` is 0.0 and neither the bilinear
branch nor the overshoot guard (`old * intv < 0`) moves the sample. A
1-ULP error in interpolated green gives `old` a nonzero sign and shifts
the sample.

## What changed

Wrapped `weighted / (wtu + wtd + wtl + wtr)` in `pinned(...)` (the same
optimization barrier already used in the vote and blur passes) so the
quotient rounds to `f32` before being added to `up`. Pinning only the
numerator or products did not fix the discrepancy; pinning the quotient
alone is sufficient.

## Verification

Apple M1 Pro (Metal), 400x320 synthetic mosaic vs CPU reference:

| Case | Mean before | Mean after | Samples > 1e-4 before | After |
|---|---:|---:|---:|---:|
| One pass, no guard | 2.33e-8 | 8.4e-10 | 2 | 0 |
| Two passes, no guard | 3.640e-5 | 1.5e-9 | 9471 | 0 |
| Two passes, guard | 3.784e-5 | 2.6e-8 | 10266 | 0 |

- On M1 Pro (Metal), both `tests/ca.rs` and `tests/ca_xtrans.rs` pass
  with their existing tolerances. Default CA correction on a 102 MP
  frame takes 0.342 s with the pin vs 0.348 s without (best of 7).
- On RTX 5070 Ti (DX12), both failing Bayer tests pass across 4/4 runs.
- On RTX 5070 Ti (Vulkan) and Mesa lavapipe, all tests pass before and
  after.
