# §794. Crop aspects 7:5 and 16:10 (2026-12-02)

Issue 280.

## The decision

The crop's aspect list gains 7:5 and 16:10, beside 5:4 and 16:9. The
reporter asked for 5:7, 16:9, 16:10, and 65:24, plus a box for any
ratio. 16:9 and 65:24 were already listed, and the Custom entry at the
end of the list opens a W:H box, so the missing pieces were the two
named ratios. We list 5:7 as 7:5, long side first like every other
entry, so the list reads one way and the Portrait row writes the same
ratio the entry names; Portrait stands it up as 5:7.

The list is `geometry::PRESETS`. A ratio equal to a preset shows under
the preset's name, so a crop saved as 7:5 or 16:10 before this change
read back as Custom, and now reads back as itself. The edit holds the
ratio, not the name, so no sidecar changes. A crop typed as 5:7 in the
Custom box (w 5, h 7) still reads back as Custom 5:7: a ratio is
always read long side first, so it frames the same crop as 7:5 does,
and we leave its name as it was stored rather than rewrite its sidecar.

## The Portrait switch says what it turns the ratio into

Every ratio starts wide, and the Portrait switch stands it up, so 4:5
is 5:4 with Portrait on. Nothing said so, which is why the list looked
to be missing 4:5. The Portrait row now writes the ratio the crop holds
at its right edge, and the switch's tip, which Toggle already had,
names both ends: "Stands 5:4 up as 4:5." while off, "Lays 4:5 down as
5:4." while on. Under Free it says to pick a ratio. Original and
Custom have no pair the panel can name, so their tip is general and the
row writes nothing.

A square is the same either way up, so under 1:1 the switch is greyed as
it is under Free, and its tip says so.

## 1:1 clears Portrait

Greyed under 1:1, the switch shows off, but a flag left on there would
still stand the next ratio picked up, with nothing on the panel to say
why. So picking 1:1 clears the flag, in `Geometry::with_aspect`, one
step with the aspect, so one undo gives back the tall ratio before it.
A crop saved under 1:1 with the flag on, from before the switch was
greyed there, keeps its flag on disk: we read it as off only when
another ratio is picked over it, so opening a sidecar never rewrites
it. A quarter turn leaves a square's flag be.
