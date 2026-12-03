# §790. Looks in subfolders (2026-12-02)

The look folder is read with its subfolders, and the LOOK list shows
them as a tree (issues 224 and 262). A look's group is the folder the
user put it in; nothing is written into the files.

## The walk

The look folder is walked as the profile folder is (§662), by the same
`profile_folder::walk` within the same bounds: 8 folders deep, 50,000
files and folders looked at, 20,000 tables kept. Links are followed, a
folder already walked is walked once, hidden folders are skipped, and a
device, a pipe, or a broken link named like a table is never opened,
neither by the listing nor when an edit names it (§662).
The walk takes a list of extensions now, since a look is a `.cube` or a
HaldCLUT `.png`; the camera and lens profiles pass one each.

A look is named by its path under the folder without its extension,
folders joined by `/` on every system, as a profile is. A table at the
top keeps its bare file name, so every edit and preset written before
reads as it did. `look::is_a_name` takes folders now, each a plain part
of a path: nothing empty, no `.` or `..`, no `\`, no root, no drive,
and, as before, no two dots in a row anywhere. Every path to a table is
built from a checked name, part by part, under the folder. A file whose
path fails that is not listed, where it used to be listed and never
applied.

An edit naming a look that has since moved to another folder does not
follow it: it shows as missing, as a profile does (§662). An older
greycard reading an edit that names a look in a folder refuses the name
and renders without the look, saying so in the log; the name stays in
the sidecar.

## What a listing costs

The listing read every file's header at each open of the section. A
header is now kept by path with the file's length and clock, and read
again when either moved, or while the clock is under two seconds old (a
refit of the same length inside one tick of the file system's time, as
`key::contents` has it). Headers of files no longer listed are let go.
A thread at start reads them ahead, after the camera profiles'. A
listing after that is the walk and a `stat` a file, still on the
window's thread; holding it as the profile listing is held (§708) is
still the roadmap's.

`grouped` asked `tables_of`, a pass over the whole directory, for every
row; it now gathers each look's tables once. Five thousand looks at one
level are one pass.

A `.cube` with no size line in its first 64 KiB is read whole, and
`.cube` is other programs' extension too (a Gaussian density is one, by
the gigabyte). A linked folder makes meeting one likelier, so a `.cube`
over 256 MB, over twice the largest table this build reads, is refused
unread.

## The tree

The general looks (everything but the fitted ones, which still group by
body wherever their file is) are laid out as their folders hold them: a
heading a folder, folded until opened, over its own folders and looks;
the folders first, by name with case aside, then the looks of that
level. With a fitted look present the tree sits under General as
before; with none it is the top of the list. Two folders whose names
differ only in case stay two. A folder's key is its path after a `/`,
which no body's name starts with, so its fold is kept beside the
bodies' in the same map. A folder holding the chosen look is open, and
every folder over it, as a body's group is. A row carries its depth in
place of `indented`, and the panel sets each level in by a triangle's
room and the spacing. No text is new.

A look's label is its title, or its file's name without the folders.

## Rename, Remove, and Refit

Each acts on the look's own folder. Rename takes a bare name, keeps the
folder, and is refused only by the names of that folder; Remove lists
and takes that folder's files. Neither is offered for a look behind a
link: the folder's canonical path must be the look folder's canonical
path with the look's folders after it, so what another place holds is
never renamed or deleted through the list, as a file that is itself a
link already was not. The look folder itself may be a link.

The match's plan reads the subfolders (`existing_in`), so a refit of a
look in a folder finds its tables there, writes beside them, and leaves
alone a table the match did not write, or one that will not read. The
title it writes is the file's name without the folder.

## The keys

`keys_made_under` takes in the looks in subfolders (name, length,
clock), so a refit or a replaced table there settles the index's keys
again. With no look in a subfolder the answer is the one it was, so
nothing is settled again by this build alone. The profile folder's
subfolders are still left out (§725).

## Left

- The fitted looks in a subfolder of their own (issue 262): the next
  pull request.
- A look named by its file rather than its `TITLE` (issue 224).
- A name of another case than the file's extension (`Real.CUBE`) is
  listed and not found where case counts, as before; the profiles look
  it up (§662).
