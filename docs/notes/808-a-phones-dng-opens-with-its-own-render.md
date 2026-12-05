# §808. A phone's DNG opens with its own render (2026-12-04)

Issue 284: an iPhone ProRAW opened 2.7 to 3.2 EV under the phone's
own JPEG. The file is not underexposed. It carries the phone's tone
rendering as data, and we read none of it: a `BaselineExposure`, a
`ProfileGainTableMap` (the phone's local tone mapping, a grid of gain
curves over the frame), and a `ProfileToneCurve`.

## What we did

- **The map, on the CPU.** `core::gain_table` parses tag 52525 and
  `ProfileGainTableMap2`, the newer one winning, with bounds checked,
  2^24 entries at most, and gains capped at ten stops so no product
  leaves the floats. `develop::gain_table` applies it in the finish,
  after the profile's hue map and before its look table, the pixel
  read at the file's own exposure: the order and the weights rawler's
  reference uses. It runs before the turn, the crop, and the warps,
  so the gains move with the pixels. The stage is CPU in the window
  and the export alike, so the two agree and §806's shader variants
  are untouched.
- **The file's curve.** With the map on, the display curve is the
  file's `ProfileToneCurve`, a negative Exposure ramped as rawler
  ramps it.
- **A typed start.** An edit holds `own_render: Option<bool>`, outside
  every section. `None` is a file with no render or an edit made
  before this; such an edit develops as it did. A frame's start
  (`FrameStart { lift, own_render }`) sets `Some(true)` where the
  file offers a render: a new frame, Reset, a version from the
  Original, and an import from Lightroom or RawTherapee, whose edit
  was made over the same map. Off is `Some(false)`, an edit like any
  other, with its mark and its thumbnail. No preset, paste, or sync
  carries it. The library's schema 25 keeps it in its own column and
  reads schema 24's DNG rows once more; a sidecar holding it is
  level 17.
- **The switch** is **Profile tone curve** under the file's own
  profile. No new words.
- **The models** see the frame as the window shows it, and a mask's
  key takes the render in, so only frames with it on are made again.

## Measured

Against the phone's own JPEG, four ProRAW frames, brightness and
ΔE00, before and after: -3.08 EV and 6.1 to +0.13 and 1.0; -3.19 and
4.9 to +0.03 and 0.9; -2.85 and 3.9 to +0.12 and 1.7; -2.69 and 12.5
to +0.05 and 1.3. An iPhone 12 Pro frame against its preview: +0.38
EV and 7.5 to +0.06 and 2.4. The GPU finish is the CPU's within half
a level, on lavapipe and on a 5070 Ti.

Three Pixel 9 frames come closer in brightness (-0.9, -1.5, and +0.1
EV to about -0.3) and stay 9 to 13 ΔE00 from their previews: the
profile's look table is still not applied, so their color is ours.

## Left

- The embedded profile's hue map and look table (§639).
- A 48 MP ProRAW and a JPEG XL one are unseen.
- Depth's fill pixels are laid in under the map over a depth picture
  made without it.
