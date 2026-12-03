# Live search results and alias matching in the lens picker

Typing in `Find a lens` in the LENS section previously filtered the
`Lens` dropdown in the background without opening it or giving any
visual feedback, so the dropdown continued to show `From the file`
until clicked. Pressing Enter only unfocused the box, a prior `Maker`
selection could silently hide every match, and lensfun's alternate
`<model lang="en">` names (such as `Viltrox AF 27mm F1.2 PRO` for
`AF 27mm f/1.2 XF`) were not searched.

## Changes

- **Live search list.** `panel/lens.slint` displays a compact
  scrollable list of matching lenses directly under `Find a lens` while
  the filter is non-empty, backed by `lens-match-labels` and
  `lens-match-keys`. Clicking a row or pressing Enter picks the lens
  and clears the filter; Escape or the inline clear button clears the
  filter without changing the selection. When empty, the layout is
  unchanged.
- **Smart Maker widening.** In `panel::assets::show_lens_rows`, when
  `Find a lens` is non-empty and the chosen `Maker` matches nothing
  while `All` has matches, `Maker` widens to `All` so a previous maker
  selection does not silently hide search hits.
- **Lensfun alternate names.** `LensOption` carries `aliases`
  populated from `lens.models[1..]` in `greycard_engine::lens`, and
  `lens_listed` matches against `aliases` alongside the primary label
  and maker.

## Verified

- `panel::assets` tests (45 passed), including
  `find_a_lens_matches_aliases_widens_maker_and_fills_live_matches`.
- `greycard-engine` lens tests.
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`.
