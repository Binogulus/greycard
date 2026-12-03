# §793. The fitted looks in a folder of their own (2026-12-02)

The camera match writes a new look in `looks/fitted`, so tidying your
own LUTs cannot take the fitted ones with them (issue 262). Those
already at the top of `looks` are still read.

## Where a look is written

A run of the match keeps a group's look at `fitted/<body> <style>`,
unless the match's tables for it are at the top of the store and none
is in the folder: those are fitted again where they are, whichever
display curve the run is under. Nothing is moved, so an edit that names
a look at the top keeps its look and takes its refits. A refit from the
LOOK section writes where that look is (`Group::look` is always the
look's whole name now).

The alternative, moving the old tables into the folder at the first
run, would leave every edit that names them, in every sidecar and
preset on every machine, naming a look that is not there: an edit does
not follow a file to another folder (§662). Reading a bare name from
`fitted` when the top has none would mend that and was not done, since
it makes one name two places; it can be added if people want to tidy
old fitted looks away.

A table of the user's own at the top, under a body's name, is no longer
in the way of the fit ("left alone", or replaced with **Replace existing
looks** on): it is not where the match writes, and is not touched
either way. One put inside `fitted` under a body's look's name is as
before: left alone, or written over with **Replace existing looks** on.

The run makes `fitted`, and the look folder, at its first fit. It makes
no other folder of a name, and writes nothing through a link, `fitted`
being one included: the check Rename and Remove make (§791). A folder a
refit names that is not there fails as not found.

## What is shown

Nothing new. A fitted look groups under its body from its header
wherever it is, so the folder itself is not drawn, unless a table in it
has no body that can be read. The match's sheet and its lines say the
look's name without the folder (`Group::label`).

An edit made with a look in the folder stores `fitted/<name>`, so its
sidecar holds level 14 (§791): a greycard from before looks had folders
opens it read-only. An edit that names a look at the top holds nothing
new.

The run's last line names `fitted` when every table it wrote went
there, else the look folder.

## Tests

Where a group's look is kept, case by case; a look at the top fitted
again in place under both curves; a table of the user's at the top not
in the way and not touched, with replace off and on; a refit of a look
in the folder staying in it; the runs' own tests moved to the folder.
The first fit making `fitted`, and the look folder; `fitted` a link,
live or dangling, written nothing through; a refit into a missing
folder failing as not found; the level a fitted look's name holds.
