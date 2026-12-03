# §796. A radius in the sensor's pixels (2026-12-03)

Issue 355.

## What we measured

A High Res Shot (Olympus and OM System) is a frame the camera merged
from several shifted exposures into more pixels than the sensor has
photosites: hand-held, 8160 pixels across from a sensor of 5184, about
1.57 pixels a photosite a side; on a tripod, 2. The lens draws the same
fringe on the sensor either way, so in the merge's pixels it is 1.57
times as wide, and a Defringe Radius counted in the picture's pixels
reaches less of it. On one merge and its single frame, at the default
Radius of 2, the merge kept 71% of its purple where the single frame
kept 53%; the merge at Radius 2 x 1.574 kept 53%. The fringe's color
was the same on both, and the threshold already adapts (a multiple of
the frame's own mean deviation; moving it moved the result by a point),
so the radius alone was the cause.

## The rule

A radius the user sets for the lens's blur is in the sensor's pixels.
The decoded frame carries its pixels a photosite (`Shot::pixels_per_site`,
none for any frame whose pixels are its photosites), and the develop
multiplies the radius by it, beside the reduced develop's division by
its bin: the radius the pass runs at is radius x pixels a photosite /
bin, the same in the viewport, the reduced develop, and the export. The
slider's range holds the radius in the sensor's pixels, so Defringe's
widest, 5, runs at 7.9 of the merge's pixels; the pass floors it at
the range's least in the picture's pixels, and reports what it ran at.
On every other frame the factor is one and the radius runs as it did,
to the bit.

The factor comes from the file and the body. The note's Camera Settings
say the frame is stacked (StackedImage, "0 0" on a single frame), and
the decoded frame's valid area says how large the merge is; nothing in
the file says how many photosites the sensor has, so that is the body's,
from a table of the bodies with the mode. The factor is the area over
the sensor's, when both sides agree; a Live ND or an HDR, stacked into
the sensor's own pixels, comes out at one. We read it for Olympus and OM
System alone, and up to 2 (a tripod's merge, exactly 2; nothing we
know of is wider). Panasonic's High Resolution mode, and Sony's and
Fujifilm's pixel-shift composites (made on a computer, from an `.ARQ` we
do not open or a DNG that does not say), stay at one until the decoder
can tell them; Pentax's Pixel Shift keeps the sensor's pixels, and so
is right at one.

## What it covers

Defringe's Radius, and the capture sharpen's Radius when Auto radius is
off. Auto measures the point spread on the mosaic it sharpens, in that
mosaic's pixels, and takes no factor.

The sharpen's kernel is RawTherapee's truncated Gaussian, whose
half-width steps with the sigma and stops at 6 (13 taps) from a sigma
of 1.5 up. Left at that cap, a merge's wider sigma would be cut off
sooner in sigmas than its single frame's (at the panel's widest, at 1.9
sigmas on a hand-held merge and 1.5 on a tripod's, against 3), a
boxier spread than the one asked for. So a fixed radius's half-width
is the single frame's at the same radius times the pixels a photosite,
rounded up: 10 at 1.574 and 12 at 2 where the single frame's is 6, the
truncation in sigmas the single frame's (exactly on a tripod's merge,
and at most one tap further out on a hand-held one). The tile border
grows with it (8 to 16 at a half-width of 12), and the GPU's tiles
reach 12 each side and carry 25 taps; the planes are the same on both
paths, and on every other frame the kernel and the border are as they
were, to the bit. Defringe has no such cap: its blur reaches three
sigmas and its window two, whatever the sigma, over the whole frame,
on the CPU alone.

Not covered, on purpose: the denoise works per pixel, and a merge's
noise is per pixel too; Texture, Clarity, Structure, Dehaze, and Grain
are already set as a share of the frame; the output sharpen is in the
output's pixels by design.

## What it costs

A merge already edited with Defringe on, or a fixed sharpen radius,
renders stronger than it did: the strength the slider promised. We keep
no older rendering for it; `Edit.process` records it and gates nothing.

## Known limits

A merge we make ourselves from High Res frames (an HDR or a panorama,
written as a DNG) is read back at one pixel a photosite, since its file
does not carry its sources' scale, and so renders its Defringe and a
fixed sharpen radius weaker than its sources do.

A fringe wider than Radius 5 reaches stays partly on any frame: on the
same pair, a trunk's fringe about 8 pixels wide kept 61% at the single
frame's Radius 5. That is the slider's range, not the merge's scale.
