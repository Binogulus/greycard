# §762. An export's file, written beside the next develop (2026-11-28)

§761 found a third of a batch's time on a GPU in what follows each
develop: the CPU's finish, then the encode and the write, one frame
at a time with the card idle. The encode and the write now run on a
writer thread while the worker develops the next frame.

**Only the encode and the write moved.** We tried the finish there
too. The batch took as long (328 against 330 s), the next develop
slowed by what was saved, and the peak rose by 1 GB for the frame's
floats: the finish already runs on every core, so beside a develop it
only takes cores from it.

**One frame waits, never two.** The worker hands a frame over only
when the one before is written and said, so what is held beside a
develop is one frame's output pixels and its encoded file. A frame
that writes nothing (canceled, skipped, failed in its develop) is
said after the one being written, so frames are said in their order,
each after its file is whole, and the set's end after the last. A
set queued behind another waits for the first's last file before it
takes a name, so Skip and Increment see what is on disk.

**Memory decides each hand-off.** The worker reads what the system
says is free. It hands the frame over when that covers the held
frame, the next develop at the frame's own size, and 2 GiB beside;
otherwise, or where the system will not say, the frame is written
before the next begins, as before, with a line in the log. A 24 MP
JPEG needs about 3.3 GB free with a discrete card and 4.6 GB on
unified memory; a 61 MP 16-bit TIFF 5.4 and 8.9 GB, so a 16 GB Mac
writes that one in line.

**Stop writes what was begun.** A frame whose start was said is
written; stopped while one frame encodes and the next develops, both
are, one more than before in that moment.

**What it saves** (release builds, the median of three):

| Batch | Before | After |
|---|---|---|
| 60 typical frames, GPU | 360 s | 340 s |
| 117 mixed frames, GPU | 383 s | 334 s |
| 54 plain frames, no GPU | 141 s | 121 s |

The saving is the batch's whole encode and write; the develop is no
slower. Every JPEG is the same bytes as before but for its dates.
The peak rose by up to 0.5 GB on the mixed batch.

**Not measured:** a batch with no GPU and the learned denoiser, and
TIFF, PNG, and WebP over a real batch (a test holds each to the
frame exported alone, on synthetic frames).

**Left:** the export's file is still written under its final name,
so a quit during a slow write can leave it cut off (roadmap).
