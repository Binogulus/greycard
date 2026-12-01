# §782. A crop on the paste and sync sheets (2026-11-30)

Discussion 59, issues 221 and 282.

## The decision

The paste and sync sheets gain a **Crop** section: the crop's
rectangle, its aspect, and the straighten angle. It starts unchecked
every time a sheet opens and is never remembered, in the sheet, in
the last sync's sections a middle click repeats, or in a preset
file: a crop is one frame's own far more often than a look is, and a
crop laid by a remembered check is laid unseen.

## How a crop is laid

A crop is fractions of the picture as shown, so onto a frame that
faces the scene as the source does it frames the same part at any
size, as Lightroom and darktable paste it. A target that faces the
scene otherwise takes it moved by the difference between the two
frames' real orientations (the camera's tag and the edit's turns and
flips together): a quarter turn turns the rectangle and a held
ratio's way up, a mirror mirrors the rectangle and the angle. The
target's own turns, flips, and keystone stay; they are how that frame
stands and was shot.

- **A held ratio is kept.** Onto a frame of another shape the crop
  keeps its center and its share at that ratio.
- **A keystoned target keeps its own angle.** The keystone acts on
  the leveled picture, so another angle under it would lean the
  verticals it stood up. The rectangle still goes.
- **A crop that does not lie on the target** (its angle leaves less
  of the frame) becomes the largest of its shape about its own
  center. The fit is found at a made-up size whose shorter side is a
  thousand, and under an angle or a keystone it is kept a ten
  thousandth of the short side clear of the edge: found to a hair of
  the edge at one size, it was pixels off the source at another, and
  the develop refitted it about the frame's center. Two reviews found
  that; the test now holds a laid crop at 2000 to 12000 pixels, on
  3:2, 1:20, and 20:1 frames, turned, mirrored, and keystoned.
- **No crop is laid** on a frame whose shape is not known, or where
  none of the least size fits; the log says so. The status line still
  counts such a frame when another section moved on it, since saying
  more needs words we have not chosen.

The clipboard and the checks are taken when Paste is pressed, so a
copy made while frames' shapes are being read changes nothing. The
shapes are read off the window's thread.
