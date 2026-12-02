# §786. The window lends its pictures to a removal (2026-12-01)

Issue 310.

On an 8 GB card a generative removal was refused for about 0.1 GiB.
The window's own full-size pictures sat on the card, and the line
blamed another program.

## The loan

A removal asked for in the window, short after everything else was
given back, asks the window to lend. The window reads its picture back
to memory, exactly, and shows a stand-in of at most 2560 a side. Every
control stays live on it. The Original's kept pictures are let go for
good and developed again when next shown.

One loan spans a run of removals on a frame. It ends when the run
does, at the next job that is no fill, at a frame switch, at quit, or
at a panic: the pictures always come back. Every wait between the
worker and the window is bounded at 5 s, and a lend that frees nothing
or too little ends at once.

While lent, each fill's picture reaches the window from memory, so
nothing frame-sized of ours is on the card when the next removal
measures it. A screenshot or a snapshot waits until the picture is
back.

An export does not lend. It waits and lets go as before.

## The line

Free memory plus what other programs could hold (the card less our
budget) is compared with the need. Where that would cover it, the line
stays "another program may be using it". Where it would not, we say
so: "Needs {need} GiB VRAM, {have} free; greycard holds the rest. Use
Patch." A budget or a card size we do not know keeps the old line.

## What it costs, and where

Only a card that would otherwise refuse enters any of this. A card
with room, a Mac, and a CPU-only run never do.

- At 45 MP the stand-in is reduced four times, so 1:1 is soft for the
  length of the run and sharp again at its end. Peaking, the scopes,
  and a range mask's sample read the stand-in meanwhile.
- A slider moved or a stroke painted during a run takes the pictures
  back and lends them again, a full-size upload and read-back on the
  window's thread each time.

## Not measured

We have no 8 GB card. Whether the driver's free figure drops at once
when a texture goes, whether the lend covers the shortfall in
practice, and which of the two lines that card shows, wait on the
reporter.
