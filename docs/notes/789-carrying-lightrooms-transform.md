# §789. Carrying Lightroom's Transform (2026-12-01)

Issue 309: a frame corrected in Lightroom's Transform panel, with an
Upright or with its sliders, arrived here uncorrected, and its crop,
drawn in Lightroom on the corrected picture, was laid on the
uncorrected one and framed something else. §337 left both open: no
catalog held then had an Upright off zero. A tester's catalog (Classic
15.4, five Fujifilm frames, with Lightroom's exports) now has three
Guided ones, one Auto, and one frame on the Transform sliders alone.

Both are carried now, and by one path: Lightroom's transform as a
matrix, kept in the catalog for an Upright and made from a measured
law for the sliders, and the turn, the tilts, and the crop of ours
fitted to it.

## The Upright

**What Lightroom keeps.** Not only the mode (`PerspectiveUpright`: 1
Auto, 2 Full, 3 Level, 4 Vertical, 5 Guided) but what it solved:
`UprightTransform_<mode>`, nine numbers between commas. A Guided frame
has its own alone; the Auto frame has all six, the ones for the modes
not in force being what Lightroom would pick. A Guided frame also keeps
its guides, `UprightFourSegments_0` to `_3`, two ends each.

The nine numbers are a homography's rows, taking a point of the file,
in shares of its width and height in the file's own way up, to the same
shares of the corrected picture. Lightroom's own guides say so: sent
through the matrix read that way, all eleven guides of the three Guided
frames stand level or plumb to under 0.0001 degrees, and through its
inverse or its transpose none does
(`the_transform_levels_the_guides_it_was_solved_from`).
The crop's shares are of that corrected picture, still in the file's
way up, as §337 found them without an Upright: the catalog's
`croppedWidth` and `croppedHeight` and the exports' sizes agree to the
pixel on a frame held on its side and one held upside down.

So the guide need not be solved again, which the issue proposed and
which our guide (§75, one pair of lines an axis) could not do for four
lines or three; and the modes that analyze the picture come across as
well as Guided, their result being in the catalog.

**Fitted, not kept.** Our plane is a turn and two tilts about its
center (§49), and the crop says where and how large: six numbers to a
homography's eight. The two it lacks are a stretch of one axis and a
shear, which the roadmap has as sliders not yet made. We did not add a
matrix to the geometry to hold Lightroom's whole: nothing in the Crop
tab could show or change it, and it is the edit's schema. Instead
`lightroom::transform::fit` finds the turn, the tilts, and the rectangle
of our plane whose points land nearest where Lightroom's rectangle's
do: each point of a nine by nine grid over the crop (or over the whole
corrected picture when there is no crop) is taken back through the
matrix to the file and the way the file is shown, and the six numbers
are the least squares over those, in source pixels.

The start is exact for a transform of our own kind: the homography
through the rectangle's four corners is `λ [sM, Mt; s kᵀ, 1 + k·t]` for
our turn `M`, row `k`, center `t` and scale `s`, and each is read off
it. Levenberg and Marquardt's steps from there, with the derivatives
written out, in f64 and in units of the rectangle's half diagonal. The
model is `Geometry::to_source` again in f64, pinned to it by a test
over the sliders' reach under each quarter turn.

A transform of our kind comes back to a millionth of a degree. On the
tester's four frames, the farthest a point of the crop lands from
Lightroom's:

| frame | Upright | turn | vertical | horizontal | farthest |
|---|---|---|---|---|---|
| held upside down | Guided, 4 guides | 0.08 | 0.44 | -0.62 | 2.1 px of 4773 |
| held level | Guided, 3 guides | -1.20 | 0.70 | 0.97 | 8.1 px of 7069 |
| held on its side | Guided, 4 guides | -2.33 | 6.70 | -0.22 | about 21 px of 4856 |
| held level | Auto, crop turned 4.76 | -5.47 | 0.04 | 0.00 | under 1.5 px of 4631 |

