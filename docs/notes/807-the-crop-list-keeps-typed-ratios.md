# §807. The crop's list keeps the ratios typed in it (2026-12-04)

Issue 280, the second half (the first is §794): a way to add ratios
of one's own, and have them stay.

## The decision

A ratio typed in the Custom box and accepted (Enter, or leaving the
box) joins the Aspect list, between the presets and Custom, latest
first, and is chosen from it with the box put away. Eight at most; the
oldest goes. A ratio typed that is a preset is chosen as that preset
and kept nowhere, and one the box cannot read joins nothing.

They live in `settings.json` as `crop_saved_aspects`, the box's own
spelling ("7:3", "2.5:1"), and are written as one is accepted, as
`crop_last` is. Typing "7/3" or "7x3" keeps "7:3".

A kept ratio is named in the edit by its text. `Aspect::from_name`
reads any name it does not know as a ratio, so "7:3" is the same
aspect as Custom with 7:3 in its box, and a sidecar written either way
reads back the same. A crop whose ratio is in the list shows that
entry; one whose ratio is not (a frame edited elsewhere) shows Custom
with the ratio in the box, as before.

## The list

Slint cannot join two arrays or search one, so the list is built on the
Rust side (`panel::crop::show_aspects`): each entry has its words, for
the box, and its name, for the edit, and the panel asks Rust where a
name stands (`aspect-index-of`). The words of Free, Original, and
Custom are translated by `tr!` there, from the language chosen at the
start, which is when the language takes hold.

## Left for later

There is no way to remove a kept ratio but the eight-entry limit. A row
with a delete in the list is a new control, so it waits to be asked
for.
