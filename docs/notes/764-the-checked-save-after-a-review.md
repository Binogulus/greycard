# §764. The checked save, after a review (2026-11-28)

An outside review read the checked save (the save that looks at the
file on disk before it writes) and found three things. All three
were so.

**A joined save dropped the owed turn.** A frame whose XMP asks for a
turn it cannot yet be measured for holds the turn as owed, beside the
mark that says the packet was taken. The save's meta join carried the
mark and left the owed turn behind, so a file could say "packet
taken" with nothing owed: the frame never turned, and a marked packet
is not read again. An adoption that changed only the mark and the
owed turn was not seen as a change at all. Both now travel through
the join, which takes the save's meta apart whole, with no `..`, so
a new field of the sidecar is a decision there.

**Which copy's owed turn wins.** Under one mark, a copy that owes the
turn keeps it unless the other copy's word on the turn is the later
one: it went on from the owing copy's stamp, or has the later time.
For that to be told, taking an owed turn off always stamps the turn
at the next save, even when the frame ends where it began (made, and
turned back by hand). A copy that took the packet and could not read
its turn carries no such stamp, and neither does a file 0.13.0
wrote, so there the owed turn stays: the safe side. A clock wrong
between two computers can lose the packet's turn, never one made by
hand.

**The unchecked save had ten callers.** Five now save checked: the
export's record, RawTherapee's and the Lightroom catalog's takes, a
preset laid from the command line, and culling's unreject, each of
which had read the file just before. The Lightroom develop taken
from an XMP is checked too, against the read it made. Four stay
unchecked, each for a reason written at the call (the archive's
join, which knows neither file's read; a look's rename; a merge's
first sidecar), under the name `save_unchecked`.

**An export record is meta.** A command-line export of a frame open
in the window made the window's next save a conflict, its copy kept
beside the file, because a record counted as a change to the lines.
It changes no state, so it joins as a rating does: records by their
state, in one order (time, then file) so two writers' files settle
to the same bytes. An export from the command line of a frame nobody
has developed records only that it was exported, and plants no first
state; the window's own export of a frame it holds records it as
before.

**Left.** Three copies joined in some orders can still leave a turn
owed that another order clears, 2 walks in 400 (roadmap). Copies
kept beside a file are capped at four, the oldest removed with a
line in the log and no word in the window (roadmap).
