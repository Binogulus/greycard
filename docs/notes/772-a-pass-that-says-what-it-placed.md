# §772. A pass that says what it placed, and a local disk given time (2026-11-29)

A tester's logs from a Mac with several roots on external drives, one
of them a spinning disk holding three roots of raws of 100 to 200 MB
each, showed two faults of ours in the background index (issue 251).

**The tree was rebuilt every two seconds.** A background pass sends a
word every two seconds when it has written rows. Every such word
became a report of one file added, and the roots' handler rebuilt the
root's tree and recounted every root on each. A pass that only
refreshed rows (a sidecar's meta, a develop key) did that for minutes,
at 100 ms a time and at eight seconds once the machine was short of
memory.

A pass's progress now tells the rows it **placed** (added, moved,
back, or missing) from the rows it only refreshed. The two-second
words rebuild the tree and recount only for placed rows; refreshed
rows still have the list read again, so the grid's ratings and labels
keep up. A pass's final report always recounts, since a pass that
failed or was stopped has written rows its report does not name, and
the tree is rebuilt when rows were placed or the pass failed partway.
A pass stopped for a save says, before it is taken up again, the rows
no word had said yet: a folder's pass starts over and would find them
unchanged. The window's own moves and the files it indexes itself (an
Edit in result, a merge) recount and rebuild for the folders they
touched; they had relied on the watcher's next pass doing it for
them.

**A local root was set aside after three seconds.** The wait that
sets a silent pass aside (§767) was three seconds on every root, and
a pass's beat came once a file. One whole read of a large raw off a
busy disk is longer than that, so the pass was set aside, the next
root on the same disk began at once, and each was set aside in turn.

Two changes. A read on the pass's own thread now beats as it goes,
every 256 KB, on a share as on a disk, as a copy's indexing already
did (§754); a read that stops dead still goes silent. And a local
root's wait is 15 seconds, about twice a large disk's spin-up, where
a share keeps three. On a local disk the wait protects only the other
roots' passes and the window's rows from a disk that has truly
stopped, and while it runs the facets and a new rating's row can lag
by that long; the pictures on screen do not. Local or share is read
from the kernel's mount list, which cannot block on a gone share, and
a mount the list cannot name gets the share's wait.

We did not hold passes to one a device: they already run one at a
time on the lane, and the pile-up came from the set-asides.

Left: a root that did not answer its look is still asked with a call
that can block on macOS (`network_root`), as before this change.
