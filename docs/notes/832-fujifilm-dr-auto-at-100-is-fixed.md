# §832. Fujifilm DR Auto at 100% is fixed (2026-12-06)

When Fujifilm's Dynamic Range is set to Auto (`DynamicRangeSetting`
`0x1402 = 0`), the camera omits `DevelopmentDynamicRange` (`0x1403`)
and writes the level it chose into `AutoDynamicRange` (`0x140b`: `100`,
`200`, or `400`).

Previously, `fujifilm_lift` already read `0x140b` (returning `0.0`
stops at `100`), but `fujifilm_from_note` marked every `0x1402 = 0`
frame as `Adaptive::known("Dynamic Range", true)`. Because DR Auto is
the default on many Fujifilm bodies, frames where the camera chose
`100%` — with no underexposure and no highlight-protection tone curve
— were excluded from fixed Camera Match fitting.

## The rule

Verified on X-H2, X-Pro2, and X-Pro1 `.RAF` files:

- When `DynamicRangeSetting` (`0x1402`) is `0` (Auto) and
  `AutoDynamicRange` (`0x140b`) is `100`, `Dynamic Range` is
  `Adaptive::known("Dynamic Range", false)`, so the frame is fixed
  (provided Highlight/Shadow Tone are `0` and D-Range Priority is off)
  and joins its film simulation's Camera Match group as a fixed frame.
- When `0x1402 = 0` and `0x140b` is `200`, `400`, absent, or
  unrecognized, `Dynamic Range` stays `Adaptive::known("Dynamic Range", true)`
  (not fixed, still keeping its simulation group key).
- Library schema bumps from 26 to 27, resetting `style_read = 0` on
  `.raf` rows with `style_fixed = 0` so already-indexed Fujifilm DR Auto
  100% frames are marked fixed on the next pass without touching `lift`
  or re-reading already-fixed rows.
