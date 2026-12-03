# §801. Background work stands aside for a drag (2026-12-03)

Issue 372: on an integrated card every slider was smooth in 0.12.0 and
slow in 0.13.

## What a drag looked like to the worker

A slider's live preview is the window's own draw; the worker is asked
for nothing until the slider rests. Everything in the background
measured its quiet from the worker's requests alone, so a drag was
idle time: a neighbor's prefetch ran its stages on the card, a save's
pictures were read back from it, and the thumbnails' pool developed
other frames, all under the pointer. 0.13's process and recipe changes
made more of that work due right after an open. On a card the window
and the worker share, the slider waits its turn.

## The rule

The window says when it is at work. Every slider move, and every drag
that draws (a crop handle, a curve point, a picker, a brush stroke, a
patch, a pan, a zoom), touches one clock in the worker, and background
work reads it:

- A prefetch gives way at its next stage and a new one waits for the
  quiet. Past its demosaic, with only cheap stages left, it finishes
  for the window, since throwing the base away costs more than the
  tail; for a real request it gives way at once as before.
- A save's pictures of the open frame wait until the editor has been
  quiet 800 ms. A frame switch, a queued develop, or a stop takes them
  at once; a save of another frame passes one that waits, and a save
  not yet due no longer stops a prefetch.
- A reduced develop of another frame gives way and is asked again; it
  holds nothing while it waits. Each give-way doubles the quiet it
  waits for, up to eight times, and one made resets it, so short
  pauses do not each start work the next move throws away.

A touch is a time, not a flag: a drag that ends with no release leaves
nothing held.

## What it measured

On lavapipe, a six-second Exposure drag at 2250x1200 beside a prefetch
and a save: no save landed during the drag in any of four runs, where
each of four had one before; the 95th percentile frame went from 23 to 26
ms to 12 to 29 ms. The gain in frame times is modest there, where the
device is the processor and any work at all slows a frame.

The log gains a line at each drag's end, with the moves, the frames
drawn, and the median and worst render time, so the next report of
this kind carries its own answer.

## What it leaves

0.13's live frame itself costs about 1.4 times 0.12's on lavapipe
(1.18 to 1.68 ms on a default edit). Measured with each addition put
back in turn: the gamut op is a little over half of it, paid by pixels
out of gamut or above white; a quarter follows the look's code though
a default edit never runs it, which reads as the size of the compiled
shader; the rest is not attributed. Nothing there can be skipped with
the picture bit for bit the same. Whether this or the background work
was the larger part on the reporter's card is not known; the roadmap
holds what follows from each answer.
