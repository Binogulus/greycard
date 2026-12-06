# §827. The fields outside the states take a level (2026-12-06)

0.14.0 added the location's four words to the meta (`sublocation`,
`city`, `state`, `country`) and the times they were set. They sit
beside the states, where neither the census (§763) nor the feature
levels looked, so a 0.14.0 file holding them was written at write
floor 10. A 0.13 build (schema 10, no levels) opens such a file to
write, reads the meta without the four, and drops them on its next
save: words the user typed, lost on a folder two versions share.
An outside review found it.

**What 0.13 honors.** 0.13.0 and 0.13.1 open a file read-only when its
write floor passes 10, and never remove, move over, or write over one
whose head says so (`Sidecar::from_value`, `writable`,
`by_newer_build` at the tag). Nothing else it does can be steered. So
the fix is a floor, not a new key: a file holding the location is
written at level 11.

**Why 11.** The four landed before the first level was handed out
(Grain's Roughness, 11), so every build that knows 11 knows them. They
share 11 rather than take 18, which would have made 0.14.0, which reads
and writes them, open these files read-only too. A field from now on
takes the next level; the levels test names this one share and refuses
any other.

**What holds it.** Any of the four not empty, or any of their times set.
A word cleared keeps its time, which a join reads to keep it cleared
against a copy that still has it, and 0.13 would drop that time too. So
a file whose location was ever set stays at 11.

**The file levels.** `levels::FILE_LEVELS` beside `LEVELS`: a level, a
name, and what holds it of the whole sidecar. `Sidecar::floors` takes
the higher of the states' and the file's.

**Before floors.** A file with no state was already one 0.12 reads and
writes, and the stop (a state at 10 as its history) was added only for
a key 0.12 does not know at the top. A key inside the meta it knows
slipped past. (0.12 refuses a state past 9 with `Error::Newer`:
`git show v0.12.0:crates/greycard-edit/src/migration.rs`, line 171.) The stop now also follows the file's own write floor, so
a located file with no state is one 0.12 refuses.

**The census.** `sidecar/census.rs` takes apart, with no `..`, every
type a sidecar writes outside its states (the sidecar, a line, a
history entry's records, a snapshot, a version, an export, a hand-over,
the meta, its times, Lightroom's laid meta, the XMP marks, the shape,
the floors, the stop, a time and a revision), the writers' own structs
beside them, so a key made at the write from no field is entered too,
and matches the meta's two enums with no catch-all arm. A source's
position is held to two numbers. A field added does not compile until
it is entered, and then fails until it has its line in `LATER`: a
level, from `FILE_LEVELS`, or why an older build may drop it. `AT_TEN`
is what schema 10 writes and is never added to. A full sidecar, with
its states and without, read and written back, holds the census to the
keys serde writes; each field with a level, set alone (a time alone
too), raises the floor to it.

0.14.0's other fields outside the states are dropped by 0.13, by
decision:

- a hand-over's records (`handed_over`): the history shows one fewer
  row;
- Clear history's tombstones (`cleared`): an older build's save drops
  them, so a join with a copy that still holds the cleared states brings
  that history back. Nothing typed is lost; a clear is undone;
- an export's proofs (`fingerprint`, `bytes`, `hash`): with none,
  `queue::ours` knows no record of the file there, so the window asks
  before writing over it, as over any file it did not write, and a set
  answered Keep both writes beside it as `name-1.jpg`;
- an XMP mark's `place`: the packet's location is taken once more.

We checked the list against 0.13.0 itself, built at its tag, reading a
sidecar with every field and writing it back: it drops these and the
location, and nothing else.

**Which versions do what.**

| File | 0.12 | 0.13 | 0.14.0 | This build |
|---|---|---|---|---|
| A location, written by 0.14.0 (floor 10) | refuses if any state; else writes, location lost | writes, location lost | writes | writes, at 11 |
| A location, written here (floor 11) | refuses | read-only | writes, at 10 | writes |
| Never located | as before | as before | as before | as before |

0.14.0 writes its own floor, from its states alone, so a file it saves
again is at 10 until this build saves it. The guard holds only once
every machine sharing a folder runs a build with this fix. Nothing a file renders or
holds changes, and the sidecar's `VERSION` stays at 10.

**Not built: carrying unknown keys.** A newer build's keys this one
does not know are still read past and dropped (§734's "carried through"
item). The design, for when it is built:

- At the read, the top-level keys none of this build's census names go
  into `Sidecar::extra`, a map written back after the known keys,
  floors first as ever. Inside a line, a version, the meta, and an
  entry each the same, with their own map; a state's are the state
  census's business and stay out.
- Only a file whose floors let this build write it carries any: a key
  the newer build could not lose is behind its floor already. What is
  carried is what that build marked as droppable, so a carried value
  must never be worse than none.
- That is the catch: a carried value can be stale. One copy's newer
  build updates a key, another copy's older build carries the old
  value, and a join takes the older build's as the later save. So the
  newer build must treat a carried key as its own droppable kind: a
  hint checked against what it proves (as an export's proofs are), or
  stamped with the revision it was written at and ignored when that
  revision is not the file's last by that build.
- A join takes the union of the two copies' maps, the later save's on
  a clash; a checked save keeps the disk's where this copy has none.
- `Sidecar`'s equality, the revision hash, and the fuzz round trip
  include the map.

It is not built because nothing needs it yet: every field a later build
adds that an older one must keep takes a level and is never written by
the older build at all.
