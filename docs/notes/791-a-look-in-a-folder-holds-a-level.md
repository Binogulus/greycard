# §791. A look in a folder holds a level (2026-12-02)

After §790. A sidecar names its look, and with the looks folder read
through its subfolders that name can hold a folder: `portraits/warm`.
A build before §790 refuses a name with a slash. It keeps the name in
the file, renders the frame without its look, and says so only in its
log. That is a different picture, which is what a level is for (§734):
the older build opens the file read-only and says a newer greycard
wrote it.

Level 14, "a look in a folder", is held when a written state's look
name has a folder part, whatever its strength, in the current state,
the history, the snapshots, and the versions alike. A look at the top
of the folder holds nothing, so every sidecar written before keeps
the floor it had, byte for byte. The test for a folder part is the
one the reader of names uses, a `/`, so no name reaches a folder
without the level.

A preset carries no floor, as it carries none for Roughness, the
Depth mask, or the lift: an older build applies a preset that names a
look in a folder without the look. We leave that as it is for all of
them.

In the same change, a refit writes through the check Rename and
Remove already made: a look behind a linked folder is not written,
where before the refit followed the link and could make folders in
the store from a sidecar's name. The check refuses a folder that does
not exist yet, which nothing asks of it today since a new fit lands
at the top; a fit into a folder of its own has to make the folder
first.
