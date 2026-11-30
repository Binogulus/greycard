# §773. Text on the pixel grid (2026-11-29)

Since 0.13.0, testers on Windows saw small labels with a stroke
missing ("Charcoal" without the top of its h) and words whose letters
sat at uneven heights; a larger Scale moved the fault to other labels
without curing it (issue 271).

**The cause is a half-pixel origin.** 0.13.0 moved to Slint 1.19 and
dropped our forks (§715). Slint 1.18 rounded the canvas translation
around every run of glyphs. Slint 1.19 rounds the origin plus the
text's alignment anchor instead, and for centered text the anchor is
half the box. So a centered label in a box an odd number of physical
pixels across is drawn from a half-pixel origin. femtovg draws glyphs
as quads from an atlas sampled with nearest, each quad placed at a
whole pixel of the canvas's own space; from a half-pixel origin every
sample then falls on a texel edge, and which way the GPU rounds there
decides, glyph by glyph, whether a row or column is dropped or
doubled. Nothing in this is Windows' own: we reproduced both faults on
Linux through the same renderer on lavapipe. Windows meets it more
because 125% and 150% display scales are common there and Segoe UI's
metrics land on the odd sizes.

**The fix draws a run from a whole pixel.** `draw_glyph_run` sets the
canvas to the rounded translation and adds the leftover fraction to
each glyph's position, so femtovg's own snap is to device pixels and
the subpixel x of each glyph is kept. Only a pure translation is
treated so; text under a rotation or a scale is drawn as before.
Underlines, which Slint already snapped, now agree with their glyphs.

**It is a patched copy of one Slint crate.** The function is inside
`i-slint-renderer-femtovg`, and no setting or hook reaches it, so we
carry that crate at 1.19.0 under `vendor/`, byte for byte the
published one but for this function and a notice in its file's header,
patched in through `[patch.crates-io]`. We dropped two forks this month
and take this one back knowingly: malformed text on one platform
is not something to wait a release cycle on. Slint pins the crate at
exactly 1.19.0, so a Slint update would leave the patch unused with
only a warning; `text_pixel_grid`, a test that draws labels through
the renderer at three scales and checks that a word's letters sit
level, fails then, on Linux at least, where the two fonts it finds
make the fault show.

**Not yet seen fixed on Windows.** The fix was made and checked on
Linux. `GREYCARD_TEXT_SNAP=0` draws as Slint 1.19 does, so one Windows
build can show both; it goes once a Windows machine has confirmed the
fix. The copy goes when Slint takes the fix upstream.
