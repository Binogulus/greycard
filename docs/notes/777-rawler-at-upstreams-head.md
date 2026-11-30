# §777. rawler at upstream's head (2026-11-30)

Our rawler pin sat on an upstream commit of October with five things
of ours on top. It now sits on upstream's main of late November, with
what upstream has not yet taken: the lens tie-break (dnglab#929), the
EOS R8 Mark II (#937), the Sony ILX-LR1, an SRW's preview, and Nikon
High Efficiency behind its feature.

**What it brings.** Samsung's SRW: upstream fixed the NX1's and
NX500's black and the NX500's 12-bit white, and our commit returns the
embedded JPEG and thumbnail, so `.srw` joins every list of raws. A
strip's size stored as 16 bits is read. A DNG whose mosaic repeat is
out of shape is refused by the decoder, one file's error, where we
read it as a mosaic of no kind.

**Color moves on about 50 bodies.** Upstream added a tungsten matrix
to the Sony A7 IV, the Fujifilm X100VI and GFX100 II, and about 30
Pentax bodies, and revised the daylight one on some. With two matrices
we blend by the frame's color temperature, as a DNG profile does. On
an A7 IV daylight frame the as-shot temperature reads 5112 K where it
read 4921 K, and color moves by a mean of 0.5 dE and at most 5.
Tungsten frames should move more and were not measured; an edit with
a Kelvin set by hand shifts too, its gains made through the new
matrices. We took it: it is the better data, and holding the old
tables means a fork that drifts. An edit keeps no record of the
tables it was made under; that waits for process versions.

**Checked on 115 files.** Every raw of the test set and ten SRW
frames, decoded on both pins: every mosaic, size, pattern, area, lens,
and EXIF field the same, and every level the same outside the SRW
frames. Orientation is now set by every decoder and equals the EXIF
value we already took.

**Left.** A 12-bit NX1 file takes the 14-bit white and would open two
stops dark; no sample. A Fujifilm Super CCD raw now arrives staggered
and unrotated, which we do not handle, so it is refused with a
message; before, it opened tilted.
