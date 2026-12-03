# §799. A stroke's region in the stroke's own time (2026-12-03)

Issue 310.

## What we measured

A tester's logs on an 8 GB laptop card, 45 MP frames: a Generate over a
tall object sat about five minutes with nothing said, then was refused
for the card's memory. Most of the wait was `Patch::region`. It measured
every pixel of a stroke's box against every segment of the stroke, and
a stroke takes a point every 16 pixels at that size, so a scribble down
a tall object, a box of some 2000 by 6000 and 4000 segments, is 48
billion distances: 154 s on one core. A develop asked for the region at
least twice (the fills counted ahead, and the retouch's own pass), kept
none of it, and a Generate walks twice. Opening a frame that already
had such a stroke stalled too.

The refusal came last for no reason. A window whose long side is past
2048 runs at 1024 alone (512 would take it down past the remove's
factor), and 1024's cold need, 7.1 GiB, is past what the card ever
offers this process, 7.01. That was knowable from the window's size and
the card's budget; it was found inside the second walk's ask of the
card, and said as "Needs 7.1 GiB VRAM, 6.2 available", a free figure
read with the window's pictures back up, as if freeing memory would
help.

## The region

Each segment is measured only over its own capsule's box: the segment
grown by the ring's reach and a margin. Past that box a segment is
further from a pixel than the ring, and a pixel that far from its
nearest segment has no cover and no ring however far it is, so leaving
the segment out there changes nothing. The cost is the stroke's length
times its width squared over its point spacing, not its box times its
points. We keep the least of the squared distances and take the root
last: the root is correctly rounded and never decreasing, so the root
of the least is the least of the roots, bit for bit, and a least over
any order is the same least. The margin is two pixels and a few ulps of
the farthest point, so rounding never brings a skipped segment inside
the ring, even for a point thousands of widths off the picture. Rows go
a band of 64 at a time, the buffer as wide as the band's segments
reach, so a long diagonal stroke holds a strip, not its whole window.

The old function stays in the tests as the reference. Four hundred
random patches (one to three strokes, self-crossing, points repeated,
segments of no length, strokes leaving the picture, radii from a pixel
to a third of the width, feathers of 0, 1, and between) and a set of
named shapes give the same window and the same cover and ring to the
bit.

The tester's stroke, rebuilt (a zigzag down a 2229 by 6227 window on a
45 MP frame, 4000 segments, a 66 px radius), takes 0.23 s in a release
build on one core; the old function, timed on a fifth of it and scaled,
about 141 s, which agrees with the 154 s logged. The crate does not use
rayon, and at a quarter second it needs none.

## Worked out once

A region is kept by its patch's shape (feather, each stroke's radius and
points, as bits) and the picture's size, shared as an `Arc`, so the
counted fills, the retouch pass, the masks' rasters, the crop's hidden
pixels, the fills on disk, and both walks of a Generate read the one.
Two patches of one shape share theirs whatever their ids or seeds. What
is kept is bounded at 256 MiB and 64 regions, the least recently asked
going first; one larger than the bound is not kept, and is worked out
again at every ask (a quarter second at the issue's size). An edit that
moves a stroke has a new key, and its old region ages out. Opening a
frame lets every region go: the memory policy of §421 is the card's,
and nothing else gives back host memory under pressure, so leaving the
frame is the point at which the regions are of no more use. A region
slower than a tenth of a second keeps its seconds beside it, and the
develop's line names it once, whichever thread worked it out.

## Refused before the walk

A removal is judged from its window before anything runs: the least
size it may run at (its own, or 512 where the remove may take it down
to that), that size's cold need, and the least of the card's whole and
the most it has offered this process, the free figure read first so that
most is the best the card has shown: a first reading taken while a
browser held some of the card must not refuse for good. When in doubt
the fill may fit and the card's ask decides. Past it, the fill is too large for
this card whatever is freed, and it is refused at once with
`NoFill::TooLarge`, never counted as a fill ahead, so the first
develop's landing says it. The window says the fill is too large for
this card and to use Patch, with no figure; the log keeps the window,
the size, the need, and the card's memory. A refusal where freeing
memory would help keeps its old words and its free figure. Where the
card's offer is not known (unified memory, or no free figure read yet;
the start's probe reads one) nothing is judged early and the card's ask
decides, as before.

## Said, not fallen back on quietly

A Best or Fast fill whose window is past 4096 is LaMa's, as it was; the
fill now says so on the status line as it starts. The first develop of
a Generate logs each fill's window, its engine, and the size it will
run at; the fill round logs its start. From the landing of the first
develop until the fill is made or refused, the status line says the
fill model is at work: the window's line had been empty while the
round's walk came to the fill, with the bar shown and no words beside
it.