Lightroom's Level, Vertical, Full and Auto are a turn of the camera at
the focal length it keeps beside them (`UprightFocalLength35mm`) and one
scale, with no stretch at all; Guided stretches one axis by 0.1 to 1.4
percent on these frames, which is what the fit cannot follow. The
guides themselves end within a quarter of a degree of level or plumb in
the fitted plane (`lightrooms_guides_stand_level_and_plumb_in_the_fitted_plane`).
A fit that misses by more than three hundredths of the rectangle's
longer side is not carried (`transform::MAX_MISS`, below), nor one
past the sliders (45 degrees of turn, 40 of tilt).

## The Transform sliders

`PerspectiveVertical`, `Horizontal`, `Rotate`, `Aspect`, `Scale`, `X`
and `Y` are applied over the Upright, and Lightroom keeps no matrix
for them. Theirs is made from a law measured here and laid over the
Upright's; everything after is the Upright's path: the fit, the crop
placed through it, the same bounds.

**Measured from a chart.** Not from photographs registered onto each
other, but from a chart whose every pixel says where it came from: a
16-bit TIFF with red the share across and green the share down, and a
checker in blue for the eye. Lightroom fills the blank past the picture
with white, which no channel of the chart reaches. The settings ride in
each TIFF's XMP, so one import and one export give a file a setting:
339 exports from Lightroom Classic 16.0.1. Each export's transform is
solved by least squares over every pixel, the values read back into
shares through a neutral export's own response, to about a fifth of a
pixel on a chart 1800 wide. The charts: 3:2, 4:3, square, tall, one
stored on its side by its tag, one at half the size, seventeen focal
lengths from 10 to 800 mm, and four that say the lens's focal length
and the 35 mm one apart.

**The law.** From the file to the corrected picture, about the center,
with `D` the file's diagonal in pixels:

- The order is Rotate, the tilt, Aspect, Scale, and the offsets last.
  An Upright comes before all of them.
- Rotate turns by its degrees, Scale scales by its hundredth.
- Vertical and Horizontal are one tilt, not two. The perspective's row
  is `-K (H, V) / 100` with `K = min(1.2, 60 / f) / D`, `f` the focal
  length as 35 mm film would have it. The picture is stretched along
  that direction by `(1 + u) sqrt((1 - u)² + t²)`, with `u = |k| D / 2`
  and `t = |k| D f / 43.2666` for the row's length `|k|`: what a camera
  turned about its center does to the picture, with one side held.
- Aspect stretches one axis by `sqrt(1 + |A| / 500)` and shrinks the
  other by as much, the height for a positive `A`.
- The offsets move the picture by `0.45 D / min(w, h)` of its width (X)
  or its height (Y, up for a positive one) at a hundred.
- The focal length is the one as 35 mm film would have it, which
  Lightroom works out when the file does not say it; see below.
- Every slider acts along the file's own axes, however the picture is
  shown: a chart stored on its side gives the level chart's matrix.
- A crop's shares are of the picture after the sliders, as they are
  after an Upright.

Over the 333 exports with enough picture left to measure, the law's
matrix lands a point a median 0.15 px and at worst 1.8 px from where
Lightroom's export has it; on a tester's raw (Vertical 16, Horizontal
-56, Scale 114, 41 mm) within 2.2 px of 5763. Seventeen of the exports'
matrices are in the tests
(`the_sliders_matrix_is_the_one_lightroom_exports_by`).

**Which focal length.** A second set of charts, and raws, exported
under Vertical 40 and 80 and Horizontal 60 beside a neutral copy; each
export's matrix read back and the focal length found that puts the law
on it (to 0.1 px on the charts):

