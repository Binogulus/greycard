# §795. Find a lens shows its matches (2026-12-03)

Typing in `Find a lens` in the LENS section used to filter the `Lens`
dropdown in the background without opening it or showing anything, so
the dropdown went on showing `From the file` until clicked. Enter only
let go of the field, a `Maker` chosen earlier could hide every match,
and lensfun's alternate `<model lang="en">` names (such as `Viltrox AF
27mm F1.2 PRO` for `AF 27mm f/1.2 XF`) were not searched.

## Changes

- **Live search list.** `panel/lens.slint` shows a short scrollable
  list of matching lenses under `Find a lens` while it has words,
  from `lens-match-labels` and `lens-match-keys`. A click, or Enter,
  takes a lens and clears the words; Down and Up move along the list
  with the keys still in the field, as the keyword completions in
  METADATA do, and Enter takes the row highlighted, the first when
  none. One row is highlighted at most: the pointer moving over a row
  moves the same highlight, and the field losing the keys clears it.
  Only a move to another place counts, and the first the list hears
  after it appears only says where the pointer is, so a list shown,
  rebuilt by a keystroke, or scrolled by Down under a pointer at rest
  leaves the highlight to the keys. Escape
  or the field's own clear button clears the words and leaves the
  lens. With no words the layout is as before.
- **The best few matches, not all.** The list holds 20 matches
  (`LENS_MATCHES_SHOWN` in `panel::assets`). One letter matches about
  a thousand of lensfun's lenses on a body, and a row built for each,
  a keystroke, is work for rows no one reads: on the real database
  the whole of a keystroke fell from 130–200 ms to under 50 ms in a
  debug build. A cap in the dropdown's order alone would hide the
  lens most likely wanted behind twenty database hits for another
  mount, so we rank first (`lens_rank`): the lens the file names,
  then the one chosen, then a name that is the words, then one with a
  word starting with each of them, then one that merely holds them,
  the dropdown's order within each: the lenses the body takes (its
  own mount and those lensfun lets it take, such as EF and T2 on RF),
  then other mounts, then Adobe profiles, as `options_from` sends
  them. More words reach the rest; we add no words to say that more
  matched.
- **Numbers rank whole first.** A number typed that starts or ends
  inside a longer run of digits in a name still matches, but ranks
  below every match where it is whole: "50" lists 50mm, 50-200mm,
  and f/1.50 before 500mm and 150mm, and "10" lists 10mm before
  105mm without ever hiding it, so the list never shrinks to grow
  back as the number is typed. The list and the Lens dropdown share
  one matching, so they find the same lenses; only the list ranks.
- **One reading a keystroke.** `lens_matched` reads every option's
  name, maker, and other names once a keystroke, lowercased together,
  and the Maker row, the Lens row, and the list all share what it
  found.
- **The Maker row is the user's.** When the words match none of the
  chosen `Maker`'s lenses, `panel::assets::show_lens_rows` looks for
  them among every maker's, and the search never writes the `Maker`
  row: a maker on another mount, listed only while words find its
  lenses, stays listed while it is the one shown, so words that drop
  it leave it chosen. Clearing the words on such a maker, which has
  no lens for the body, gives back the maker shown before the search
  began, rather than a Lens row with nothing to pick. A lens of another maker
  taken from the list brings `Maker` to that lens's maker, as picking
  it any other way does; another frame lists its own makers.
- **Lensfun alternate names.** `LensOption` carries `aliases` from
  `lens.models[1..]` in `greycard_engine::lens`, and `lens_listed`
  matches them as well as the label and the maker.
