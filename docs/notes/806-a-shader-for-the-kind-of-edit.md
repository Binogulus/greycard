# §806. A shader for the kind of edit (2026-12-04)

Issue 372, after §801: on an Iris Xe every slider stayed slow a minute
after the open, so the background work §801 moved aside was not the
main cause there. What is left is the live frame itself. Its shader
carries every part an edit can use, and a frame pays for parts it
never enters: on lavapipe, the mask code alone costs a default edit
up to 2.9 ms at 1:1, likely for its indexed weights.

## What we did

- **A variant per kind of edit.** `viewport.wgsl` marks its parts with
  `// #if NAME` and `// #endif` comment lines: MASKS, OKLAB, BW, SHADE,
  LOOK, AGX, PROFILE, GAMUT, OSHARP, GRAIN. `Params::features` sets a
  bit wherever the shader's own test of the same values could enter
  the part, and `variants::specialize` composes the source without
  the rest. The file as it stands is the full shader, token for
  token: the reference, and the fallback.
- **Not WGSL overrides.** wgpu resolves them on every backend, but
  naga 30.0.2 folds only the expression: an `if` on a resolved
  constant keeps both arms (`back/pipeline_constants.rs`), and the
  SPIR-V writer emits the branch either way. Whether the code went
  would be each driver's choice.
- **Built behind the frame.** The window asks for a variant
  (`VariantBuild::Behind`); it is compiled on a thread, one at a time,
  and the full shader draws until it is ready and for any variant the
  device refuses. Six are kept, the least recently asked for dropped;
  a late build never puts out one used since. A slider crossing zero
  flips between two kept variants. The renderer joins a build in
  flight when it is dropped.

## Verified

- Every one of the 1,024 combinations parses and validates.
- In the viewport's tests the renderer runs `Checked`: every draw
  through a variant is drawn by the full shader as well and compared
  byte for byte, at each read-back and on drop. That holds the whole
  GPU-against-CPU suite, and new cases for the mask overlay, the scope
  taps, the layers, tiles, and the camera JPEG. 163 pass on lavapipe
  and on an RTX 5070 Ti.
  Both give the same bytes. Mesa 25.2's lavapipe, on GitHub's runner,
  compiles a variant and the full shader apart on a few bytes of a
  frame, so the comparison allows a byte one level and one byte in a
  hundred.
- A default edit's frame on lavapipe at 1:1: 6.2 to 7.4 ms before, 4.6
  to 5.4 ms after. At fit the gain is within the noise.

## What it leaves

Whether this is what an Iris Xe was slow on is not known: lavapipe
cannot say, and §801's log line after a drag will, from the reporter's
machine. The gamut op costs 0.2 to 0.35 ms on the measured frame, with
99% of pixels leaving at its early out, so a quicker reach is not worth
a tolerance on this evidence. The greycard-ui tests draw with variants
off: the same picture whatever the timing.
