# §779. A channel too dark to show its shot noise (2026-11-30)

Issue 299.

## The cause

The noise estimate fits a line per color, variance against
level, on the mosaic before white balance. On a night sky the blue
photosites sit in one or two bins beside black, the line has nothing
to slope over, and its slope came back as zero: a channel with read
noise and no shot noise.

The learned denoisers take their input through a variance-stabilizing
transform built from that line, which runs as `2 sqrt(x / a)`. With
`a` at zero it is linear instead, and a star reached the network in
blue at about ten times the value it had in red and green, far past
anything the network was trained on. It answered with colored blobs on
the brightest stars and faint squares around them, the squares being
the reach of its receptive field. The model was not at fault, nor the
tiling, nor a hot pixel: handing blue red's slope made the same tiles
clean.

## The decision

Before white balance every photosite has the one conversion gain, so
the slope belongs to the sensor, not to the color. A channel whose
slope reads under half the block-weighted mean of the other two is
raised to half the mean of the channels above that line.

- A floor, not a switch. Our first form replaced a weak slope with the
  shared one below a threshold; a frame just above it kept a star
  nearly twice out of range and one just below snapped into range, a
  flicker across a burst. Raising to the floor is continuous, and
  bounds the mismatch at a star to sqrt(2).
- Half, because across the 93 raws of our test set the lowest ratio of
  a channel's slope to the others' is 0.515 (median 1.00). No frame of
  that set changes, and a frame whose channels all sit above the floor
  keeps its estimate to the bit.
- The channel's read noise gives back what the raise adds at its own
  mean level, so its variance there stays as measured. Kept whole, the
  shot noise was counted twice there, by 1.65 times on a synthetic
  night frame. It is floored at zero, which near black reads the
  channel a little noisier than measured and costs only smoothing.
- A channel with no bins at all takes the others' whole line.

The estimate also feeds the hot pixel repair, the profiled denoise,
and the dual threshold, so the develop recipe goes from 6 to 7 and
every stored picture is made again once.

## What is not shown

The reporter's export also had saturated streaks beside some stars.
They did not appear here on the CPU or on lavapipe, before or after;
we take them for the same out-of-range input on another card, and
wait on the reporter's word.
