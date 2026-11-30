# Vendored crates

`i-slint-renderer-femtovg/` is Slint's femtovg renderer, version 1.19.0 from
crates.io, patched in through `[patch.crates-io]` in the root `Cargo.toml`.
It is byte-identical to that release except for `draw_glyph_run` in
`itemrenderer.rs` (and the notice in that file's header).

Why: since Slint 1.19 a centered label in a box of odd physical size is drawn
from a half-pixel origin, and femtovg's nearest-sampled glyph atlas then drops
or doubles rows of each glyph (issue 271). We draw each glyph run from a
whole-pixel origin instead. `crates/greycard-ui/tests/text_pixel_grid.rs`
tests it.

The copy goes when Slint fixes this upstream.
