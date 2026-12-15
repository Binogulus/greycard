# §863. The Original beside the edit

Issue 339 asked for the edit and the frame as it was on screen
together. The backslash already shows the Original, but in the edit's
place: one picture at a time, and any change turns it back. Y now
shows the two together in Develop, side by side or split by a line
dragged across one picture (Shift+Y), at one zoom and one pan, with
the edit live. It is the first layout of the reference view on the
roadmap; pinning another frame as the reference is not in it.

## Two renderers, laid out by the window

The viewport's renderer holds one picture's state besides its
texture: its tone equalizer's guide, the masks' detail planes, the
look table, the range masks' sample, the black and white's wide mean,
the display tables, and its targets. Drawing the Original through the
same renderer would mean swapping all of that in and out twice a
frame, and a missed one draws the Original with the edit's look.
So the Original goes up on a second renderer, `Renderer::sibling`, on
the same device and queue, which keeps its own of each. It is made
the first time an Original lands, and dropped when the view goes off.

The two pictures are not composed into one texture. Each renderer
draws at the viewport's size, and the window lays them out
(`app.slint`): side by side, the viewport itself takes the right half
and a pane beside it shows the Original at the same size; split, the
Original is drawn over the viewport left of the divider. Everything
the viewport draws over the picture (a crop's box, a mask's handles,
the brush) and every pointer sum (the readout, a click's zoom, a
dropper) stays in the viewport's own coordinates over the edit, as it
is today, and the fit is the half's because the viewport is half as
wide. A composed texture would have the viewport hold two pictures
and every one of those sums say which half it is over.

The Original's pane takes the pan, the wheel, and a click's zoom and
hands them to the viewport's, in its own coordinates: the two are the
same size and show the same part of the frame, so a point in one is
the same point in the other.

## One Original a frame, for Y and the backslash

The Original is the backslash's, and `original` owns it: the frame's
start (`original::start_of`, read once a frame and turn), its edit
under the edit's geometry, and its picture once developed
(`original::Original::picture`), kept while the frame is open and let
go by the backslash's rules alone: for another frame, another turn, or
another lens drawing, and where the backslash's goes
(`original::drop_picture`, `original::rewritten`: a profile or a look
moved on disk, a model arrived, the file read again), and for a card
short of memory. Whichever key needs it first has it developed and
kept there, and the other shows it with nothing developed; the status
line's word over it is the backslash's (`original::Word`).

The view keeps no picture of its own: it puts the kept one up on its
renderer and notes which. What is its own is what showing it beside
the edit asks for: the second renderer and the layout, and asking for
the develop without cancelling the edit's (below), where the backslash
cancels it, since the edit leaves the screen for it.

Neither key develops at all where the edit's develop already is the
Original's: where the two develop the same picture of the frame
(`stages::same_develop` on a raw's facts, and their lens settings
one, which that test cannot see without the lens database) and differ
only in what the viewport draws over it, the light, the color, the
curves, a look. The edit's texture on screen is then taken up as the
Original's. A texture is never written after its develop delivers it,
so holding it is safe after the edit develops again.

The Original is named as the backslash names it, "Original", and the
edit not at all: side by side on the Original's pane's own plate, the
edit's status line left as it was; split on the status line, which
sits over the Original's side of the divider. While the Original is on
its way, the view does what the backslash does: the edit stays on
show as it was, and its status line says "Original" and runs its bar,
the backslash's own; the view shows once the Original is in hand. Once
it has shown one, it stays laid out while the next is on its way
(another frame, turn, or lens drawing), its pane the canvas and the
bar on the edit's status line, rather than give the edit the whole
width and take it back at every step. No bar runs where no Original
can come: on a frame that does not develop here (offline, or standing
in while its sidecar is read), with no renderer, over an edit's
develop that failed, or once the Original's own failed or the card
took it back. No new word goes into the interface for the view but its
two keys' lines.

## Drawn through the edit's view

