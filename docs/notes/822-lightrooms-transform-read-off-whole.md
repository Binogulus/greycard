# §822. Lightroom's Transform read off whole (2026-12-02)

The import of Lightroom's Upright and Transform sliders fitted a turn
and two tilts to a homography, six numbers to its eight, and carried
the fit when it missed by under a hundredth
([carrying Lightroom's Transform](789-carrying-lightrooms-transform.md)).
The geometry now has the two numbers it lacked, a stretch and a shear
([a stretch and a shear beside the tilts](803-a-stretch-and-a-shear-beside-the-tilts.md)),
so the import reads all eight off and the bound goes.

## Read off, not fitted

Our plane's map is `source = Q R A d / (1 + (A k)·d)`, for the quarter
turns `Q`, the fine turn `R`, the stretch and the shear `A` (symmetric,
one of its diagonal at one and the other under it), the tilts' row `k`,
and `d = t + s q` a point of the crop, its center `t` and its scale
`s`. That is eight numbers. Where a point of Lightroom's rectangle
lies on the file, the way the file is shown, is a homography of the
rectangle, which is eight too. So there is one answer, and
`lightroom::transform::fit` reads it off the homography through the
rectangle's four corners, `[P, u; vᵀ, 1]`:

- `λ = 1 - vᵀ P⁻¹ u`, and `Qᵀ P / λ` is `s R A`.
- A matrix that mirrors nothing is a turn times a symmetric matrix in
  one way only: the turn is `atan2(b10 - b01, b00 + b11)`, and what is
  left is `s A`.
- `s` is the longer of its diagonal, since the stretch only ever draws
  one axis out; the stretch is the other's share of it, the shear the
  arctangent of what stands off the diagonal.
- `A k = v / (λ s)` and `t = s P⁻¹ u`.

The Levenberg and Marquardt steps, their normal equations and the
model's derivatives are gone. The nine by nine grid stays as a check
on the arithmetic: `transform::MAX_MISS` is a millionth of the
rectangle's longer side where it was a hundredth, and the
transforms of the catalog we hold come back to 7e-16.

The turn, the tilts, the stretch and the shear are the transform's
own: the same under a crop and with none, where the fit's moved with
the rectangle it was taken over.

## Exact or not carried

A transform is carried as it is or not at all. One that wants more
than a slider has (45 degrees of turn, 40 of tilt, 140 percent of
stretch, 20 degrees of shear) is not drawn in to the slider's end: it
is named, "its Transform is past what the sliders reach", and its crop
laid on the uncorrected picture as before. One that mirrors the
picture is none our plane makes.

`Placed` and `PlacedTransform` carry the four numbers of the
perspective where they carried the two tilts, and a crop with no
Transform under it leaves all four as the edit had them.

## What comes across

Of the 414 frames with a Transform in the catalog the charts and a
tester's photographs make (`library import-lightroom --write`):

| | fitted, under three hundredths | read off |
|---|---|---|
| carried | 189 | 408 |
| past the bound | 219 | |
| past the sliders | | 0 |
| a tilt with no focal length | 3 | 3 |
| no transform kept for its Upright | 3 | 3 |

The most any of them asks is 28 degrees of tilt, 17.5 of shear, and
138 percent of stretch. The stretch is why its slider runs to 140:
Lightroom stretches the picture as it tilts it, by a quarter at
Vertical 60 on a 41 mm lens and by 131 percent with one tilt slider at
its end on a 50 mm one, the most the law gives a single slider. At 50
percent, 57 of these frames were past it. On a wide lens, where
Lightroom's tilt is nearly a camera's turn, the stretch is small (24
percent at Vertical 100, 24 mm). The Aspect slider is a stretch and
nothing else, 20 percent at its end.

What a bound of three hundredths let through wrongly, and one of a
hundredth refused, comes across as it is: an Aspect
comes across as a stretch, and no stretch is fitted as a tilt
Lightroom never made.

**Against Lightroom.** In the tests, each corner of a placed crop
stands within 0.001 px of where Lightroom's matrix puts it (a few
pixels to 21 before), and the guides a Guided Upright was drawn with
are level and plumb to 1e-5 degrees (a quarter of a degree before).
The tester's frame on the sliders (Horizontal -56, Vertical 16, Scale
114), which was 7.1% off and not carried, comes across as tilts of
-15.6 and -3.0 degrees, a stretch of 21 percent and a shear of 3.1
degrees. Exported at Lightroom's size (`export --cpu`) it is
Lightroom's 1359 by 2000 to the pixel, and Lightroom's export
registered onto it (`register --model homography`) moves a corner by
2.8 px, the two develops' own scale (§337) among it.

## Left open

- The stretch past 140 percent: Vertical and Horizontal both far out
  (264 percent with both at their ends on a 50 mm lens), and an
  Upright that asks as much.
- A crop that runs past the picture is still drawn in, and a stored
  crop that stops fitting as a slider moves is not shrunk in place.
- The newly carried charts have not been exported against Lightroom's.
- What the first note leaves open about the sliders' law itself: the
  table of sensors, the focal lengths not measured, and the order of
  the sliders over an Upright.

## Tests

`a_transform_of_our_own_kind_comes_back_as_it_was` over the sliders'
reach under each quarter turn, `a_stretch_and_a_shear_come_back_as_themselves`,
`the_sliders_tilt_is_carried_with_its_stretch_and_a_strong_one_is_not`,
`a_stretch_and_a_shear_stand_with_the_picture_however_the_file_stands`,
and the catalog's frames in
`the_catalogs_crops_land_where_lightroom_drew_them_over_its_uprights`.
