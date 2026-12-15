# §844. A crop past the picture's edge

*2026-12-09*

Discussion 149 asked for a crop that may reach past the picture after a
turn or a perspective, as darktable allows, where ours was always drawn
in to what the picture covers. Pull request 384 builds it as one switch
in the Crop section, **Past the edge**, off by default and kept for
each frame.

## What the switch does

Off, every path is the code it was: the crop is held on the picture,
and an edit made before renders as it did, byte for byte. So the
process version stays where it is.

On, Angle and the perspective sliders leave the crop where it is, and
the crop may be dragged past the picture. Where it is past, the edge is
marked red, in crop mode and out of it. Turning the switch off draws
the crop in about its own center; turning it on again returns the crop
it had.

What the picture does not cover is black, opaque, in every format: the
window, an export, and a thumbnail agree. The edge between picture and
black is blended in linear light, the same in the export and in the
viewport's shader. The histogram, the scopes, and the clipping lamps
weigh a pixel by the share of it the picture covers, so the black
counts for nothing.

## In the sidecar

One field, `geometry.past_edge`, written only when it is on, at a
schema level of its own (18). A build before it opens such a frame
read-only and draws the crop in. Paste, Sync, and a preset's Crop
section carry the switch with the crop.

## From Lightroom

Lightroom lets a crop past the edge unless its Constrain to Warp is
on. An import turns our switch on where Lightroom's crop is past the
picture by more than a pixel and a half, and where a Transform has no
crop, so the frame arrives as Lightroom had it and not drawn in. The
import's report counts those frames, on a catalog's sheet and on a card
import's line, so black corners on an imported frame are explained.

## Left for later

A fill for the empty corners, made from the picture, is on the roadmap:
black is what the switch gives until then. No alpha is written where a
format could hold it. The crop remembered for off-then-on is the
panel's and not the frame's.
