# §784. The sharpen starts at ten (2026-12-01)

Discussion 264, after §780.

At twenty iterations the capture sharpen lifts fine random texture
(wool, a knit, dry brush) four to five times, and it reads crunchy at
400% on Bayer as on X-Trans. At ten the lift is about three times.
A new edit starts at ten.

## Who keeps twenty

A frame nobody developed gets ten; anything recorded keeps its count.

We first built it the other way, every frame moved to ten under a new
sidecar level, and dropped it: a frame saved by 0.13.0 would have shown
ten here and twenty in 0.13.1 while both could save it, and an export
made by one build would have read as current in the other over a
picture that had changed.

So nothing moves and no level is raised. The count is recorded on the
frame:

- A state that leaves the count out reads as twenty, as every build
  through 0.13 wrote it, and states are still written against that
  default. A recorded state from an earlier build therefore reads,
  renders, and writes back as it did: the same bytes, id, develop key,
  and export record, in both directions.
- A new edit starts at ten and writes its ten. Every build at schema
  10 reads a written count.
- A line with no state of its own starts at ten, whichever build last
  saved the file. A state from before schema 10 that sits at its own
  build's start (twenty) with nothing else is such a line, as §724 has
  it; ten said in such a file was a develop, and is kept.

Presets, copy, paste, and sync carry the count with the Sharpen
section and leave it alone without. A virtual copy keeps its source's.
Reset to Original gives the Original's count, and the current default
where the first state is not a default.

## The first round at a fit view

The worker's quick first round ran 8 iterations before the settle ran
them all: 0.4 of the work at twenty, 0.8 at ten, for a first picture a
fifth sooner and a finished one four fifths later. A round that would
run 0.8 or more of the whole sharpen is not made; the whole runs once.

## Known

- Both ten and twenty count as a default for the edited mark, so a new
  frame set back to twenty, or an old one set to ten, shows no mark
  here and one in 0.13.
- An unedited frame opens at ten here and twenty in 0.13 until it is
  first developed.
- Double-clicking the Iterations slider gives ten; the section's reset
  gives the Original's count.
- An export queue written by 0.13 for a frame with no sidecar, run
  here, is written at twenty and not recorded.
- The command line's `--sharpen-iterations` defaults to ten.
- On the render gate's chart frame ten and twenty render alike; the
  patches frame holds the two new cases, a count left out and a ten.
