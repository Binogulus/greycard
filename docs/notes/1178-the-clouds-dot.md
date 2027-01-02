# §1178. The cloud's dot (2027-01-01)

The cloud button said in words how much of the open folder was on its
archive, and only for frames: it could say "All on Archive" while edits
still waited to be written there. Nothing drew the eye to a folder that
was behind.

**The dot.** The cloud now carries the filter tabs' small dot when we
know something in the open folder is not backed up: frames not on the
archive, or edits, ratings, and labels whose write to it is owed. It
claims only what we know, so frames that are "not known" and an archive
that is away with nothing owed get no dot. The words on the button say
which, with the status line's own "edits waiting" string, so the dot
added no words but one.

**Edits.** Each save already puts a row in the index's `pending` table
before its write to the archive and clears it when the write lands. The
cloud reads that table for the open folder, by a byte range on the path,
with no walk of the disk. A write just sent is left out for five
seconds, or every save would flash the dot.

**A folder never backed up.** With an archive set up, a library folder
that was never backed up is counted against every archive by content
hash and gets the dot; when no archive answers, the words are "Not
backed up yet". With no archive there is no cloud and no dot. A folder
outside the library is not counted until it has been backed up once:
the count would walk whatever it holds, a whole card or a home folder.
A root kept out of backups on purpose keeps its dot; a way to say so
for one root is in the backlog, and we did not add a setting for it.

**Keeping it true.** The count used to be taken when a list opened and
after a copy. It is now taken again when an archive answers after being
away, and three seconds after the last file arrives in or leaves the
open folder; "All on" is withdrawn the moment a file arrives, and a
count overtaken by arrivals is dropped, so the button never says all is
there over frames that came since.

**Left.** During a steady import no count lands until the files stop.
With two archives and one away, the button can say "All on" the one
that answered. Edits made before a frame is indexed, or by another
program, are not owed and not marked. All roots and collections have no
cloud.
