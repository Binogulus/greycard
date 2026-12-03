# §797. A bound that scales with the fit (2026-12-03)

Issue 361.

## What failed

On an Apple M3 Max (Metal) and an AMD card on Windows the CA test
`a_correction_measured_on_another_mosaic_matches_the_reference` failed
its mean: on the 672x448 frame with headroom, two passes and the guard,
the mosaics were 7.435e-6 apart on average against a flat 1e-6, with
7685 of 301,056 samples stepped and 5.872e-3 at most. The fit check
passed: on the first pass the M3's fit was 1.091e-3 px off the
reference's at the bottom-right corner, where the fit extrapolates,
against that pass's conditioning of 1.46e-2 px; on the second, 2e-5.
NVIDIA, lavapipe, and CI's macOS runner pass.

## The filter we did not change

The fit never runs on the GPU: the shader makes each tile's twelve f32
sums, and the votes and the fit are the reference's own functions on
the CPU. So backends differ only in the per-site terms, and the
candidate was the high-pass `||a| + |b| - |a + b||` that weights them
(`a = d(-4) - d(0)`, `b = d(0) - d(4)`, `d` the color difference). In
real numbers it is twice the smaller step where `d` turns and zero
where it does not; in floats that zero is a rounding residue, and fused
multiply-adds or reassociation leave another one.

We wrote the exact form (zero unless `a` and `b` have opposite signs
past the least normal float) on the reference and measured the
reference's own conditioning on the failing case before touching the
shader. It did not move: 1.463e-2 px on the first pass and 7.001e-4 on
the second, before and after, and the sensitive tile's vote and energy
came out the same to every printed digit. The residue carries no weight
there. What does is the clipped plateau: a one-ulp nudge of the samples
at the clip alone moves that tile's red vertical vote from -0.8834 to
-0.8599 (its energy, 8e-5 of the scaled sums, by 2.7%), and a nudge of
every other sample moves it by 1e-4. So the filter is not the cause and
we left both paths as they were. Over the synthetic and forty drawn
mosaics the exact form changed the corrected output by under 2e-6
relative on most, 3e-5 on two, and 2.9e-3 at the worst sample of one
whose fit moved by 2e-6 px and took a guard the other way, the mean
under 1e-7 on all: what removing rounding residue should do. We would
take it on its own merits later, not for this bug.


## The bound

The test's sample bounds now scale with the fit, as its fit bound
already did with the fit's conditioning. One rule, `allowed`, says how
far a pass's GPU fit may be from the reference's at its farthest tile:
1e-4 px, or the reference's own conditioning if that is more, never
past a ceiling of 0.02 px. The ceiling is a judgment: it clears the
worst conditioning known (1.463e-2) and admits a misregistration no
one could see; a card that needs more is a finding, not a tolerance to
raise. Where the conditioning is infinite (an ulp's nudge changes the
fit's decisions) the pass is held flat, within 1e-4 and the mean at
1e-6; no case on lavapipe is.

Then the reference's own run is moved by as far as the GPU's fit was
off on each pass, at the four sign corners, and the run is held to
what that does: the mean to the reference's mean move or 1e-6,
whichever is more, continuous in the distance (a fit 9e-5 px off gets
3.5e-6, one 1.1e-4 off 3.8e-6), and the steps to those the move makes
with the distance floored at 1e-4. Fits that agree get the flat 1e-6:
lavapipe's do, on every case. The four corners are an empirical bound
(a guard's flip is not monotone in the shift), and moving every vote
overstates a single tile's error, about threefold here. The largest
fitted shift needs no check of its own: the fit check holds every
tile's shift within the reach.

The guarantee, before: every run within 1e-6 on average, whatever the
fit's conditioning, which a correct card failed. After: every pass's
fit within its conditioning and 0.02 px, and the run within what the
reference itself does for a fit that far off, or 1e-6 where they agree.

The M3 on the reference alone: a fit [1.091e-3, 1.979e-5] px off
steps 10,445 samples and moves them 2.06e-5 on average. Its 7,685 steps
and 7.435e-6 mean pass, a third and 2.8 times inside. An RTX 5070 Ti,
2.531e-4 px off on the first pass, gets a bound of 5.3e-6 and measured
1.1e-7.

Each of these fails, at the reach its own fit's distance gives:

| Bug | What fails it | Margin | At the loosest reach |
| --- | --- | --- | --- |
| A fit 0.05 px off on pass 0 | the fit check | 3.4 times | the mean, 1.3 times |
| A pass-0 vote 0.03 px off | the fit check, the ceiling | 2.1 times | passes |
| A resample 0.05 px off | the mean | 350 times | 2.4 times |
| A tile's sums read one over | the fit check (decisions) | | the mean, 5.4 times |
| A pass skipped | the mean | 870 times | 6 times |
| A sign flipped on the corner tile | the mean | 98 times | passes |
| The edge tiles from the tiles in | the mean | 520 times | 3.6 times |

The loosest reach is each pass's fit at its bound ([1.463e-2, 7.0e-4]
here, a mean's bound of 1.46e-4). What the suite no longer sees on this
frame is a pass-0 fit error up to 1.463e-2 px: at 1.46e-2 the run is
9.4e-5 apart on average. That is under a hundredth of the 2 px this
frame corrects, the second pass measures it and takes most of it back,
and the largest sample changes are guard flips of the size the
reference makes for a fit 1e-4 px off.

The last row and column of tiles here start within a margin of the
edge and correct no pixel; every tile that corrects one casts votes.
Tile 34, where the M3's fits were farthest apart, is one of them.

## What is left

Why the M3's sums differ at the clip is not known: its fast math
reorders and fuses the green interpolation and the terms, and the
plateau makes an ulp there worth a hundredth of a pixel, but nothing
here runs on Metal or an AMD card to say which operation. Our lead:
the green interpolation's weights put EPS (1e-5) beside sums of
absolute differences that are exactly zero on a plateau, and an ulp of
noise there is a share of EPS.
