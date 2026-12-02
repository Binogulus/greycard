# §787. A local root looked at again (2026-12-02)

Issue 329, after §772.

A root's first walk of 100,000 frames did not go on after the machine
slept, and only a restart brought it back. A share was looked at again
every ten minutes; a local disk never was. A pass skipped because its
root did not answer was dropped, and a walk that met a disk gone under
it ended as if done.

## The look

A local root's skipped pass is put by as one walk of the whole root.
We look at 60 s, then at double the wait each time, up to ten minutes,
for as long as the root is in the library. A look at a disk that is
not there costs a failed read.

## The walk again

A walk says which of its unreadable folders may pass: an I/O error, a
device gone, a stale handle. A folder that is not found counts only
when the root itself no longer reads at the walk's end, or reads
empty, the mount point an unmount leaves. Under a root that reads, a
folder not found was renamed or deleted, and nothing follows.

A disk that drops and is back before the walk ends leaves a folder
that went and is there again. That walk is walked once more.

A local root's own walk ending so is walked again with the same
waits, five times a root at most, the count reset by a walk read
whole. Permission denied is never tried again. A change's pass below
a root that answers is never tried again: a folder made and removed
before its pass is the usual case.

## Back

A root that was away and whose own walk then runs to its end has its
watches made again, the shares' timer left running. Whether a disk is
local is what the mount list said when the root last answered; an
unmounted disk's path says nothing true. That is read from the
kernel's list alone, so the call that could block on macOS (§772,
Left) is gone from the indexer's thread.

## The log

One warn when a root goes, one line when it is back, one warn at
giving up. A root's own walk failing for good is a warn, a share's
too.

## Left

- A read set aside that never returns keeps its root skipped for the
  run.
- A root offline at launch gets no look until the roots change or the
  next launch.
- Files failing one by one in a folder that still lists start nothing.
- A disk dropping while nothing is being read: whether the watcher
  says anything is not known, and with no pass there is nothing to
  put by.
- A share is not walked again this way; its timer stands.
