# Local-filesystem publish targets

`greycard publish` keeps a local exported folder synchronized with a
source folder of frames edited in greycard (issue #901). The core store,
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
completed work.

Replacing a target with `publish add --force` keeps its existing
manifest when the destination folder is unchanged (so already-published
files stay tracked) and clears the manifest when the destination changes
(leaving files in the old folder untouched on disk). A destination that
is the source folder or lies inside it is always refused, so exported
files can never become source frames of a later run.

## Ownership, overwrites, and removals

Overwrites follow §1024. The export preset's *If file exists* setting is
ignored; publish always runs under `OnExists::OverwriteIfChanged` with
`Frame::ours` and `Frame::ours_beside` populated from both the frame's
sidecar and the publish manifest. A file at the destination is replaced
in place only when its size and BLAKE3 hash prove this target wrote it;
an unrelated or externally modified file lands beside it through the
no-replace rename.

Removals are opt-in per target (`--remove`, off by default, and
suppressible for a single run with `--no-remove`) and guarded against
accidental mass deletion:

- **Missing, unreadable, or empty source folder (or subfolder).** If the
  source folder—or any subfolder walked under `--recursive`—is gone or
  cannot be read, or if the source suddenly lists zero frames while the
  manifest already tracks published files (as with an unmounted drive),
  nothing is removed and the run fails.
- **Filter matching nothing or `--no-sidecars` with a filter.** If a
  target's filter or version name leaves out every frame in the source,
  the run stops with an error (as `greycard export` does) and removes
  nothing. `--no-sidecars` is refused on targets with a filter or
  version name.
- **Unreadable sidecar.** A frame whose `.gcd` cannot be read fails the
  run and its published file and manifest entry are left untouched.
- **Externally modified published file.** Before deleting a tracked file
  from the destination, its size and BLAKE3 hash are verified against
  the manifest. If another program modified it since, it is left on disk
  with a warning and dropped from the manifest.
- **Untracked files.** Files not recorded in the manifest are never
  touched, so publishing into an existing photo archive is safe.

Planning checks `fingerprint`, size, and mtime (with a 2-second window
for FUSE/rclone/FAT timestamp granularity) by default so inspecting a
destination on a network or rclone mount does not download every
unchanged file; `--verify` hashes every destination file during `status`
and `run`. Destructive operations (replace and remove) always verify the
hash before acting.
