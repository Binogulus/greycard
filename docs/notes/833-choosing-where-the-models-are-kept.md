# §833. Choosing where the models are kept (2026-12-06)

The models take several GB and the cache sits on the system drive, so
the folder is the user's to choose, in Settings, Models (issue 451).

The choice lives in the settings the editor and the command line share,
empty meaning the cache's, and left out of the file while empty. A
process-wide choice in `greycard-ai` makes every `Store::user` follow
it, and each holder of a store in the engine looks again before its
next job, so a change needs no restart. What the models make (masks,
denoise results) stays in the cache: it is rebuilt, not downloaded.

A chosen folder that is missing stays the store. Models read as absent
and downloads refuse; we never fall back to the cache, which would
quietly fill the drive the user moved away from. A folder that exists
but is empty counts as missing unless it carries the mark
`.greycard-models`, written when it is chosen: an unmounted drive
leaves just such an empty folder behind.

A move copies, checks, switches, and only then deletes:

- Only what the registry knows moves: each model's folder, the
  CPU-only runtime's, and the two small records. A stranger's file in
  the chosen folder stays where it is.
- The two folders are compared resolved. The same folder under another
  path, or one inside the other, is refused, and a source that is the
  same file as its copy is never deleted.
- Nothing is written through a link out of the new folder.
- A file the new folder already has at the same size is kept. One of
  another size is set aside as `.moving-old` until the switch holds,
  and put back if it does not.
- Any copy that fails undoes the move: no switch, no delete.
- The settings are written and read back before any delete, so a
  crash cannot leave the file naming an empty folder.
- The move holds every fetch lock of both folders, so no download
  writes into a folder being emptied; a download under way refuses
  the move.
- A record written in the old folder while the copies ran is merged
  into the new one before the old one goes.

Three reviews ran the move on scratch folders. The first found that it
took every file under the folder, and that the same folder under a
second path deleted every model; both have tests now.

Left: a model file's size alone decides whether it is kept; a crash
between the settings write and the deletes leaves the old copies; on
Windows a copy in use stays in the old folder; the offer has no
Cancel.
