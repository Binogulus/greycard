# §775. A Fujifilm frame at its meant brightness (2026-11-30)

A Fujifilm camera set to DR200 or DR400 exposes the raw one or two
stops under what it meters and lifts the picture in its own
rendering, to hold highlights. We read the setting only as a flag
for the camera match, so such a frame opened that much dark (issue
272).

**What is read.** In the RAF's maker note: DynamicRangeSetting
(0x1402) Manual or absent takes DevelopmentDynamicRange (0x1403);
Auto takes AutoDynamicRange (0x140b); Standard is DR100. The value
must be exactly 100, 200, or 400, one stop for 200 and two for 400.
The wide modes, the film simulation mode, D-Range Priority, and any
other value give no lift: no file at hand shows what they write. The
other makers' modes (Canon's Highlight Tone Priority, Nikon's Active
D-Lighting, Sony's DRO) state a mode or a level and not an amount, so
nothing is taken from them.

**Where it lives.** The lift is a fact about the frame's capture,
not part of a look, so it is `Edit::lift`, a field of its own in no
section and no part: no preset, paste, sync, or style carries it. A
first build put it in Light's baseline, which every copy of Light
overwrites: a Light preset on a fresh DR400 frame dropped it two
stops, and a paste between a DR100 and a DR400 frame moved each by
the difference. An edit that carries a lift holds sidecar level 13;
one without never reaches it, so a frame from any other camera is
written as before. A zero, a negative, or a value that is no number
reads as none, and one past four stops is held to four.

**Edits already made keep theirs.** A state recorded before this has
no lift and renders to the bit as it did. Only a line with no
recorded state takes one: a frame never opened, one with a rating or
a label alone, a version made and never adjusted. A frame exported
unedited by an earlier build has its start recorded with the export,
and so stays as it was.

**One place gives it.** A line with no recorded state carries its
frame's lift from the moment it is in memory: `lift_unrecorded`, run
at the end of every sidecar load, and every loader says where the
lift comes from, which the compiler holds each caller to: the index
row, one read of the RAF's head, or nothing for a read that is thrown
away. Two builds before this seeded the lift where a first state was
recorded, at the open, the export, the sync, the preset, and each
left a gap: a preset clicked in culling, a slider saved before the
first develop landed, a merge whose anchor was never opened. A frame
recorded through a gap was two stops dark for good, so the seeds went
and the load took their place.

**What it costs.** The index keeps the lift in a column, filled from
the probe a pass already makes, so listing a folder reads no raw.
Rows from before are read once, the `.raf` ones alone. A frame the
index does not know is read at its load: one small read beside the
sidecar read made there already.

**The render.** The source carries the lift (`Source::lifted`), added
where the brightness zero is resolved, and the display white follows,
so the sensor's clip still lands at white and the stops go into the
shoulder. The window and the export agree on a lifted edit, which a
test holds them to.

**Left.** No DR200 or DR400 raw was at hand: the tags follow exiv2's
and ExifTool's tables, and the tests use a scrubbed RAF head and a
DR100 file with the tag changed. The masks' models see a DR frame
unlifted, a merge's output and the command line's linear DNG do not
carry the lift, and the camera match still develops without it.
