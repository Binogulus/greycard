# §834. The grid header's filter bar wraps (2026-12-06)

At 1280 wide and 90% with the left pane open, the filter bar's color
labels were gone: the chips sat in one clipping box beside a search
field that would not shrink, and the last chips were the ones cut
(pixls, 2026-12-06).

The bar's top row now flows. The field gives up width first, down to
96 px; then the next piece that does not fit goes down a line: the
stars, the flags, the labels, the field with its count, the buttons.
A group moves whole, and splits only when it is wider than the bar.
The header grows a line at a time, and Clear and Sort, which ran off
the window at its least width, stay on it. The CULLING panel's bar is
as it was.

A header that changes height with its counts brought three rules:

- A change in the sheet's height alone holds the scroll, moved by the
  header's change so the cells stay where they are on screen. It used
  to lay the sheet out from the top and reveal the selection, which
  would have thrown a wheeled-away view back at every flag near a
  wrap point. A sheet at its top stays at its top. Width and tile
  size still lay out afresh.
- A count is as wide as its digits at the widest digit's width, the
  "N of M" too, so a wrap point moves only when a count gains or
  loses a digit, never as a search narrows the count.
- The bar's line count reaches the header after the sheet's first
  layout, since Slint builds the chips after the sheet. A sheet just
  laid out and not moved since lays out once more, so the grid opened
  at a wrapping width asks for its frames twice; the second ask
  costs about a wheel tick.

At 1500 wide with the left pane open and four-digit counts, the field
sits on a second line. Nothing short of moving the count or the
buttons to the header's first row keeps that on one.
