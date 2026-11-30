# §774. A Leica M11's film style (2026-11-29)

The camera match groups frames by body and picture style, and a Leica
had no style to group by: the M's maker note is a list of unnamed
tags, and six frames in one style could not say which tag was which.
A tester shot thirteen: one in each of the M11's five film styles,
then Standard with Contrast and with Saturation at each step from -2
to +2.

**The style is one byte.** Maker-note tag 0x0411, four bytes, holds
the style in its first: 1 Standard, 2 Vivid, 3 Natural, 4 Monochrom,
5 Monochrom High Contrast. It is the only tag that takes five values
across the five styles and one value across the nine Standard frames;
the tags that change on every frame follow the counter, the exposure,
or the white balance. A second reader, written apart from the first,
found the same. Any other value is an unknown style and joins no
group.

**Contrast and Saturation are not there to be read.** The Exif tags
0xA408 and 0xA409 say lower, normal, or higher, and nothing in the
file says by how many steps. We do not read them, as for the other
makers, so a group may mix frames shot at different settings. What
the steps do was measured against each frame's own develop: Saturation
scales chroma alone, by 0.76, 0.89, 1.13, and 1.24 from -2 to +2, with
tone within 0.002; Contrast is an S-curve about a lightness of 0.55,
at +2 lowering the darks by 0.028 and raising the lights by 0.038. On
that one scene Vivid sat close to Standard at +1 and +1, and Natural
to -1 and -1; one scene is a hint, not a finding.

**Only an M11's own DNG.** We read the note where the model is exactly
the M11's, the first IFD holds the mosaic, the note's header is the
one these frames have, and the file carries neither the name of an
original raw nor DNG private data: a converter's or a pre-processor's
DNG keeps the camera's note inside another wrapper, and our own
merges are not a camera's frames. Another Leica reads as before, with
its maker now named and no style. The tag is taken only as bytes.

**The JPEG to fit against is in the file.** An M11's DNG lists four
previews, the smallest first; the full-size one is the camera's
rendering in sRGB, and the reader already takes it (§665's monochrome
fit serves the two Monochrom styles, whose preview is grey over a
color raw). All thirteen registered, at a correlation of 0.97 to 0.98,
the camera 0.34 to 0.42 stops under our default.

**Frames already indexed are read again.** A row's style is read once.
An M11 frame indexed before this has no maker and is marked read, so
library schema 21 marks every Leica DNG row without a maker unread, as
schema 19 did for Hasselblad: two small reads of the head a frame on
the next pass, and nothing for a library with no Leica.
