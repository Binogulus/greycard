# §771. A share's bare mount point (2026-11-29)

An unmounted share leaves its mount point behind as an empty local
folder. §767 made the root's own pass look at the root each time it
is taken up, but a folder pass from the watcher or the window, a
save's row, and a walk's sweep could still read that folder as the
share emptied and mark its frames missing (issue 231). An earlier
guard that guessed by an empty parent made ghosts of honest deletes
and was removed; the rule here must fail in neither direction.

**Told by its device.** A mounted share's root is on a device its
parent is not. A pass over a share records the share's mount point,
the highest folder above it still on its device, in a `mounts` table
(schema 20). We keep the path, not the device id: NFS and CIFS give a
remount a new id. Remembering is needed because inside a share every
folder is on its parent's device, so nothing can be found by walking
up once the share has gone, and it must survive a restart: a share
unmounted before launch is the common case. Later, a recorded point
that is gone, or on its parent's device, has nothing mounted on it:
passes under it refuse, a save's row is refused, the sweep skips it,
and the window takes it as it takes an unanswered read. Before
calling a point bare we list it, since an automounter's key folder
sits on its parent's device until something opens it.

**A record that has gone stale.** A share remounted so the recorded
point is no longer a boundary (submounts merged, another protocol, a
level higher), or retired and copied to a local folder at the same
path, would be refused for good. So before refusing we look for the
library's own frames: up to eight live rows under the point, chosen
at random across folders, each matching when its file is at its path
with its recorded size. When three in four match (all, under four
rows) the record is forgotten and the pass goes on; a point with no
rows under it protects nothing and is forgotten too. One match is not
enough: the classic bare mount point holds a few files a copy once
landed there, and forgetting on those would be the bug again. Times
are not compared: the same files report other times over SMB, after
tar, on FAT, or after a plain copy, and those are the cases the
forget is for. A look that goes unanswered refuses and keeps the
record.

A point is recorded only while the mount table still calls the point
itself a share's, so a share unmounting mid-record cannot record the
local mount above it. The look is cached for the length of one pass;
a folder found gone always gets a fresh one, which is what an unmount
mid-walk looks like.

On Windows a share is a drive letter or a UNC path that fails to open
when gone, and nothing is recorded. On macOS the mount point is
removed, which counts as bare.

Left: the window's own look at a root still says a bare mount point
answers, so its tiles are not dimmed; that look has no connection to
the library, and it stays on the roadmap.
