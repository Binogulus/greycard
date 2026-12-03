# Subfolders in the export Name pattern

The export sheet's **Name** pattern can already combine EXIF fields and literal text (`{date:%Y}`, `{camera}`, `{seq}`, `{name}`), and the **Subfolder** field puts exports into one fixed folder beside each frame. Organizing an export tree by shoot date or camera — for example `/{date:%Y}/{camera}/{name}` — was not possible because `naming::export_stem` replaced `/` and `\` with `_` (issue 293).

**Per-segment cleaning.** `naming::export_stem` now splits the filled pattern on `/` and `\` and cleans each segment independently with `naming::safe`, the same rule import's `naming::folders` already uses:

- Leading separators and empty or dot-only segments (`..`, `.`) are dropped, so a pattern can never escape the destination folder or turn into an absolute path.
- A trailing separator or an empty final filename segment (such as `/{date:%Y}/` or `{date:%Y}/...`) returns `PatternError::Empty`, highlighting the preview in yellow and falling back to `{name}` on export.
- Slashes inside EXIF token values (such as a camera model containing `/`) are still replaced with `_` in `fill`, so only separators written in the pattern itself create subfolders.

**Naming and writing.** `queue::named_as` splits the returned stem at the last `/`, pushes each directory segment onto the destination folder, and appends any version suffix (`-Warm`) and collision counter (`-1`, `-2`) to the file stem alone. When exporting beside the source with a pattern that names a subfolder, the `.greycard.` infix is not added since the file lands in a subfolder rather than beside the source itself.

In `worker/engine.rs`, missing subfolders under the destination are created on write and recorded in `made_dirs` so a canceled frame cleans up any empty folders it created. When exporting to a chosen root folder (`set.folder`), subfolders are created only when that root already exists, keeping the safeguard against recreating an unmounted drive on disk.

**Preview.** `deliver::name_example` shows the path relative to the base export folder (such as `2026/Canon EOS R5/IMG_0001.jpg`) rather than the bare file name, so the folder layout is visible as the pattern is typed.
