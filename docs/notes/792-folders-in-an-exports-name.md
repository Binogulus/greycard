# §792. Folders in an export's Name (2026-12-02)

Issue 293, part one, from a pull request (PR 337). The export
sheet's **Name** took tokens and text but turned a `/` into `_`, so
an export could not be sorted into a tree by date or camera as it
was written: `{date:%Y}/{camera}/{name}`.

**A separator in the pattern is a folder.** `naming::export_stem`
splits the filled pattern on `/` and `\` and cleans each part on its
own with `naming::safe`, the rule the import's folders already use. A
leading separator, an empty part, `.`, and `..` are dropped, so no
pattern leaves the destination or becomes an absolute path. A
pattern that ends in a separator names nothing and is an error, shown
in yellow, with `{name}` used in its place. A separator inside a
token's value, a camera model with a `/` in it or `{date:%Y/%m}`,
is still a `_`: only what the user typed as a separator makes a
folder.

**Naming and writing.** `queue::named_as` pushes the folders onto the
destination and puts a version's suffix and a collision's counter on
the file's own name. The worker makes the folders at the write and
remembers which it made, so a canceled frame takes its empty folders
with it and never one that was there or holds a file. Under a chosen
folder they are made only when that folder exists, so an unmounted
drive is not made on the disk in its place.

**Beside the camera's JPEG all the same.** A raw's export never takes
the name of the camera's own JPEG beside it: there it is
`X.greycard.jpg`. The pull request asked that of the destination
before the pattern's folders were added, so a library sorted as the
pattern sorts, the raw at `out/2026/Canon/X.CR3` exported into `out`
by `{date:%Y}/{camera}/{name}`, wrote `X.jpg` over the camera's
`X.JPG` on a file system that ignores case, and a headless export
asks nothing first. We ask it of the folder the file lands in.

**What changes for an existing preset.** One whose Name holds a `/`
wrote a `_` there and now writes folders.

The preview shows the path under the destination, so the tree is
seen as the pattern is typed.
