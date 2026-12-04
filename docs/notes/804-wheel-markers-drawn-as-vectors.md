# §804. Wheel markers drawn as vectors over a cached backdrop (2026-12-03)

The three Color Grading wheels and the Tint ring drew their marker dot
into the wheel's RGBA bitmap with hard distance cutoffs (`d < dot`,
`d < dot * 1.5`) and no anti-aliasing. At `WHEEL_SMALL = 96` the dot was
3 px in radius with a 1.5 px rim, so upscaling on a HiDPI display made
it visibly pixelated. Every drag or slider move also re-rasterized the
entire Oklab hue circle on the CPU.

## The split

- **Vector marker.** `WheelMarker` in `panel/color.slint` draws the dot
  as a native Slint `Rectangle` positioned from `wheel_marker`
  (`WheelPoint`, 0 to 1 across and down) over `wheel::place`, keeping
  the former white dot (radius `width / 32`). Its rim is a dark
  `#141414` disc under the white, `width / 64` wide in whole device
  pixels and two at the least, so no renderer thins it to a hairline.
  It renders at native display resolution at any scale factor. With
  the section switched off only the white dims and the rim stays: a
  border round a white fill blended into the wheel there.
- **Guide lines underneath.** `WheelMarker` sits above `WheelGuideLines`
  in `GradeWheel` and `TintSection`, so `wheel_guide` and `WheelGuide`
  no longer compute or carry a marker gap: Shift draws one unbroken ray
  from center to rim (`(x0, y0)` to `(x1, y1)`), and Ctrl draws a
  centered `Rectangle` circle sized `2 * r * width + 1px` so its inner
  1 px border centers on radius `r`.
- **Physical-pixel cached backdrop.** `CurveEditor::resized` reports
  each wheel's physical pixel width (logical width times the window's
  scale factor) via `wheel-resized`. `hue_circle_backdrop` rasterizes
  the static Oklab disc at that exact physical pixel width and caches
  it by size, so 1x edges stay smooth with no downscaling and 2x stays
  crisp. The cache holds only the three sizes laid out now (the row,
  the enlarged wheel, the ring). A drag of the panel's edge reports a
  width at every pixel, so the backdrops are redrawn once the width
  has stood still for 150 ms, the last ones shown scaled meanwhile.
  Moving a wheel or slider updates only the marker coordinates
  and does no pixel work. `GREYCARD_UI_WHEEL` dumps the backdrop
  (without the marker) once per newly rasterized size.

## Verified

- `panel::color` unit tests, including
  `the_vector_marker_matches_the_former_raster_dot_position_at_every_size`
  and `the_guide_is_the_held_hues_line_or_the_held_amounts_circle`.
- Visual snapshots via `capture_the_wheel_guides` at 1x and 2x scale in
  Charcoal and Light themes, covering both Shift (ray) and Ctrl (circle)
  holds on the grading wheels and the tint ring.
