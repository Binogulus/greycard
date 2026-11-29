# §769. One read a frame on a share's first pass (2026-11-28)

A first pass over a share whose raws have another program's XMP
beside them took about a second a frame (issue 231). The reads ahead
ran four at a time, but the take that follows them, where the XMP's
edit becomes our own sidecar, ran one frame after another through
readers that knew nothing of the pass. We counted them: each frame's
XMP was read seven times, the raw's metadata four times (the whole
file, for anything but a CR3), and the folder listed seven times.

**Kept reads.** `greycard_core::kept` is a scope a thread can hold.
While one is in place, a folder's names, a small file's bytes, and a
raw's metadata pieces go to the disk once and are answered from
memory after. With none in place every reader reads the disk as
before, so the develop path and local passes are untouched. The
scope is made by the read ahead and handed, whole, to that frame's
take; it never outlives the frame. A file written into place is
forgotten, with its folder's listing, so nothing kept is read back
after a write.

**The take beside the reads.** Over a share the take runs on its own
thread and its answer is laid on the frame's row before the batch is
written, so the serial part is the decisions and the database. It
still starts only after the plan, the move check, and the carry: a
take begun earlier could write a sidecar that blocks a moved frame's
carry. A local disk keeps the serial take.

**One budget.** Takes and reads ahead share the four reads at once
that an earlier measurement on a NAS settled on (`far.rs`). Takes on
top of the reads were quicker in the test (1.6 s against 2.4 s for eight frames
at 200 ms a read; the serial take took 21.8 s), but that test models
latency, not a disk seeking, so we kept the measured limit.

**A take that goes unanswered** stops the pass at its frame, as an
unanswered read does. Rows before it are written, the errors and the
carried count go back to where they were, and the takes still out
are counted as reads given up on, so the share is asked nothing new
until each returns. A later frame's sidecar written without its row
is read as an edit by the next pass and is not taken twice.

Per frame now: one XMP read, one metadata read, two listings (before
and after the sidecar is written). The second listing is a round
trip we could save by amending the kept listing instead of dropping
it.
