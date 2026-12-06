# §825. HEIC and HEIF through the system's decoder (2026-12-06)

Several testers asked for an iPhone's HEIC and a camera's `.HIF` as
pictures. HEVC is patent-encumbered, so nothing of ours carries a
decoder for it: the codec is the system's, licensed with it.

## Who decodes

- **A Mac: ImageIO.** Its functions are declared in
  `picture/imageio.rs`; the samples are drawn into a bitmap of ours in
  the image's own color space, at 8 bits or at 16 for a deeper file,
  so the system converts nothing and the picture path reads the
  profile as it reads a JPEG's.
- **Linux and Windows: libheif, where the system has one.** It is
  opened by name the first time a HEIF is asked about, never linked,
  and never from a path a file or a setting names: `libheif.so.1` by
  the linker's own search; `heif.dll` or `libheif.dll` from beside
  greycard or the system's directory only. Older than 1.12,
  lacking a function, or without an HEVC decoder, it is refused, HEIF's
  extensions are then no picture's, and one line in the log says why.
  Windows ships no libheif, so there a HEIC is not listed until one is
  installed.

Only the primary image is read. A sequence's other frames, a Live
Photo's video, the depth and matte images, and an HDR gain map are
left where they are.

## The file is not trusted

libheif parses in C. The picture cap is set in libheif where it has
one, and the declared size is checked against ours before a sample is
asked for; every length it returns is checked before a slice is made
over it; every object is held by a guard that frees it; and the reader
it calls back into catches a panic before it would cross into C.

## A `.HIF` by its transfer, not its extension

A Canon or Sony `.HIF` carries PQ or HLG, which wants a tone map the
picture path has not got; a Fujifilm one is plain sRGB. We had left
the extension out for the first. Now the file's own transfer decides:
`picture/heif_colr.rs` reads the `colr` property of the primary item
from the file's head, boxes only and no decoder, so a probe, a
listing, and a decode all get one answer. PQ (16) or HLG (18) is
refused everywhere a HEIF is opened or listed; anything else opens,
as does a file whose head does not say. A camera's grid image keeps
its `colr` on the tiles, so a grid is read by its first tile's.

Not told, and so opened: an HDR file known only by its ICC profile,
and one whose `meta` is past the 128 KiB of head we read.

## A cut file

ImageIO hands back an image of a cut file as of a whole one, and the
draw leaves the missing part blank. We ask its status after the draw
and refuse anything but complete. On CI's virtual Mac that status
said complete for a cut file, so the file's own boxes are checked
first: one that declares more than the file holds is a cut file,
whatever the decoder says. A cut that falls between two boxes is left
to the decoder's status.

## Measured

A Fujifilm `.HIF` through libheif is within one 8-bit level of
`heif-dec`'s output; an iPhone's HEIC exports upright. Run by hand on
a Mac (HEIC, `.HIF`, and a cut file refused) and on Windows without a
libheif. Not run: Windows with a libheif
installed, a libheif older than this machine's, and a Canon or Sony
file.
