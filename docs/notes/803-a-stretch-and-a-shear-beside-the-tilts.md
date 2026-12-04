# §803. A stretch and a shear beside the tilts (2026-12-02)

Discussion 149, and what issue 309 left open. A strong vertical
correction leaves a tower too tall for the building under it, and
there was nothing to take that back with. And a Lightroom Transform is
eight numbers where our plane had six (a turn, two tilts, and the
crop's place and size): the two missing were a stretch of one axis and
a shear, so its import could only fit the nearest of ours
(`789-carrying-lightrooms-transform.md`).

## The decision

PERSPECTIVE gains two sliders under Vertical and Horizontal.

- **Stretch**, percent, ±140. Positive makes the picture that much
  wider, negative that much taller. The range is what Lightroom's
  Transform asks: one of its tilt sliders at its end stretches the
  picture by up to 131 percent, and the strongest Transform in the
  Lightroom test catalog by 138. Not "Aspect": the Crop section
  has that word for the crop's ratio.
- **Shear**, degrees, ±20. Each axis leans toward the other by the
  angle, so the picture is drawn out along one diagonal and in along
  the other, as darktable's shear does it. Positive draws out the top
  right and the bottom left.

They are `Geometry::stretch` and `Geometry::shear`. Like the tilts
they are the frame's own: a paste, a sync, and a preset never carry
them, a crop laid onto a frame leaves that frame's, and a RawTherapee
profile keeps them.

## The map

The two are one symmetric matrix `A`, `Geometry::skew`: `[[ax, c],
[c, ay]]`, where the stretched axis has `1 / (1 + s)` and the other
one, and `c` is the shear's tangent. It acts on the plane point first,
about the plane's center; the perspective and the turns follow as §49
has them:

    source = M · (A r) / (1 + k · A r)

which is `(M A) · r / (1 + (A k) · r)`. So `Geometry::matrix` gives
`M A` and `Geometry::perspective` gives `A k`, and everything that
takes those two is as it was: `to_source`, `fits`, the CPU resampler,
and the shader, which is handed the same two uniforms. With neither
set both return what they returned before, to the bit.

Why this shape and this place:

- **The tilts stay.** `A` acts before the perspective, so a stretch
  sends the plane's vertical to itself and the vanishing point the
  tilt put at infinity stays there: a line stood up stays up. After
  the perspective, a stretch would move it.
- **Quarter turns and mirrors stay exact.** The plane turned a quarter
  has `A` with its diagonal swapped and its corner negated, which is
  a stretch of the other sign and a shear of the other sign; mirrored,
  the shear's sign alone. `turned` and `flipped` do that and leave the
  Angle alone. A shear of one axis only (`[[1, c], [0, 1]]`) turned a
  quarter is no shear of that kind: it would need a new Angle and a
  new stretch at every quarter turn.
- **Nothing is minified for a stretch.** The stretched axis reads
  less of the source and the other all it did, never one more and one
  less.
- **The plane keeps the source's size.** The picture is stretched
  within it and reaches past it along the stretch, as a keystone's
  near side does and as Lightroom's canvas has it. So `plane_size`,
  the frame's size, the crop's fractions, and what Original means are
  untouched. With no crop a stretched frame is still the whole plane.
- **It is the rest of a homography.** A turn times a symmetric matrix
  is the polar form of any matrix that does not mirror, and it is
  unique: with the tilts and the crop, one setting for each
  transform Lightroom keeps, where the fit of the import PR had to
  take the nearest. That import is the next change, not this one.

## What followed

- **The inverse.** `M` is orthogonal and was undone by its transpose
  in three places: `to_plane`, `plane_jacobian`, and the divisor in
  `bounds`. They take `Geometry::unmatrix`, the transpose after `A`
  undone.
- **The largest fit.** Unturned it landed on the source's own edges
  exactly. Under a shear there are none square to the plane, and it
  is the bisected fit; under a stretch alone they are the plane's
  pushed out by the stretch.
- **Level.** A line's angle on the screen is no longer its angle
  under the turn. `leveled_by` takes the line and the axis it should
  lie along through `A` and turns by what is between them there.
- **The guide.** The vanishing point of the plane's vertical is now
  `M · a / (k · a)` for `a = A (0, 1)`. So the turn is the one that
  puts the point along `a`, and `k · a` is `|a|²` over `a` dotted
  with the point untwisted. A shear leans `a` into the other axis, so
  that axis's tilt comes into the answer: it is held, and the guide
  now reads it, the stretch, and the shear from the geometry it is
  called on. With none of those it is §75's solve.
- **A crop laid.** A frame with a stretch or a shear keeps its own
  angle, as a keystoned one does (§782).
- **A radial's outline.** It was drawn with its two radii as the
  ellipse's axes, which they are only while they stay square on the
  view. It is now the ellipse the two are conjugate radii of, which
  runs through all four handles under a stretch or a shear, and
  through the two it is made from under a keystone.
- **A person's box** is the bounds of its four corners, not of two.

## In the file

Each field is left out of a state at zero and takes a level of its
own (§724): 15 for the stretch, 16 for the shear. A build before them
opens such a file read-only. No state written before them changes its
id.

## Limits

- The brush's and the patch's cursors stay circles, sized by the zoom
  alone, as they are under a keystone.
- Below 1:1 the viewport spreads its taps by the zoom (§576), so the
  shear's short diagonal is sampled a little thin, as a keystone's
  far side is.
- A press off the source is pulled to a point on it that is the
  nearest only where the plane keeps its distances; under a stretch
  or a shear it is near, and on the source.
- A crop cannot reach past the picture to keep what a stretch pushed
  out (the roadmap's crop past the edge).
- A stored crop that stops fitting while a slider moves is not shrunk
  where it is: `effective_crop` shows the largest centered frame of
  the picture's shape in its place, and the stored one again once it
  fits, so the picture jumps at that point. `refit_crop` has done so
  under the Angle and the tilts; a crop off center and against the
  picture's edge, as a Lightroom import lays one, shows it soonest.
  It is left until a crop may reach past the picture, when nothing
  need be refitted.

## Tests

In `geometry.rs`: what each slider does to a point, that a stretch
leaves the tilts' lines standing, the round trip through `to_plane`,
the Jacobian, turns and mirrors point by point, the guide and the
level tool with both in force, and the bounds and the frame over the
sliders' whole range with tilts, turns, and mirrors. The viewport's
own copy of the map (`plane_to_source`, in f64 from the description)
has them, and carries a view's center under random ones. The mask
tests draw a radial under them and find its handles on the outline.
