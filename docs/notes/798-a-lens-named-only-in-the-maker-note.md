# §798. A lens named only in the maker note (2026-12-03)

Issue 343.

A Panasonic GM5's raw with an Olympus 17mm got no lens correction at
the Lens section's default, and its export named no lens. rawler finds
a Panasonic's lens through the lens ids in the RW2's Camera IFD, and
this body's files have none; the name sits in the maker note's
LensType, which rawler does not read. An Olympus's is the same shape:
rawler resolves the lens id and never reads the Equipment block's
LensModel. With no name, the matcher and the export's EXIF both came
up empty.

## What we read

When neither the EXIF nor rawler names a lens, and the maker is
Panasonic, Olympus, or OM System, we read the name ourselves: a
Panasonic's LensType (0x0051) from the maker note in the file or in
its embedded JPEG, an Olympus's LensModel (0x0203) from the Equipment
block. A name must be printable ASCII with a letter and a digit, so
"NO-LENS" and "----" stay no lens. An EXIF name wins, and so does a
lens rawler resolved; a DNG is left alone. The maker is not written:
the name does not tell it.

Camera support belongs upstream, and this is the smallest thing that
closes the gap until it is there: the reader steps aside the moment
rawler supplies a name. The upstream change is to fill
`exif.lens_model` from those two tags in `raw_metadata` of `rw2.rs`
and `orf.rs` when `get_lens_description` finds nothing. The reader
walks untrusted bytes, so it has a fuzz target.

## Existing edits

The lens is resolved at every open, not stored in the edit, so a frame
of these bodies edited before now gains a correction under its crop,
masks, and spots. We accept that before 1.0. The develop key did not
cover the decoder's lens name, so cached thumbnails and previews would
have stayed uncorrected beside a corrected editor: the develop recipe
goes to 8, which clears every frame's develop key once and rebuilds
reduced previews in the background.

Rows already in a library keep no lens for the filter until the file
changes; a re-read needs a column to mark them and is on the roadmap.
