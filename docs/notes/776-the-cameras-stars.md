# §776. The camera's stars (2026-11-30)

A camera can rate a frame: the photographer presses a button at the
review, and the body writes one to five stars into the raw's own
head. We read ratings from our sidecar and from an XMP beside the
raw, and never from the raw, so a card rated in the field arrived
unrated (issue 276).

**Whose word stands.** The raw's rating alone; an XMP beside it over
the raw's, a stated zero included; our sidecar over both. A frame's
first sidecar is written with the camera's stars unless the
photographer gave another rating first.

**Laid at the load.** A raw with no sidecar takes its camera's stars
when its sidecar is loaded into memory, with no time on them, as a
value read and not one given: from the index's row where the row
holds them, else from one read of the raw's head, 64 KB and at most
one more piece for an XMP packet. From then on the sidecar in memory
is as any other. The saver, the batch saver, the sync and its joins,
and the stamps are untouched: a rating the photographer gives is
stamped over the stars as over any earlier value, another writer's
stamped rating beats stars nobody gave, and opening a frame writes
nothing.

**What did not hold.** Seven builds before this one read the stars
later, at the first save, so that no load would wait on a raw. That
left a rating "owed" in memory across saves, and each review found a
writer that did not know: a preset at launch, a look renamed, an
archive copy, an undo, a batch still out at quit. Marking the
sidecar on disk as unset lost a rating in a join, where a zero given
on one machine met the mark on another. The read costs little where
it now sits: an indexed frame reads nothing, and a frame the index
does not know is about to have its sidecar read from the same folder.

**The index keeps them apart.** A column holds the camera's own
stars, empty until read, beside the frame's rating as summed from
sidecar, XMP, and camera. A pass fills it from the probe it already
makes of a new or changed file; a row from before is read once, when
nothing else rates the frame. Kept apart, a sidecar deleted since
cannot pass its rating off as the camera's, and a library with
sidecars off shows the camera's stars from the row. A raw that will
not read stays unread, for a later pass.

**Importers.** A Lightroom catalog silent on a frame's rating leaves
the camera's stars; a stated zero or a rating stands. A RawTherapee
file with no rank does the same.

**Left.** A raw unreadable while its folder can be written is saved
unrated; it cannot be developed either. With sidecars off and a
library from before, a row that a sidecar or XMP rates is read at
each listing, since no pass fills it. A frame with neither row nor
sidecar has its head read twice at its load, once for these stars
and once for a Fujifilm frame's lift (§775). The load does not hand
what it read to the index, which fills the row at its next pass.
