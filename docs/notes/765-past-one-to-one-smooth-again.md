# §765. Past 1:1, smooth again, and a stand-in at its own size (2026-11-28)

0.13.0 drew every zoom past 100% as blocks, one a picture pixel
(issue 180), and a tester went back to 0.12 over it. Two things were
wrong with it, and a third beside it.

**Blocks at a fraction are uneven.** The wheel steps by 1.25, so most
zooms past 1:1 are fractions. At 125% a picture pixel is one screen
pixel wide three times and two the fourth: a beat across the whole
picture that reads as damage, and shows the picture less truly than
smoothing does. Past 1:1 is smooth again, as 0.12 drew it: the same
sampler, the same placement, under a turn, a flip, a crop, and a
keystone.

**Blocks are a choice, at whole zooms.** **Show actual pixels at 200%
and above** (Settings, off) draws blocks where every picture pixel
covers the same whole number of screen pixels: 200%, 300%, 400%,
counted in the screen's own pixels, so at any scale. Between them the
picture is smooth with the switch on. So that the wheel reaches
them, with the switch on a step in past 160% goes to 200% and then
to each whole zoom, and out the same way; a pinch stays free. The
renderer decides (`magnify::blocked`), so no caller can ask for
uneven blocks.

**The camera's picture standing in was blown up.** Since 0.13.0 the
camera's JPEG, 1024 to 1620 pixels, stands in at the frame's size
while the raw develops. At 100% that is several times its size, JPEG
blocks and all, with no edit and no mask in it, and on a slow machine
it stayed up long enough to be taken for the develop. It is now drawn
no larger than its own pixels or the fit, whichever is larger, always
smooth. The zoom chosen is kept beneath it: a click or a wheel step
is placed by the level chosen, so the develop lands at that zoom with
the point aimed at under the cursor. A wheel step out goes from what
is drawn, so it shows at once.

**A late develop is said in the log.** When the open frame's develop
has not landed ten seconds after it was asked, one line says the
frame's size and what the worker is on, once a wait and a frame.

**Left.** The edit's own small copy standing in is smooth but not
held to its size. The zoom's readout shows the level chosen while a
stand-in is drawn under it.
