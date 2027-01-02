# §1180. Light's Auto on several frames (2027-01-02)

Auto in the Light section worked on the open frame only. With several
frames selected it now sets each raw's own Exposure, Highlights,
Shadows, Whites, and Blacks (issue 896). The white balance's Auto is
not part of this.

**The same light as the button's.** A user who opens a frame, waits
for it to finish, and presses Auto must get what the selection gave.
So nothing is estimated from a thumbnail. The worker develops each
frame as an export does, under the frame's own edit: turned, with its
fills made, its lens blur, and its film. It reads the pixels the
button reads, brings them to half floats as the button's texture
holds them, and hands them to the same function
(`greycard_engine::auto_light`). A test compares the two, on the CPU
and on the GPU, to 0.01 on every slider.

**Where they can still differ.** The button also accepts a picture
whose sharpening or fills are still on the way, so a very early press
can read another picture than the finished one. A picture too large
for the card is reduced on the screen, and the button then reads
other points of it than the worker does.

## One frame at a time

The window keeps the queue, not the worker. It sends the next frame
when the one before has landed. The other jobs give the worker the
whole list at once, but here the user goes on editing the frames that
wait. With one frame out, a Stop, a deletion, or another folder needs
nothing taken back.

Each frame waits with its edit and its turn as they were at the
press. Both are compared again before it is sent and again when its
light lands, on the panel too if the frame is open by then. A
difference leaves the frame alone and counts it. All steps carry the
time of the press, so Ctrl+Z over the session takes them in the order
the user worked in.

What the engine adds to an edit is not a user's change: the denoise
blend from the ISO, which a raw's first open seeds, and the source it
picks for a repair. The press does not write the blend. The frame takes
it with its light, or at its open if that comes first, in its line and
on the panel together. To know the ISO, the metadata of raws never
developed is read on a thread of its own before the run begins, as the
mosaics are for a sync, and kept for the session. The open frame's edit,
and the step each other frame was at, are kept from before that read,
so a change made meanwhile counts as one, on a frame opened meanwhile
too.

The export queue's view shows other files, and none of them may be
edited there. The run waits until the view is left, and the frame in
hand is then developed again. Another folder ends the run at once,
and the status line says so. A single deleted frame counts as
skipped: missing is the word for a file that is gone, and a frame of
another folder, or behind a stack folded since, is not.

A frame short of the card's memory is tried once more after the
worker's models gave the card back, as an export's frame is.

An open or an edit goes ahead of the next frame. It does not cut
short the develop in hand, as it does not cut short an export's, so
an open can wait for one frame.

## What is left alone

JPEGs and other pictures, read-only sidecars, frames whose root is
offline, frames changed or turned since the press, frames no longer
listed, and frames that cannot be read are left as they are. The
status line counts each frame once, by its kind, however often it was
pressed on. A frame whose light is Auto's already counts as set and
gets no step. Quitting drops the frames still waiting; nothing resumes
them.
