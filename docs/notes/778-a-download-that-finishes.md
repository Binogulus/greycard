# §778. A download that finishes (2026-11-30)

A tester on a line under 1 Mbps could fetch no model: the connection
dropped partway, and the next try began at zero. A part was kept and
resumed only for a file over 256 MiB (§405), for its cost and no
other reason, and nothing tried again by itself. Most models are 5 to
200 MB.

**Every part is kept, and named for its file's hash.** A connection
or a read that fails leaves `<name>.<12 hex of the hash>.part`, at any
size, and the next fetch asks for the rest with `Range`. The hash in
the name means a part is resumed only into the revision it was begun
for; a part of another revision is removed. A part that does not hash
is removed and the file fetched once more from nothing. Parts untouched
for thirty days go at startup.

**A fetch tries again by itself.** A dropped body, a stall, a 5xx, a
408, or a 429 is asked again from where the part ends, after a pause
of one to eight seconds. It gives up after five tries that together
added less than 64 KiB, the part kept; a line that brings 13 KB a
connection finishes unattended, and a worse one gets further at each
click. The store's agent had no timeout at all; it now allows thirty
seconds to connect and sixty for each read, and no limit on the whole,
so a slow steady download is never cut.

**A budget, because the counters were wrong three times.** Three
reviews each scripted a server that made one fetch download without
end: a file not the registry's size, a short body with no length, a
start-over lost between two failures. So a fetch also carries two
plain totals that no path goes round, counted where a request is sent
and where a byte is read: at most twice the file plus 1 MiB received,
and a cap on requests a slow line cannot reach. A size that differs
from the registry's is an error at once, from the headers. A table of
1,344 broken servers runs with the tests, each fetch to end inside the
budget and any success to hold the right bytes.

**Redirects are ours.** The HTTP library followed them inside one
call and read each redirect's body uncounted, and every real download
redirects. We follow them: each hop counted, five at most, no body of
a redirect read, the `Range` carried along, a `Location` resolved as
RFC 3986 says with its query untouched, and https never left.

**One fetch of a file at a time.** Two windows, or the window and the
command line, appended to one part. A fetch now holds a lock file
under `.locks` in the store, and one that waits shows the other's
progress and finds the file there when its turn comes. Where the file
system will not lock, the fetch goes on without, says so once in the
log, and hashes the part again from disk before it is taken.

**The hash runs along.** Each resume read the whole part back to hash
it, a cost that grows with the square of the drops. The hash is
carried across a fetch's tries and the part read once.

**Checked against the hosts.** A Hugging Face file and a GitHub
release asset, each whole and then from a part: both redirect to
another host, both answer the range, and the resumed fetch received
only what was missing.
