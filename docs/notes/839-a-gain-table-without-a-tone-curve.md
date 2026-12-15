# §839. A gain table without a tone curve

Issue 457: a Galaxy S24+'s Expert RAW DNG opened three to four stops
dark. The file is linear (three samples a pixel, white at 65535) and
carries a `ProfileGainTableMap` and a `BaselineExposure` of about 3.75
stops, but no `ProfileToneCurve`. §808 offered a file's own render only
with both the map and the curve, and §474 applies `BaselineExposure`
nowhere else, so nothing read the file's exposure: a daylight frame's
brightest sample is about 5 percent of white, and it rendered nearly
black where the embedded preview is a normal picture.

## What we chose

A gain table map alone now offers the file's own render. Where the file
brings a curve, the render tones with it as before; where it brings
none, with a default curve (`ToneCurve::default_render`). Everything
else is §808's: the map read at the file's `BaselineExposure`, the
curve read there too, on for a frame's start and off for an edit made
before, behind the existing **Profile tone curve** switch.

## Why this and not the others

**Applying `BaselineExposure` in the ordinary develop.** §474 found the
tag is additive on Adobe's scale, and our per-body baseline (§348)
already does the job Adobe's value does for the reference bodies. The
rule there is our neutral plus the file's value, and the neutral is
still unmeasured. Applying the tag in the ordinary develop, even only
for files with a map, either guesses that neutral or puts Adobe's
scale under our display curve, whose white sits at the clip of our
baseline. It would also reach past this file: an Adobe-converted
camera DNG carries the tag and opens correctly today.

**The DNG model.** The specification reads a profile's tone after the
exposure, which is the file's `BaselineExposure` plus the user's, and
it does not tie the gain table to a curve: the map is read at that
exposure whether a curve follows or not. A profile with no
`ProfileToneCurve` is toned by the reader's own default (Adobe's SDK
uses its default curve). So the file's own render, with a default in
the curve's place, is the specification's reading of this file. It is
also what rawler's reference render does, the one §808 follows for
the map's order and weights: with a map and no profile curve, it tones
with its default curve.

**Which default.** We take rawler's: six points, an S-curve through a
fixed point near 0.116 that keeps the picture's brightness, fitted to
65 cameras' JPEGs with their brightening taken out. The brightness is
then the file's exposure and the map's, which is the point of reading
them. Adobe's default curve is a 1025-point table we do not carry, and
it brightens the middle tones on top of the exposure. Our own display
curve is placed at our baseline, not Adobe's, so using it here is the
first option by another door.

**No new op, no new words.** The curve reaches the finish as the file's
own curve did, through `ProfileTone::own`, and the GPU's reading of it
is the CPU's under the test that already covers any own curve. The
switch is the one §808 added.

## What changes

- A frame of such a file with no edit opens with its own render. On a
  synthetic linear DNG of a flat grey at 2^-3.75 of mid grey, a new edit
  renders 3.9 stops brighter than before and lands on the default curve
  at 0.18 to the thousandth.
- A frame edited before keeps its picture: its edit holds no own render
  and develops as it did. The switch now shows under the file's own
  profile; turning it on, or Reset, gives the render. Before 1.0 we keep
  no prior rendering, so this is the frame's only change.
- The library reads the start of every DNG row not marked with an own
  render again, once (schema 28).
- A file with a map and a curve (a Pixel's, an iPhone's) and a file
  with neither (an ordinary camera raw) render as before: the curve
  chosen is the file's whenever it has one, and nothing else moved.

## Open

- The render against a Galaxy's own preview is unmeasured: no such file
  is in our set. The default curve may sit off the phone's tone.
- An Oppo's DNG (issue 222) is likely the same shape and now takes the
  same render, also unmeasured.
- The switch is labeled for the profile's curve; on these files it
  turns the map and the default curve on together.
