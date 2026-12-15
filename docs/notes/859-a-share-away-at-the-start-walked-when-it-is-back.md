# §859. A share away at the start, walked when it is back

Issue 552: a root of 400,000 frames on a network share stopped at
145,000 when the share went away, and nothing the user tried took it
up again: the periodic rescan, the setting off and on, the root taken
out and added. The log said nothing all the while.

## What was and was not wrong

An interrupted walk records nothing that makes the next one skip a
folder: there is no walked flag and no folder times, every walk starts
at the root, and a folder whose read failed is left as it was. A test
now holds that (a first walk cut off by an unmount is finished by the
next). Taking a root out keeps its rows by design, and adding it again
does start a walk; over a share that walk checks every frame it knows
before it reaches a new one, and it said nothing until it ended, which
read as no walk at all.

Two things were wrong. The network timer ran over the roots that
answered when the watcher was last built, so a share away at the start
was on no timer for the session, and the setting off and on built the
same list. And a walk wrote to the log only when it landed.

## The timer and a root back

Roots that are away are on the timer with the shares. A tick walks only
those that answer, so a root still away costs one look. When a root
answers again, by a pass landing on it or the view's look finding it,
the watcher is built again, so the root is watched or polled as what
it now is.

A root found back is walked, unless a walk has covered it since: one
waiting, parked, or set aside, or one that read it whole. For a share,
whole and landed after the root was found back is enough, since the
next tick covers what came later. For a local disk the walk must have
started after: a file written behind a walk already under way, before
the watch began, would be seen by neither (issue 398's gap). The
indexer keeps each root's last whole walk's start and landing for
this, and forgets them with the root.

Building the watcher again keeps a running timer whose period has not
changed and swaps its roots in place, so a disk that comes and goes
does not keep putting the shares' pass off.

## The log

At info: a walk's start, that it is still walking each minute with the
files read so far, a tick that finds a root away, and a tick skipped,
with why, a read still out among the reasons. A tick with nothing to
say is at debug.

## What it leaves

- A read on a share that never returns still holds every later pass
  over that root until greycard is started again; the log now says so.
  Looking at a share afresh once it is back is not built.
- No way to ask for a folder's walk from the window, and no count on a
  root's row while it is walked.
