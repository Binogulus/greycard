# §824. Date parts in an export's Name (2026-12-06)

Issue 297 asks for exports sorted into a year and month tree. The
Name's folders (§792) already make the tree; `{yyyy}`, `{mm}`, and
`{dd}` now give it the capture date's parts, as the import does.
`{yyyy}/{mm}/{date}-{name}` puts each frame under its own year and
month.

The parts use the same shifted capture date as `{date}`, falling
back to the file's modification date, then today, when it is absent.
They ask for the frame's shot and time shift even when `{date}` is not
in the pattern, both in the window and in a headless export. A
previously invalid pattern containing these tokens now names files
with them instead of falling back to `{name}`.

Tests cover separate tokens, a shift across a year, different frames,
the missing-date fallback, the window's indexed and unindexed preview,
and a headless export into the resulting folders.
