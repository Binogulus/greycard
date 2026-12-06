# §823. Fujifilm D-Range Priority lift and camera-match grouping (2026-12-06)

When Fujifilm's D-Range Priority is on, the camera omits
`DynamicRangeSetting` (`0x1402`), `DevelopmentDynamicRange` (`0x1403`),
and `AutoDynamicRange` (`0x140b`), writing `DRangePriority` (`0x1443`)
with `DRangePriorityAuto` (`0x1445`) for Auto (`0`) or
`DRangePriorityFixed` (`0x1444`) for Fixed (`1`), each set to `1`
(Weak) or `2` (Strong). It also forces `HighlightTone` and
`ShadowTone` to `0`.

Previously, `fujifilm_lift` returned `None` when `0x1402`/`0x1403` were
absent (so Priority Strong opened two stops dark) and
`fujifilm_from_note` emitted `Adaptive::unknown("Dynamic Range")`,
ungrouping Priority frames completely.

## The rule

Measured on seven same-scene X-H2 `.RAF` frames at F9, 0 EV:

- `0x1443` wins when present.
- `0x1443 = 0` (Auto) reads `0x1445`; `0x1443 = 1` (Fixed) reads
  `0x1444`. `1` (Weak) gives `+1.0` stop (matching DR200) and `2`
  (Strong) gives `+2.0` stops (matching DR400).
- Known Priority frames get their own camera-match group
  (`<Simulation> D-Range Priority Weak` or `Strong`) since D-Range
  Priority applies its own tone curve on top of the simulation.
- Any unrecognized mode or level value falls back to the plain
  Dynamic Range tags, as before, and is logged.
- Library schema bumps from 25 to 26, clearing `lift` and `style_read`
  on `.raf` rows so already-indexed Fujifilm frames pick up the new
  lift and group on the next pass without rehashing.
