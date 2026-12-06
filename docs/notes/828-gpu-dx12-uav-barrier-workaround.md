# §828. Work around missing DX12 UAV barriers after write-only storage textures (2026-12-06)

Under DX12, GPU local contrast and measured chromatic aberration
correction produced corrupted output on large images, with local
contrast varying from run to run. Switching the affected `r32float`
storage-texture bindings from `write` to `read_write` forces `wgpu`'s
DX12 backend to emit the required UAV barrier.

## What failed

- On an RTX 5070 Ti under DX12, `tests/local_contrast.rs` failed in
  10 of 10 runs on `master`, hitting five tests in 9 of 10 runs
  (large picture, wide picture, edge sizes, random settings, and kept
  planes). A 2601×1001 image reached 1.8e-2 relative error (vs 5e-5
  tolerance), and a 16000×13 image reached 0.54 relative error in 16 of
  20 runs with non-deterministic column corruption toward the right edge.
- Clarity and Structure coarse grids were each unstable on their own
  (18–19 of 20 runs); Texture alone never failed. Both FXC and DXC
  failed, and an AMD integrated GPU under DX12 failed as well. WARP,
  Vulkan on the same NVIDIA card, and Mesa lavapipe all passed.
- Both measured-CA tests (`a_correction_measured_on_another_mosaic_matches_the_reference`
  in `tests/ca.rs` and `tests/ca_xtrans.rs`) failed on every DX12 run
  (Bayer mean difference 1.0e-4 vs 1e-6).

## Why

D3D12 requires an explicit UAV barrier to order two compute dispatches
accessing the same texture in `UNORDERED_ACCESS` state. In `wgpu-hal`
30.0.2 (`dx12/command.rs`, `transition_textures`), a UAV barrier is
emitted only when the previous usage was `STORAGE_READ_WRITE`; after a
`STORAGE_WRITE_ONLY` usage, no barrier is emitted when the next dispatch
also binds the texture as a UAV (tracked upstream as
`gfx-rs/wgpu#10632`, still open).

Three pipelines in `greycard-gpu` hit this `write` → `read_write`
sequence within a command buffer:

1. **Local contrast (`local_contrast.wgsl`):** `log_lum`, `box_rows`,
   `box_cols`, `block_sums`, `texture_gain`, and `structure_top` wrote
   planes via `dst`/`dst2`/`dst3` (`write`), followed immediately by
   `coefficients`, `grid_coefficients`, or `grid_divide` binding those
   planes as `read_write`.
2. **Chromatic aberration (`ca.wgsl`):** `blur_lines` wrote factor
   planes via `blur_out` (`write`), followed immediately by
   `apply_factors` binding them as `read_write` (shared by both Bayer
   and X-Trans CA).
3. **Capture sharpen (`sharpen_iterate.wgsl`):** `iterate` wrote `next`
   (`write`), followed in the same compute pass by `check_marked` and
   `commit_rest` binding that texture as `read_write`.

Without the UAV barrier, the second dispatch could read stale data
before the first finished writing.

## What changed

Changed these five `r32float` storage-texture bindings (and their Rust
bind-group layouts) from `write` / `WriteOnly` to `read_write` /
`ReadWrite`:

- `local_contrast.wgsl` (`dst`, `dst2`, `dst3`) and `local_contrast.rs`
- `ca.wgsl` (`blur_out`) and `ca.rs`
- `sharpen_iterate.wgsl` (`next`) and `sharpen.rs`

None of the passes read through these bindings, and `r32float` supports
`read_write` in core WebGPU without extra device features. This is a
temporary workaround that can be reverted once `wgpu` fixes
`gfx-rs/wgpu#10632`.

All other `write` storage-texture bindings in `greycard-gpu` were
audited and left unchanged because every one transitions to a non-UAV
state (`Sampled` or `COPY_SRC`) before its next use:

- `defringe.wgsl` (`dev_out` is read sampled by `apply`; `dst` is final output)
- `denoise.wgsl` (`dst` is always read sampled by the next pass or copied out; `acc` is already `read_write`)
- `dehaze.wgsl`, `lens.wgsl`, `local_contrast.wgsl` (`out_half`/`out_full`), and `sharpen_apply.wgsl` (final outputs only)

## Verification

RTX 5070 Ti (driver 610.88, `wgpu` 30.0.2):

| Suite | Backend | Failing runs before | After |
|---|---|---:|---:|
| `tests/local_contrast.rs` | DX12 | 10 of 10 | 0 of 10 |
| `tests/local_contrast.rs` | Vulkan | 0 of 3 | 0 of 3 |
| Measured-CA tests (Bayer & X-Trans) | DX12 | 5 of 5 | 0 of 5 |

- Debug-build runtime for the 7 previously passing local-contrast tests
  under DX12 was 11.41–11.46 s before vs 11.42–11.67 s after (4 runs);
  full local-contrast suite on Vulkan was 50.3–51.8 s before vs
  50.8–51.3 s after.
- On M1 Pro (Metal), `tests/local_contrast.rs`, `tests/sharpen.rs`, and
  unit tests pass unchanged.
- Note: the two non-measured Bayer CA tests fail under DX12 due to fast
  math in `interpolate_green` (fixed separately), and AMaZE's
  `synthetic_mosaics_match_the_reference` has a separate deterministic
  DX12 failure unrelated to storage textures.