| file | says | came out at |
|---|---|---|
| TIFF, 3:2 | 35 mm one, 10 to 800 | that |
| TIFF | lens 50, focal-plane resolution of a 23.6 by 15.6 mm sensor | 76.4 |
| TIFF | lens 50, of a 36 by 24 mm sensor | 50 |
| TIFF | lens 24, 50, 85 or 200 alone; or naming a Canon EOS 80D | 35 |
| TIFF | no focal length; one of 0; a 35 mm one of 0 | 35 |
| DNG | 35 mm one, 24 and 85 | that |
| DNG | lens 50 alone; no focal length | 35 |
| DNG | lens 50, naming a Canon EOS 80D | 269 |
| Canon EOS 350D raw | lens 160, focal-plane resolution making 259.6 | 257 |
| Canon EOS 5D Mark II raw | lens 28, making 27.3 | 28 |
| Canon EOS R raw | lens 85, making 83.1 | 85 |
| Fujifilm X-E5 raws | 35 mm one, 24, 55 and 83 | that |

So for a TIFF Lightroom scales the lens's by the sensor's diagonal
against film's, the sensor's size being the pixels over the
focal-plane resolution. For a raw it knows the camera's sensor from a
table of its own (the full-frame bodies come out at the lens's focal
length exactly, and the DNG naming an 80D, at 900 by 600 pixels, at a
size no 80D has), which no TIFF gets. Canon's focal-plane resolution
comes within 2.5% of that table on the four bodies held (the Rebel T3
read back only under Horizontal 60, at 28 against 28.3 and 28.8).

`focal_for` follows this: the 35 mm one, else the lens's scaled by the
focal-plane resolution, else 35 for no focal length, or for the lens's
alone in a file that is no raw. For a raw the focal-plane resolution
stands in for Lightroom's table: at Vertical 40 it puts a point of the
5D Mark II's frame 6.6 px of 5616 from Lightroom's, and at 80, which
the fit does not carry anyway, 32 px. A raw with the lens's alone and
no focal-plane resolution has nothing to stand in, and its tilt is not
carried.

## In the import

