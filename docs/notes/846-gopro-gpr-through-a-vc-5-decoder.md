# §846. GoPro GPR through a VC-5 decoder

*2026-12-09*

A GoPro's raw, `.GPR`, is a DNG whose mosaic is compressed with VC-5
(DNG compression 9), which rawler did not read. Pull request 429 adds
a VC-5 decoder to our rawler pin (dnglab/dnglab#621 upstream) and
opens the files here.

## What reads it

`gpr` joins the raw extensions and the files that may be DNGs: a GPR
is decoded as a DNG, its keys follow the DNG decode's, and the index
reads its mosaic from the tags. No GPR opened before, so no kept key
changes.

The decoder is checked against GoPro's own `gpr_tools`: a HERO9 Black
frame, 5568 by 4176, decodes to the same samples, all 23 million of
them, and a 128 by 96 frame encoded by `gpr_tools` is the test
fixture. It is synthetic, not a photograph.

## What a crafted file cannot do

The decoder reads a stranger's file, so its sizes are checked before
anything is allocated: each side at most 65535 and the area at most
100 megapixels, one sample a pixel, and the stream at least as long
as the image it declares needs. A high-pass band is bounded by its
data: the densest code in the codebook is a run of 320 zeros in 13
bits, so a band cannot hold more samples than its bytes allow, and a
test checks no code is denser. Within the cap a small file can still
ask for most of a gigabyte while it decodes; the cap can come down if
that is ever a nuisance.

## Left for later

A HERO9 clips near 15550 under a declared white of 16383, so a
clipped sun turns magenta, as it does in darktable; and a GoPro's
fisheye has no lensfun profile. Both are on the backlog.
