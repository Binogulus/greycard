# Local-filesystem publish targets

`greycard publish` keeps a local exported folder in sync with a source
folder of frames edited in greycard (issue #901). The core store,
planner, and runner live in `greycard_engine::publish` so a future
"Publish to" panel in `greycard-ui` can reuse them without duplicating
logic; v1 exposes them through the CLI alone and supports folders only.

## On disk

Target definitions (`targets.json`) and per-target manifests
(`manifests/<slug>-<hash>.json`) live under greycard's data folder in
`publish/`, beside `collections/` (`Library::data_dir()`). The manifest
is a record of published outputs rather than a user setting, and keeping
it out of the destination folder leaves the exported pictures free of
dotfiles.

Each manifest entry records the frame's relative source path, optional
version id, export fingerprint (`fingerprint::of`), byte size, BLAKE3
hash, mtime, and publish timestamp. The manifest is written atomically
after each exported frame and after each removal, so `Ctrl+C` loses no
completed work. An exclusive lock file (`manifests/<slug>-<hash>.lock`)
refuses concurrent runs on the same target, `targets.lock` serializes
store updates, and `Store::add` refuses two targets sharing or nesting
their destination folders.

Replacing a target with `publish add --force` keeps its existing
manifest when the destination folder is unchanged (warning if the source
folder changed with `--remove` on, since the next run will delete old
files) and clears the manifest when the destination changes (leaving
files in the old folder untouched on disk). A destination that is the
source folder or lies inside it is always refused, so exported files can
never become source frames of a later run.

## Ownership, overwrites, and removals

Overwrites follow §1024. The export preset's *If file exists* setting is
ignored; publish always runs under `OnExists::OverwriteIfChanged` with
`Frame::ours` and `Frame::ours_beside` populated from both the frame's
sidecar and the publish manifest. A file at the destination is replaced
in place only when its size and BLAKE3 hash prove this target wrote it;
an unrelated or externally modified file lands beside it through the
no-replace rename. Manifest entries are matched by `(source, version)`
so a frame that landed beside a foreign file (such as `a-1.png` beside
`a.png`) is recognized on later runs, updated in place, and never
removed as stale.

Planning reads sidecars through `read_sidecar_fresh` (never writing
`.gcd` files during `status` or `--dry-run`) after checking
`Sidecar::look` and `Library::owed_from` as `greycard export` does.
`{folder}` in the export Name reads `roots.json` the same way in both
`status` and `run`, stopping if `roots.json` is unreadable.

Removals are opt-in per target (`--remove`, off by default, and
suppressible for a single run with `--no-remove`; `--remove` deletes
files for good, not to the trash) and guarded against accidental loss:

- **Missing, unreadable, or empty source (or subfolder, or broken
  link).** If the source folder, any subfolder walked under
  `--recursive`, or any symlink in the source cannot be reached, or if
  the source or a subfolder that previously had published files is now
  empty (as with an unmounted drive), nothing is removed and the run
  fails.
- **Missing or unmounted destination.** If the manifest already tracks
  published files and the destination folder is missing or contains none
  of the tracked files, the run stops instead of re-exporting into an
  unmounted mount point.
- **Filter matching nothing or `--no-sidecars` with a filter.** If a
  target's filter or version name leaves out every frame in the source,
  the run stops with an error (as `greycard export` does) and removes
  nothing. `--no-sidecars` is refused on targets with a filter or
  version name.
- **Unreachable or unreadable sidecar.** A frame whose `.gcd` cannot be
  reached or read, or whose edit is still owed from a move, fails the
  run and its published file and manifest entry are left untouched.
- **Failed, canceled, or unfinished export.** If an export fails, is
  canceled, or stops before the set finishes, its older published file
  is kept on disk and the run exits with code 1.
- **Externally modified published file.** Before deleting a tracked file
  from the destination, its size and BLAKE3 hash are verified against
  the manifest. If another program modified it since, it is left on disk
  with a warning and dropped from the manifest.
- **Empty folders and untracked files.** Files not recorded in the
  manifest are never touched, and only empty parent folders of files
  actually removed by publish are pruned.

Planning checks `fingerprint`, size, and mtime (with a 2-second window
for FUSE/rclone/FAT timestamp granularity) by default so inspecting a
destination on a network or rclone mount does not download every
unchanged file; `--verify` hashes every destination file during `status`
and `run`. Destructive operations (replace and remove) always verify the
hash before acting.
