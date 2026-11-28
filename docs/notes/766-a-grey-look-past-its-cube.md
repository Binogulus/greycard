# §766. A grey look, past its cube (2026-11-28)

A look fitted for a camera's Monochrome style left a saturated blue
coat blue in a black-and-white picture (issue 232). The table was
right: every node of it is a grey.

**The cause is how 0.13.0 reads a look.** A table covers sRGB's cube.
Since the gamut op, a color outside it is not clipped at the table's
door: the color is brought into the cube, the table's change there is
taken, and it is laid on the color as it was, so what lay outside
the cube passes through. For a color look that is the point. For a
grey one, what passes through is color. A blue coat in daylight lies
outside sRGB. AgX, which clips at the door, was never touched.

**A grey table takes the part outside as light alone.** `Look::new`
marks a table whose every node is a grey, to 1/255 in its own
encoding, so a black-and-white cube made in another program, or one
faintly toned, is one too. For such a table the part of a color
outside the cube keeps its luminance and no more. Inside the cube
the table's own output stands whole, a tint with it. There is no
step where a gradient crosses the cube's edge. A color table takes
the old path to the bit, on the CPU and in the shader.

**Pictures made under the old reading are made again.** The develop
key takes a token where the edit names a look, so those frames'
thumbnails and kept pictures are made again once; a frame with no
look keeps its key. Masks and fills are keyed without the look and
do not move.

**The gate had no look in it.** The kept-picture gate now holds an
edit with a color table, so a change to how a look is read fails it.

**Left.** A toned monochrome table (a sepia, a split tone) is not
grey and still passes the color outside the cube (roadmap). A
Monochrome look fitted before 0.12.0 was fitted as color; it wants
fitting again (roadmap).
