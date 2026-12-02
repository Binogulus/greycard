# §788. A slow root is not an unreachable one (2026-12-02)

Issue 329, after §787. The tester's log, which §787 was written
without, showed another case than the one §787 fixed.

A first walk of 125,000 frames said nothing for its wait while the
disk was busy with other work, was set aside, and the window said the
root "isn't reachable". The pass went on behind, and landed 88 minutes
later with every frame. Nothing took the words back, and the count
stopped at the moment it was set aside. To the tester the scan had
stopped.

## What answering is

A pass set aside that reads again takes its root's words back. Reading
is bytes or a file's size and time come off the disk: a quarter
megabyte of a whole read, or one more file whose stat answered, counted
over the library's connection so a folder of one file counts too. A
bare beat is not reading: a walk racing through a dead disk's failing
folders beats at every one.

A pass that lands takes the words back when nothing in it went
unanswered, its disk did not drop, and no folder failed for an error
that may pass.

A stat can answer from the system's cache with the disk gone. The words
are then wrongly taken back for as long as the cache answers, seconds
to about a minute, and said again at the next wait. We accept that
against 88 minutes of a false "isn't reachable".

## Quiet again

A root whose words were taken back is slow, not out: later passes over
it are still put by behind the one that lives, and say nothing. If that
pass reads nothing for a full wait, the words are said again, and a
later read takes them back, so they change at most once a wait each
way.

## A lane that dies

A pass set aside whose thread ended without an answer was dropped in
silence. It is a warn now, and a local root gets a walk through §787's
bounded tries. A share is left to its timer, as §787 has it. The pass
counts as ended only once its thread has, so two passes never write
one root's rows.

## Left

- Two roots of one name take each other's words back: the window keeps
  its status as text, not as the root it is for.
- The window's own folder pass set aside has no such word, and its lane
  dying is silent.
