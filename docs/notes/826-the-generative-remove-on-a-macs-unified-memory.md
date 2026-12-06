# §826. The generative remove on a Mac's unified memory (2026-12-06)

On a 24 GB Mac with a 102 MP frame open, a generative remove took the
process from 13 to 22.5 GB in its decoder, and the removal's sessions
stayed held afterward. A Mac swaps rather than refuse, so the cost was
the whole machine's and nothing said so (issue 181).

Two things were wrong. The remove's way (the UNet kept open or not,
the decoder whole or tiled) was chosen from the installed memory
alone. And the give-back that follows a fill on a discrete card never
runs on unified memory, where the card has no free figure of its own.

## What we did

- **The way fitted to what is free.** Each removal's way steps down
  to what the machine has free beside the editor, read from the
  system at the run's side. The shelf of frames left gives up its
  oldest bases first, before the way steps down: a base is cheap to
  make again and a slower removal is not.
- **The sessions given back when the memory is wanted.** They are
  looked at when a round of fills is over and when the frame is left.
  With room, they are kept, and the next fill pays no load. Short of
  it, they go.
- **Sessions go together.** ONNX Runtime's WebGPU provider keeps a
  released session's buffers while another WebGPU session lives. So
  the remove's go only when they are the only ones, and under real
  pressure every WebGPU session goes with them. Core ML's and the
  CPU's sessions are never let go for this: they hold none of those
  buffers.
- **Looked at before the next frame's develop.** The first build
  looked after the next frame's picture was delivered, so the Mac
  swapped through that develop with the sessions still held. It is
  now done once the frame is read, from the frame's own facts.
- **The UNet not opened ahead without room.** Ahead of a removal the
  UNet is opened only when the system could give its weights;
  otherwise the removal opens it once the shelf has been let go.

Held to Apple's hardware. An integrated GPU on Linux or Windows also
shares memory, but nothing was measured there, and it is left as it
was.

## Run

On the 24 GB Mac: two removals with frames switched between them
developed at their usual speed, the look at the sessions logged
before each next frame's develop. Both times the system could give
about 12 GiB and the sessions were kept. The path that lets them go
ran in the tests and in an earlier hand run at 102 MP; it did not
fire in this one.
