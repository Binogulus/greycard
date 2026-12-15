# §858. Strips and a top bar around the workspace

The first step of the interface rework asked for in discussion 303,
contributed as pull request 529. It is not the final interface: it
moves where the workspace is switched and where a tool is chosen, and
leaves the panels' contents nearly as they were.

## What moved

Three bands, 48 px each, sit around the workspace:

- **The module strip**, on the left: Library and Develop at the top
  (Ctrl+1, Ctrl+2), Settings at the bottom. It replaces the top-left
  Library and Loupe buttons and the left pane's footer buttons.
- **The tool strip**, on the right. In Develop: Edit, Crop, Masks,
  and Retouch, with Info at the bottom. Beside the grid: Info alone.
  In Cull: Cull. It replaces the right panel's tab row and its Cull
  button.
- **The top bar**: the update notice and the Help menu (Keys, User
  guide, Report a problem) on its right.

Clicking the tool that is showing puts the right panel away, and
clicking any tool brings it back, so the strip is also the panel's
fold and the right edge's arrow is gone. A tool whose edit is not at
its defaults has a dot on the strip's outer edge, so a crop or a mask
is seen without opening its tab.

The lightbox and Tab hide the strips and the bar with the panes, so
the picture still fills the window. F6, F7, and F8 put one pane away
and leave them.

## Info

Metadata left Library's left pane and Develop's Edit tab for a place
of its own, Info (I), the same in both. At its top is a card for the
frame in hand: the file name, a short capture time (starred when
shifted), and the exposure, opening to the camera and lens, the
dimensions, the full time, and a paired JPEG. In Develop it stands
where the panel's head was. Beside the grid Info starts closed, so
the grid keeps its width for who never asks.

I was the key that folded the panel's head; it is Info's now, and the
fold is Shift+I.

## Each view's own folds

The grid, Cull, and Develop each remember which of their sidebars are
away, in settings, where one pair of switches served all three. A
settings file from before is read as that pair for every view, but
for Library's Info, which starts closed.

## What it leaves

- With the right edge's arrow gone, §854's setting quiets the left
  panel's arrow and the filmstrip's alone.
- The strips take 96 px of width and the bar 48 px of height from the
  picture at all times but under Tab; the rework's later steps are
  where that is weighed.
