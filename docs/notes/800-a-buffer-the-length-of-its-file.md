# §800. A buffer the length of its file (2026-12-04)

Issue 251.

## What the buffer was

rawler reads a raw from one slice the file's length. To read a raw's
metadata from a few hundred KB, the index, the previews, and the ratings
gave it a buffer the file's length (`vec![0; len]`) with only the
metadata's pieces read into it. The file's ends and a CR3's or RAF's
preview were read the same way. On Linux this costs what is read: a
large zeroed allocation is a fresh mapping, and the pages nobody writes
are never touched. The comment beside it said so, and on Linux it was
true.

## Why it cost everything on a Mac

On macOS, with 100 MP raws (about 100 MB a file), memory climbed to
96 GB while the library's background passes ran. The footprint showed
hundreds of "Malloc Large" regions of about 100 MB. We reason that
macOS's allocator keeps freed large blocks and hands them out again.
Asked for zeros, it must then write them: every page of the block is
dirtied, though the reader reads a few hundred KB. That cause is
reasoned, not reproduced: not yet measured on a Mac. It also
leaves one thing unexplained. About twenty readers at once (thumbnails,
focus scores, network reads, the index's lanes) cannot account for
hundreds of regions alive at once, so either the allocator keeps far
more than we think, or something else holds them.

Two more costs fed it. A row whose maker's tags would not read was read
again at every pass, and a sync client touching files starts passes
often. And a mosaic or preview read of any raw but a CR3, a RAF, or a
3FR reads the whole file, dirty by necessity.

## The pool

The buffers are now ours, not the allocator's (`decode::buffers`). A
buffer is allocated once as zeros, so the system hands over untouched
pages, and is kept in a pool, never returned to the allocator while
pooled. At rest it is all zeros. A reader takes one whose capacity
fits and records each range it writes. On its return exactly those
ranges are zeroed: the only dirty pages are the ones a read wrote,
zeroed in place, not faulted in again. Capacities round up to 16 MiB,
so a folder of mixed sizes reuses them. rawler gets the buffer behind
an `Arc` and we take it back with `Arc::try_unwrap`. One the decoder
still holds a share of is let go, not pooled, and counted in the log.

The buffer's length is set to the file's by truncating, and set back
to its capacity on return with `set_len`. That is sound because the
bytes past the length were zeroed at allocation, nothing writes them
since (rawler's view is read-only and ours stops at the length), and
truncating a `u8` writes nothing.

## The gate and its budget

The bytes of buffers alive at once, pooled ones included, are held to a
budget: the smaller of 2 GiB and a sixteenth of physical memory, which
the editor gives at start; 2 GiB without it. A file read whole counts
its size. A reader past the budget waits its turn, first come first
served, and one buffer larger than the budget is let through alone. A
waiter lets pooled buffers go only when that makes its room; otherwise
they stay pooled and counted. A buffer over half the budget is not
pooled. A pooled buffer goes after 30 s unused: at the next take or
return, or at the editor's one-second settings tick and the index's
two-second log tick, whichever comes first. All go when a background
pass ends.

Some readers never wait. A thread that already holds a buffer would
wait on itself. Reads on any rayon pool are ungated, since the holder's
decode may be waiting on that pool: in the app these are rayon's global
pool (a thread a core) and the reduced develops' pool (a quarter of the
cores, two to eight), so their thread counts bound them. The frame the
user is looking at runs under `decode::foreground`: the mosaic read
beside an open, its fallback on the window's thread, the develop view's
stand-in, a compare's tiles, the loupe's frames on screen, and the
frame each side of the one shown, the next an arrow shows. These
are counted, and may take the total past the budget by their own
buffers.

The loupe's farther reads ahead never wait either: a cull thread takes
its place at the gate first with `decode::reserve`, which never waits.
It is had whenever the read fits the room left, whoever waits in the
line: a read ahead is small and brief, and a reader in the line loses
at most that room for one read. When it does not fit, the read ahead
steps aside, back at the head of its list, and is asked again after
100 ms or at the next want. A cull thread so never sits at the gate,
and takes a frame on screen first wherever it is in the list. Culling
keeps its pace behind a busy library pass.

Two kinds are set aside from the count, never waiting: a network
mount's reads (`decode::aside`), already held to four at once and timed
by their own 20 s limit, and the pieces a pass's read ahead keeps for a
later Lightroom take. The log counts them apart.

A buffer may never come back, on a dying disk or a hung share. So the
reader at the head of the line, 10 s after it reached the head, goes
through, counted as "let through", and the next reader's 10 s begin.
The clock starts at the head, not at arrival: timed from arrival, a
backlog older than 10 s would go through all at once. A reader waiting
at the gate beats its pass's read beat, so a watched pass is not taken
for one that stopped answering.

The worst case in file-length buffers: the budget, plus at most one
reader let through each 10 s while a holder is out, plus the exempt
readers (foreground, a holder's second, rayon workers, network reads),
plus the two files beside the frame shown, all capped by the threads that read times the largest file, rounded up
to 16 MiB. Pieces kept for takes and buffers the decoder kept past
their return come on top.

## Reads that failed

A read of the maker's tags that completed and found nothing is
remembered in the row (`style_failed`, schema 24) under the build's
version. It is not made again until the file changes or another build
reads it, once. A read cut short by an I/O error is the disk's, not the
file's. It no longer marks the mosaic `unknown`. A new file's probe cut
short still writes the row, so the grid shows the frame, marked
`exif_unread` (schema 24); it is probed again, its hash and focus kept.
A probe again that the file refuses keeps the row's EXIF and clears
the mark.
Each is asked again after a wait that doubles from a minute to an hour.
The same step marks Panasonic and Olympus or OM rows with no lens, read
once for the lens names newer readers find. A share that stops answering goes the way it went before:
the pass gives the share up until it answers.

## What we still do not know

Whether the pool alone brings a Mac's footprint down; whether something
holds the buffers we have not found; and what the allocator does with
the whole-file reads, which we count but do not pool.

A Mac tester reads `index: file-length buffers: ...`, logged every two
seconds while a pass runs, beside the footprint Activity Monitor shows:

- *out*, *aside*, and *pooled*: their MiB summed is what we hold. A
  footprint far past that sum is memory held elsewhere.
- *peak* near *budget*, and *waits* climbing: the gate is working.
- *kept by the decoder* climbing: rawler holds buffers past their read,
  and those go to the allocator, not the pool.
- *let through* above zero: a read held a buffer 10 s or more, a slow
  or failing disk.

The cleaner end state needs no pool. It waits on one function in
rawler: a `RawSource` made from a memory map the caller built
(`memmap2::Mmap`), beside the one made from an `Arc<Vec<u8>>`. With it
the buffer becomes an anonymous mapping, untouched where nothing was
read, and gone when dropped.