**Read.** `transform::Sliders::of` reads the seven keys (one that is no
number, or past where Lightroom's own slider stops, is not carried);
`Sliders::matrix` is the law, as an Upright's matrix is kept: the
file's shares to the corrected picture's. `Transform::of` lays it over
the Upright's: a `Transform` is either or both. The focal length comes
from Lightroom's own record of the file (`focal_for`): the packet the
catalog keeps for each image, or the sidecar's.
`crop_and_transform_onto` takes it, and the catalog's `Shape` carries
it. Where it cannot be worked out as Lightroom does, the tilt is named
and not carried; the other five sliders need no focal length.

**Laid with the crop.** `crop::crop_and_transform_onto` reads both. A
crop over a Transform goes through `place_through`: the fitted
rectangle is the crop, then drawn in if it runs off the picture and
given its shape, by the code a crop with no Transform ends in. A
Transform with no crop (`place_transform`) sets the turn and the
tilts, fitted over the whole corrected picture, which is what
Lightroom shows then. Where that shows blank beside ours (a turn, a
tilt, an offset), the crop is left none, so the frame is ours, the
largest that stays on the picture. Where it shows none (a Scale past
100, an Upright that fills its frame), it is a rectangle of our plane
and is carried as the crop (`PlacedTransform::frame`), or the scale
would be lost.

**Named and counted.** `crop_and_transform_onto` answers for both
(`Cropped`, `Transformed`), and a caller that carried the Transform
takes `PerspectiveUpright` and the sliders' names off what was not
carried (`transform::is_transform_key`), as it does "crop". The mapper
named the first three sliders when set; it now names all seven, the
scale against its rest of 100 (four of them fell through unnamed). The
catalog's report counts Transforms on a line of its own, "transforms",
dry and written. The dry run asks the fit itself (`would_carry`, at
the catalog's size of the file), so a Transform it counts is one the
write carries: most that fail do so at the fit and not at the reading.

An XMP beside a raw goes the same way: the take shares
`crop_and_transform_onto`, and Lightroom spells
`crs:UprightTransform_N` there as the catalog does. Two of the
tester's raws opened with only the XMP Lightroom saved beside them (a
Guided and an Auto) take the turn and the tilts the catalog's import
gives them, to the last digit. An XMP with only one of the sliders
moved is a frame moved from Lightroom's start (§535). The tests beside
still have no raw whose size reads.

Where a Transform is not carried the crop is laid as before, on the
uncorrected picture, and the Transform is named with its reason: a
mode with no transform beside it (settings synced onto a frame
Lightroom has not solved it for), one that does not read, a tilt with
no focal length to go by, a frame mirrored in Lightroom alone, a fit
past the sliders or too loose.

A preset's `PerspectiveUpright` is still named and not carried: a
preset asks Lightroom to solve a mode on each frame, and has nothing
solved to bring.

## What comes across

How near an Upright's fit comes is in the table under "Fitted, not
kept". Of the sliders, a turn, a scale and an offset are ours exactly.
The tilt is ours but for its stretch, and how far that is from a turn
and tilts depends on the focal length. The farthest a point of the
frame lands from Lightroom's, as a share of its longer side, Vertical
alone on a 3:2 file:

| 35 mm focal length | 20 | 40 | 60 | 80 | 100 |
|---|---|---|---|---|---|
| 18 | 0.2% | 0.8% | 1.3% | 1.0% | 0.8% |
| 24 | 0.1% | 0.0% | 0.8% | 3.0% | 6.6% |
| 28 | 0.0% | 0.5% | 2.2% | 5.4% | 9.6% |
| 35, or none | 0.3% | 1.7% | 4.8% | 9.1% | 13.8% |
| 50 | 0.9% | 4.4% | 9.7% | 15.2% | 19.8% |
| 85 | 1.1% | 4.3% | 8.8% | 13.5% | 17.6% |
| 200 | 1.1% | 4.0% | 7.8% | 11.8% | 15.3% |

Under `MAX_MISS`, three hundredths, it is carried: to about 50 with no
focal length, to 80 near 24 mm where Lightroom's tilt is nearly a
camera's turn, and to about 33 from 50 mm up. The Aspect slider is a
stretch and nothing else, 1.3% off at 25 and 3.1% at 60, so to 58 it
is under the bound; we have no stretch to carry it as, and such a
frame comes across in its own shape.

**The bound.** It was a hundredth first. Most of a miss is Lightroom's
stretch of one axis, which moves points and bends no line: a chart
under a Guided Upright of four guides, which our turn and tilts bring
within 0.09 degrees of level and plumb, missed by 1.65% and came
across uncorrected. So it is three hundredths for now, where a fit has
the picture about a tenth longer one way than Lightroom's. Of the 414
frames with a Transform in the catalog the charts and a tester's
photographs make, 189 are then carried (`library import-lightroom
--write`); 219 are past the bound, three are tilts with no focal
length to go by, and three are Uprights Lightroom kept no transform
for. The four photographs under an Upright are among the carried; the
fifth, on the sliders, is 7.1% off and is not.

The wider bound also lets through what it should not. An Aspect to 58
counts as carried with none of its stretch. And a stretch can be
fitted as a tilt Lightroom never made: Aspect -50 under an offset of
50 comes across as a horizontal tilt of 1.9 degrees.

**A hundredth again (2026-12-02, at the merge).** We put the bound
back to a hundredth, and what is said of three hundredths above is
the record of why it was tried. A frame reported carried that sits a
tenth longer one way than Lightroom's is carried wrong, and an import
that refuses a frame and names it loses nothing: the user sees which
to set by hand. Only the hundredth was checked against Lightroom's
exports, and the photographs under an Upright miss by well under half
of it. The charts under a Guided Upright wait for a stretch and a
shear in our geometry (PR 336), which make the fit exact and the
bound unneeded for them. At a hundredth the sliders carry to about 30
with no focal length, 45 at 28 mm, 60 at 24 mm, 20 from 50 mm up, and
an Aspect to 18. On a lens of 18 mm and wider the range is not
steady: Lightroom's tilt there shortens the row less as it grows, so
a strong tilt can be carried where a middling one is not.

Two more things changed with it. Sliders that tilt nothing, a
transform whose matrix has no perspective row, are fitted with both
tilts held at zero: off center a tilt reads as a change of aspect, so
the free fit gave Aspect -10 under an offset a tilt of 0.4 degrees
that Lightroom never made and that lowered the miss by nothing. And
the miss is measured in Lightroom's corrected picture, over its
longer side, where the user sees it; in the source's pixels a strong
tilt on a short lens read 0.99% for a true 1.10%. The dry run now
passes Lightroom's orientation as the write does, so a frame it
mirrors is counted the same by both.

## Against Lightroom's exports

**The photographs.** The tester's catalog imported by this build onto
copies of the raws (`library import-lightroom --write`: five crops
carried, one drawn in, four Uprights carried, the fifth frame's
sliders named), each frame exported at Lightroom's size (`export
--cpu`), and Lightroom's export registered onto ours
(`register --model homography`); the same against the exports of the
build before. The farthest a corner of the export moves under the
homography the registration finds:

| frame | before | after |
|---|---|---|
| held upside down, Guided | 62 px (1.3%) | 3.5 px (0.07%) |
| held level, Guided | 219 px (3.1%) | 9.7 px (0.14%) |
| held level, Auto | 78 px (1.7%) | 1.3 px (0.03%) |
| held on its side, Guided | 395 px (8.1%) | 99 px (2.0%) |

The last is the one drawn in. Lightroom's crop of it runs some seventy
pixels past the file's edge at one corner, which its export shows as a
white wedge there; ours stops at the edge, 3722 by 4684 against 3859 by
4856, and what is left between the two is that scale and its shift,
the perspective's row gone from 3e-5 a pixel to under 1e-6. The frame
on the sliders alone registers the same before and after, as it
should. The two develops' own scale (§337) is in these numbers.

**The charts.** The 99 charts carried under a bound of a hundredth,
imported and exported by this build (`export --cpu`), and each pixel
of our export asked where Lightroom's transform puts the point of the
chart it shows; the charts the wider bound adds have not been exported
against Lightroom's. Where Lightroom's frame is the crop (14 charts),
the same share of the frame: within 1.3 px for a scale or a turn, 6 px
of 1400 for a Guided Upright, and at worst 7.4 px of 840 for a tilt of
30 under a crop. Where the frame is ours (85), a scale and a shift of
Lightroom's:
within 2.2 px on all but one, 5.5 px of 900 (Vertical and Horizontal
60 at 18 mm). The chart stored on its side and the tall one read the
same as the level one.

## Left open

- A crop that runs past the picture is drawn in, as every such crop
  is (the roadmap's crop past the edge).
- The stretch. A fit at the bound has the picture about a tenth
  longer one way than Lightroom's, and past it nothing is carried. An aspect
  beside the tilts (the roadmap has it) is the number missing: with
  it the sliders' tilt and their Aspect would be ours exactly, and
  most Guided Uprights nearly. With a shear as well (the roadmap has
  that too) the fit would have a homography's eight numbers, and
  Guided would come across whole.
- The bound is on where points land, and a stretch that bends no line
  counts against it as a shear does. A rule on how level and plumb
  Lightroom's own lines come out in our plane would carry the one and
  refuse the other.
- Lightroom's own table of sensors. With it a raw's tilt would be
  Lightroom's exactly, and a raw with the lens's alone carried.
- A raw from a lens that records no focal length (a DNG with none came
  out at 35), and a Fujifilm frame longer than 83 mm.
- Which of the 35 mm one and the focal-plane resolution wins when a
  file has both and they disagree.
- Rotate, Vertical, Horizontal and Aspect over an Upright. Only Scale
  and an offset were measured over one (drawing a Guided Upright puts
  the other three back to rest); the order is taken to hold.
- A Transform with no crop whose corrected picture shows blank frames
  the largest rectangle about the plane's center, not about where
  Lightroom's corrected picture stood: an offset alone moves nothing
  here.
- Lightroom's matrix is over its lens-corrected picture and ours is
  laid over our own; the two differ by §337's scale and whatever the
  profiles disagree on.

The fit and its bound went in
[§822](822-lightrooms-transform-read-off-whole.md): with a stretch and
a shear in the geometry, all eight numbers are read off.
