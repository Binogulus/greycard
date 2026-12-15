# §862. A frame's key settled under one lock

A frame's key is settled from more than one thread: the window's save
calls `settle_key`, and a thumbnail's or a loupe's `shows` reads the
sidecar and settles it too. `settle_key` used to take the `wants` lock
four times: read the key last shown, ask whether another frame of the
same file may show it, read the row's guess, insert the new `Held`.

Between those, another thread could settle a version of the same file.
The stale-key decision was then made against a `wants` that no longer
matched the one the insert landed in: the version's pictures under the
old key were taken out of the cache while the version showed them, and
the version's own `Held` — written between our read of the row and our
insert — was overwritten, its key forgotten.

## What changed

`settle_key` now holds one `wants` lock for the whole check-and-set:
the old key, the `wanted_elsewhere` answer, the row, the insert, and
the removal of the stale key's pictures all see the same map. The
removal under the lock closes the last window: a version of the same
file settling onto the stale key in between would find its pictures
kept, and then have them taken out. `remove_key` locks only the cache,
and nothing in this file takes the cache and then `wants`, so the
wants → cache order cannot deadlock; a test asserts the removal runs
with `wants` held. `reset` runs the same check-and-remove under one
lock. `shown_key_in` / `wanted_elsewhere_in` work on an already locked
map, so both paths read the same code.

The tests settle two versions of one file from two threads and check
each frame ends at its own key with its row kept, that a settle
records the turn and keeps the row's guess, and — with a cache holding
the shared key's pictures — that two threads exchanging one shared key
between the versions never strip its pictures while a frame that found
them there still shows it.
