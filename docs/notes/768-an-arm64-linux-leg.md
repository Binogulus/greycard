# §768. An ARM64 Linux leg (2026-11-28)

A tester with a Raspberry Pi 5 asked for an ARM64 Linux build (issue
236). We have no such machine, so the leg is built the way the
Windows on ARM one was (§372): on a hosted runner, tentative, and
unable to fail a release of the others.

**The leg.** A row on `ubuntu-24.04-arm` makes
`greycard-<v>-aarch64-linux.tar.gz` and
`greycard-<v>-linux-aarch64.AppImage`. It ships whole or not at all:
the packaged binaries are run (`--version`, and `greycard models`,
which must find the runtime), and the tarball is uploaded only after
the AppImage is built. A failure anywhere leaves the release
without the leg and no worse.

**The AI runtime is the CPU's.** pyke's one prebuilt ONNX Runtime
for `aarch64-unknown-linux-gnu` carries no WebGPU and no other
provider. It is linked without Dawn and shipped, so the AI features
run on the CPU and the generative remove is not offered, as on an
Intel Mac. The binaries never link the runtime, so the editor
starts and develops without it.

**The AppImage tools are pinned for both architectures.**
appimagetool 1.9.1 and the type 2 runtime of 20251108 have aarch64
builds; each was fetched once, hashed, and never run here, and the
x86_64 pair fetched the same way matched the pins already held. A
future architecture with no pin fetches, names the hashes, runs
nothing, and stops.

**The x86_64 leg is as it was.** Its steps, their order, the
artifact names, and the paths were traced through every changed
condition, and the packaging scripts gave the same bytes as master's
on it. The crate and feature set of every shipped target is
unchanged.

**By hand.** `aarch64-linux-package.yml` builds the package from
any branch as an artifact; it is how a tester gets a build before a
release, and how the leg is first tried.

**Not known until it runs.** Whether the runner takes the job
promptly; whether pyke's archive links and stays under the glibc
floor; which processors it needs (an ARMv8.2 floor would stop a
Pi 4 at the first model, not at startup); how Vulkan fares on ARM
drivers (v3dv, panvk, turnip), without which the editor draws in
software and develops on the CPU. A limit on the leg's time was
left out: an expression in `timeout-minutes` could not be checked
here, and a release workflow that fails to parse stops every
platform.
