# Crop aspects 5:7 and 16:10

Issue 280.

## The decision

The crop's aspect list gains 5:7 and 16:10, beside 5:4 and 16:9. The
reporter asked for those two, 16:9, and 65:24, plus a box for any
ratio. 16:9 and 65:24 were already listed, and the Custom entry at the
end of the list opens a W:H box, so the missing pieces were the two
named ratios.

The list is `geometry::PRESETS`. A ratio equal to a preset shows under
the preset's name, so a crop saved as 5:7 or 16:10 before this change
read back as Custom, and now reads back as itself. The edit holds the
ratio, not the name, so no sidecar changes.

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
