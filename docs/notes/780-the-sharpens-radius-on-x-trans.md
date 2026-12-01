# §780. The sharpen's radius on X-Trans (2026-11-30)

Discussion 264.

The capture sharpen deconvolves by a radius it measures from the
mosaic. The measurement was written for Bayer, and an X-Trans frame
took a fixed 0.75 (§322). A tester's fine texture
came out crunchy at 400%, and we had guessed at two causes: a maze
from the demosaic, and that radius.

## What the files showed

On four real frames the maze is real but small and only in flat
areas; in texture an X-Trans frame and a Bayer one read alike. The
sharpen makes the crunch, and the radius is a small part of it: a
measurement reads 0.65 to 0.70 on those frames where the fallback
gave 0.75, which cuts the gain on fine texture by 4 to 12%.

## The measurement

`measure_radius_xtrans` reads pairs of greens that touch on a
diagonal, found from the frame's own pattern, so any origin or crop
serves. Those pairs sit sqrt(2) apart, as Bayer's do, and the
statistic and its calibration are Bayer's unchanged, with its guards
against a clipped or a hot site. The guard reads greens alone, as
Bayer's does: red and blue carry their own gains past green's clip.

- One scene mosaicked both ways reads within 5% at three blurs, and a
  Bayer frame's radius is the same to the bit as before.
- Nine real frames read 0.57 to 0.78. RawTherapee's own X-Trans
  reading is lower on four of them (0.57 to 0.64) where both agree on
  Bayer; we kept the one that agrees with our Bayer reading.
- A flat, dark, or clipped frame keeps 0.75.
- It costs 5 to 9 ms a frame. The GPU sharpen takes the host's
  radius and measures nothing.

The develop recipe stays at 7, which no release has carried.

## What is left

The strength, not the radius, is what a viewer sees: at 20
iterations fine random texture (wool, a knit, dry brush) is
amplified four to five times on either mosaic, and reads crunchy on
both. That default is a decision of its own.
