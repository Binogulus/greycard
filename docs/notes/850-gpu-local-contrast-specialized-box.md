# §850. Radius-specialized and fused GPU local-contrast box filters

Separable box means accounted for roughly half of GPU local-contrast
runtime because dynamic window loops in `local_contrast.wgsl` receive
Naga loop-bound guards and are not unrolled by drivers, and small-radius
guided filters (Texture and Clarity's low-pass) paid extra full-frame
texture round-trips per pass.

## What changed

- **Radius-specialized separable box shaders (`local_contrast_box.wgsl`).**
  A template expanded per radius with unrolled workgroup loads and
  window summations. Both entry points for a radius are compiled from a
  single shared shader module inside `scoped(...)` and reused across
  runs. The generic `box_rows`/`box_cols` kernels remain in
  `local_contrast.wgsl` (compiled once with the context) as a fallback
  while a radius's specialized pipelines compile in the background.
- **Fused small-radius box mean and guided-filter moments
  (`local_contrast_fused_box.wgsl`, `local_contrast_fused_moments.wgsl`).**
  For radii `<= 8` (covering Texture's entire range up to 16384 px),
  a workgroup patch plus its halo fits within the 16 KiB WebGPU default
  workgroup storage limit (`WORKGROUP_FLOATS = 4096`):
  - `box_mean` computes horizontal and vertical box means in shared
    memory without an intermediate scratch plane (Clarity's low-pass
    drops from 4 dispatches to 2).
  - `moments` computes window mean, mean of squares, variance, slope,
    and intercept in a single dispatch, reducing Texture's guided filter
    from 9 dispatches (4 separable box means + `coefficients`) to 3.
  Each fused kernel lives in its own module so per-module workgroup
  storage stays under 16 KiB and `box_mean` declares no unused bindings.
- **Same output as before.** Metal compiles with fast math and may
  regroup a chain of additions once it is written out. Every window
  sum's additions, and the guided filter's two means, go through
  `pinned()`, which XORs the bits with a zero the compiler cannot prove
  is zero, so they keep the order of the loops they replace. The result
  is bit-identical to the previous kernels' rather than merely within
  the reference's tolerance.

## Background compilation

Compiling radius-specialized shaders synchronously stalled the first run
at each new image size: 50–110 ms on an RTX 5070 Ti and ~340 ms per
radius on an M1 Pro (where Metal's compiler is slow on the unrolled
source)—far more than the few milliseconds saved on a single run.

Specialized pipelines are therefore compiled asynchronously on a single
lazily-spawned background worker thread (`KernelBuild::Behind`, the
default, configurable via `Context::set_local_contrast_kernels`,
mirroring `VariantBuild::Behind` in `greycard-viewport`):

- Until a radius's specialized pipeline is ready, runs fall back to the
  generic dynamic `box_rows`/`box_cols` passes in `local_contrast.wgsl`
  (without compiling unused separable `Box` kernels for fused radii
  `<= 8`).
- Both paths compute identical arithmetic in identical order and produce
  bit-identical output (`specialized_kernels_match_generic_fallback_to_the_bit`
  and `background_kernel_build_matches_dynamic_fallback`).
- If the device rejects a specialized shader, the error is logged, the
  radius is marked failed, and subsequent runs stay on the generic
  passes.
- `KernelBuild::AtOnce` compiles synchronously (used by the integration
  tests); `KernelBuild::Off` disables specialized compilation.
- Dropping `Pipelines` closes the worker's job channel (skipping queued
  unstarted compilations) and joins the single worker thread.

Timing across eight fresh image sizes with all three sliders enabled
(64 px short edge so compile latency dominates first runs):

| M1 Pro (Metal) | First run (each) | 8 first runs | 8 warm runs |
|---|---:|---:|---:|
| Generic only (`Off`) | 2.6–6.0 ms | 25–33 ms | 41–43 ms |
| Background compile (`Behind`) | 2.9–15 ms | 33–51 ms | 27–28 ms |
| Synchronous compile (`AtOnce`) | 337–776 ms | 3.1–3.5 s | 29 ms |

| RTX 5070 Ti (cold driver cache) | 8 first runs (Vulkan) | 8 first runs (DX12) |
|---|---:|---:|
| Generic only (`Off`) | 6 ms | 7 ms |
| Background compile (`Behind`) | 8–9 ms | 12–16 ms |
| Synchronous compile (`AtOnce`) | 570–693 ms | 1249–1344 ms |

## Verification

- `cargo fmt --check` and `cargo clippy -p greycard-gpu --all-targets -- -D warnings`.
- Unit tests Naga-validate all generated separable and fused shaders,
  assert all template placeholders expand, verify `Params` offsets
  across all templates, and verify shared-memory bounds up to
  `MAX_RADIUS`.
- Integration tests in `crates/greycard-gpu/tests/local_contrast.rs`
  (including deterministic boundary tests at Clarity radii `8` and `9`
  and Texture radii `4` and `8`)
  verify agreement with the `f64` reference within `5e-5` relative.
- On a 102 MP frame, Texture, Clarity, and all three together hash
  bit-identical to the previous kernels' output.
- On M1 Pro (Texture and Clarity at 0.3, best of 5), total GPU local
  contrast drops from 0.52 s to 0.30 s at 102 MP and 0.104 s to 0.064 s
  at 24 MP.
