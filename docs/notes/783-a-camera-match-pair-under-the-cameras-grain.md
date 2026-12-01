# §783. A camera match pair under the camera's grain (2026-12-01)

Discussion 247.

## The cause

The camera match lays the camera's JPEG on our develop of the same
raw and takes the pair when their correlation passes 0.9. A JPEG
with the camera's own grain in it (Fujifilm's Grain Effect) shares
none of that grain with our develop, and a JPEG under a film
simulation's tone curve sits far from a linear develop in the
brights. Each lowers the correlation everywhere at once without
moving its peak: true pairs scored 0.84 to 0.92, and a fit ended
with no look written.

## The decision

The placement is found as before; `register` is untouched, and the
Lightroom and crop measurements that share it measure as they did.
For the camera match alone the score at that placement is taken
again (`register_through_grain`): on encoded luminance, both sides
brought to the develop's scale (2048 wide at most) and blurred, so
grain averages out and the two tone curves lie closer.

On 45 frames from eight makers, against the old score:

| | before | now |
|---|---|---|
| true pairs, lowest (passing) | 0.839 (40) | 0.939 (45) |
| another scene, highest (passing) | 0.910 (1) | 0.894 (0) |
| mirrored, passing | 3 | 0 |

- **Blurring linear luminance does not separate** true from wrong
  (the margin was negative); encoded does, by 0.04.
- **A search on encoded lightness was tried and dropped.** It agreed
  with the linear search on 30 of 45 frames and was no nearer on the
  rest (1.5 against 1.6 pixels left over), and it would have moved
  every placement.
- **A placement at the search's reach is refused.** A blurred score
  forgives a few pixels, and a copy moved 2% of the frame stopped at
  the reach and passed. No true pair lay past 6 of the reach's 15
  pixels. Copies moved 2% passing fell from 39 of 45 to 5; the old
  score passed 29.

The fit's version stays: the fit is as it was, and only which frames
it is given changed. Seven tables refitted from frames that all
passed before came out byte for byte the same.

## What is left

A copy cropped by 12% still passes on 16 of 45 frames, as it did
before (19): its scale is outside the search. A panorama's frames
register about 1% off in scale for the same reason. The fit rejects
no pair on its own.
