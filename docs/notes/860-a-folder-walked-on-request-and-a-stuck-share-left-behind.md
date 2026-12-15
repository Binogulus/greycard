# §860. A folder walked on request, and a stuck share left behind

Issue 552, after §859. Two of the three things the report asked for
that §859 left open; the third, a count on a root's row while it is
walked, needs words and waits.

## A rescan without a control

Adding a folder that a root already covers used to answer "already in
the library" and do nothing. It now also walks that folder's subtree,
the same walk the launch pass makes. The root list does not change and
the words stay, since they are still true. Add folder, Add this folder,
and the import's Add in place all take this path.

A request is dropped only when a walk that will see the folder is
certain. On a share that means a walk begun after the request: one that
began before may already be past the folder, and a share has no watch
to catch what was copied in since. On a local root a walk that landed
after the request is enough, because its watch was up meanwhile. A
waiting walk counts only if it starts from the top; one stopped for a
save and kept partway resumes past the folder. Under an offline root
nothing is walked and the log says so.

## A share that comes back

A read on a share that went away may never return (SMB on macOS), and
on §859's code every later look and pass over that root waited behind
it until the editor was restarted. The rule now, for network roots
only; a local disk behaves as before:

- A look at a path that has been out a minute is left behind and a
  fresh one made, on a ladder whose wait doubles with each look left
  behind. Each library root has a ladder of its own, and a mount's
  other folders share one, so a root never takes turns with them, a
  root at the share's mount point included. A ladder starts over only
  when a look it granted finds its own path there: an answer of "not
  there", a late answer, and another path's answer change nothing. A
  ladder costs 1 + log2(t / 60 s) threads over a time t, about a dozen
  a day.
- When a share held by a stuck read or pass answers again, its stuck
  reads and passes are left behind and the root is walked afresh, after
  one minute, then two, then four, and three times a session at most:
  64 threads and 8 database connections for a share at the worst. After
  that the share's passes wait until the read returns or the editor is
  restarted, and the log says so once.
- A pass left behind that wakes writes nothing: it is checked before
  each batch, before a folder's rows are marked missing, for each
  folder of the gone-folder sweep, and before the mount records.

## What we tried and took out

An answer on a mount first reset that mount's ladders and gave every
waiting path a fresh look at once, so a share that came back was found
at once everywhere. On a share whose root answers from the client's
cache while deeper folders hang, that made a batch of stuck threads
every tick. A root's own ladder does the part that mattered.

## Left

A watcher build that hangs on a local disk is unbounded, on a thread
of its own. A pass stuck in the middle of a database write could hold
the database's lock; nothing outside it can let go.