Each frame, the Original is drawn through the view the edit was just
drawn through, with the Original's look in place of the edit's
(`beside::original_view`): its light, color, curves, mixer, grain,
vignette, display curve, profile curve, and look table; and none of
the edit's masks or mask paint. Its white matrix, from the white its
develop was made at to the one its edit names, is made by the
arithmetic the edit's is made by (`color::white_from`), not taken as
the identity: the edit's is near the identity, not at it, and two
pictures of one white must go through one matrix to the bit. The zoom, the
center, the crop, the turn, the straighten, the perspective, the
canvas, the clipping warnings, and the peaking are the edit's view's
own, so the two cannot drift apart.

## Developed aside, under a generation of its own

The Original's picture is a `Job::DevelopAside`, the backslash's job,
of `original::under_geometry`. The viewport draws the crop, the turn,
the straighten, and the perspective itself, so the develop holds only
the lens's drawing of the frame; the Original is developed again for
another frame, another turn, or another lens drawing, and a crop
moves it live like the edit.

The window takes a develop of any generation but the last it asked
for as stale, and the worker answers an aside as a develop. So the
view's asides are asked under generations past `1 << 62`
(`beside::GENERATIONS`), which `deliver` hands to the view before its
staleness check: the edit's develop is neither staled by one nor
taken for one.

The worker keeps one develop waiting, the newest, and an aside gives
up the edit's fills and its settle still to come. So the Original is
asked for only once the edit's develop is all in
(`original::edit_picture_whole`), and an aside that a slider's
develop then took the place of is asked for again once that develop
is in. One that lands after a newer was asked for is let go, and the
generations keep counting when the view goes off, so one asked for
before Y off and on is never taken for one asked after. A failed aside
is said on the status line, as the edit's is, and not asked for again
for the same frame, turn, and lens drawing.

## Where the edit changes nothing, one picture

Where the edit changes nothing, the two sides are one picture to the
byte, and two tests hold each half of that. On the develop's side, an
aside of an edit is that edit's own develop, settled, to the byte
(`an_aside_is_the_edits_own_develop_to_the_byte`, on the device, for
the frame's own edit and one with Clarity): the aside walks the same
stages in the same places, and only the rounds it is delivered in
differ. On the draw's side, the two renderers draw one picture through
the edit's view and the Original's to the byte, the clipping warnings
and peaking on too (`where_the_edit_changes_nothing_the_two_draws_are_one`).
The window gives the two the same size: side by side they share the
row at one stretch (`side_by_side_the_two_are_one_size`). Where the
row's pixels do not split evenly, the Original's pane comes a pixel
narrower than the viewport it was drawn for; the pane then shows the
render at its own pixels from the top left, the pixel past it clipped,
rather than fill the pane and resample it
(`the_pane_draws_the_original_at_its_own_pixels`).

## A slider's move

A slider moves the edit alone. The Original's view does not change
with it (`a_sliders_move_redraws_nothing_of_the_original`), and its
renderer draws again only for a view it has not drawn, so a move costs
the window a comparison of two views and no draw; side by side, the
edit's own draw is half the pixels it was. Its develop is asked for
only once the edit's is all in, so it takes none of a slider's
develops' place. `--before-after side` or `split`, a hidden flag,
opens with the view on, so a timing run (`--time-clarity` and the
others) measures a slider with the view open against the same run
without it.

## When it goes off

Y again, the backslash (which, with the Original beside the edit
already, leaves the view rather than turn the edit's half into a
second Original), leaving Develop (Cull, the grid, or the lightbox), and any
tool that works on the picture under the pointer: the crop, a mask
placed or painted, a retouch, and a dropper. Those draw and read over
the edit alone, and in the split the part left of the divider would
show a picture they do not act on. Y does nothing while one is in
hand.

## The card

A removal the card is short of (`card_loan`) lets the Original kept go
with the backslash's other kept pictures, and says its bytes once
(`original::let_go_for_card`); the view's renderer it was up on goes
with it (`beside::card_took`). The view stays on and shows only the
edit; it asks for no Original for the same frame, turn, and lens
drawing until Y is pressed again, so it does not take back what the
loan just freed.

## What pinning another frame would add

A pinned frame is another `Of` and another edit to develop aside: its
own frame's develop of its own edit, and its own geometry in place of
the edit's. The renderer, the layouts, the locked view, and the
landing are the same.
