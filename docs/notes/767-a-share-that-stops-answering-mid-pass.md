# §767. A share that stops answering, mid-pass (2026-11-28)

A tester added two roots on a NAS from Windows and got 2,000 of
6,000 frames, then 6,770 of 17,000, with nothing in the window to
say the rest was owed and no way to ask again short of a restart
(issue 231).

**What happened.** A NAS that spins a disk up can hold one read for
twenty seconds. Past that limit we stop asking the share anything
until the read returns, which is right. But the pass went on: each
file left in the folder became an error, each folder after it was
taken as one that could not be read, marked and shielded with its
subfolders never listed, and the pass landed in milliseconds as if
finished. On Linux and macOS the ten-minute timer would have walked
the root again. On Windows a share is watched and has no timer, so
nothing ever did.

**An unanswered read stops the pass where it is.** It is a stop, as
between batches, not an error: nothing is marked missing or
unreadable, and the walk keeps its place. The pass is put by and
taken up when the share answers, at the folder it stopped in. A
network root's put-by pass is looked at again each minute. A file
that stalls twice running is given up for that pass, the file
alone, and the pass goes on; a later pass asks again, and its row
is kept.

**Taken up, a walk looks at its root first,** as a fresh walk does.
While a walk waits a share can go: unmounted with its mount point
removed, or left as a bare, empty folder. A root that is gone, or
empty with rows under it, ends the walk with an error and marks
nothing. This took three review rounds to get right, and one rule
that seemed safer came out again: holding a gone folder's rows
whenever its parent is empty made ghosts of honest deletes, the
only shoot in a year folder deleted and its frames never marked,
out of reach of Forget missing.

**The rule kept through all of it:** nothing is marked missing, and
no row deleted, except on a positive answer from a share that is
answering.

**A root taken out drops its pass,** one out on a lane included,
and adding a root clears what was remembered of roots above and
below it.

**Left.** The first pass over a share is slow where raws have a
Lightroom XMP beside them, about a second a frame, each taken one
at a time after a parallel read. A folder pass from the watcher or
the window under a bare mount point marks its frames missing, as
before. Nothing in the window asks for another pass. All three are
on the roadmap.
