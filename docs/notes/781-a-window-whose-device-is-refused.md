# §781. A window whose device is refused (2026-11-30)

Issue 288.

## The cause

Slint's adapter select only looks at the adapters. The window's
device and surface are made later, in the event loop, as the window
is first shown. On an old Intel GPU on Windows the select succeeds
and the driver then refuses the device, on Vulkan and on DX12 alike;
the loop ends in an error or a panic, and greycard never shows a
window. Our software fallback ran only when the select itself failed.

## The decision

Slint 1.19 cannot select a second time in one process, so greycard
starts itself again, as it already does when a device is lost
(`gpu_lost`), onto the next rung of a ladder: DX12 on Windows where
it lists a GPU and was not the rung just refused, else the software
adapter (WARP, lavapipe), whose device we make ourselves and hand to
Slint whole. At most two starts again in a launch. On the software
rung the window draws in software and the engine's ops run on the
CPU, under the status line that mode already had.

- **Nothing is remembered.** The ladder lives in one launch and is
  carried in the environment to the start again. We built a memory
  three times (a record of our own, then two extensions of the GPU
  marker) and each review found a healthy machine it would strand: one
  passing refusal costing ten launches in software, a killed start
  skipping a working DX12. A machine whose GPU refuses pays a refused
  start or two at every launch; one that met a passing refusal has
  its GPU back at the next.
- **The GPU marker hears what it would have heard.** A refusal that
  arrives as the loop's error ends as that error; one that arrives
  as a panic is settled as the death master would have recorded, so
  the marker's own pinning of DX12 still forms where it did. A start
  again never writes the marker.
- **Only a refusal is caught**, and only before our own GPU code
  runs (`setup_begun`, the first line of the rendering setup): wgpu's
  own "wgpu error" panic, and the renderer's unwrap of a surface
  configuration that is not there. A panic of ours is never taken for
  a driver's.
- **Not** on a Mac (Metal has no software adapter), in a run the
  command line owns (it fails, as before), or where the adapter or
  backend was chosen by hand.

A healthy machine runs exactly as before: no second process, the
same marker, the same exit codes.

## What is not shown

Real WARP, the real Intel GPU, and DX12 were not exercised: a forced
refusal on lavapipe stood in. It waits on the tester's word with a
build that has this.
