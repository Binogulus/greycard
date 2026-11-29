# §770. A depth model (2026-11-28)

The model side of a Depth mask (issue 217): a frame's depth as a map,
near 0 and far 1, that a feathered range can be laid over and that a
later lens blur can read in metres. Nothing in the window uses it
yet, and the model is not offered for download until its files have
a home.

**The model.** We tried four on twelve frames: Depth Anything V2
Small, Depth Anything 3 Mono Large and Metric Large, and Apple's
Depth Pro as a reference. V2 Small is 50 MB and quick, and it could
not put two faces in front of the foliage behind them, which is the
picture this mask is for. Depth Pro drew the finest edges and failed
outright on two frames of twelve, one of them inverted. Depth
Anything 3 Metric Large (Apache-2.0 weights) separated the couple
cleanly, kept overcast sky clean where V2 leaves blocks, missed the
fewest edges, and gives metric depth, so one model serves the mask
and the blur. It costs 1.34 GB in full precision and 0.67 GB in half.

**One file for every shape.** The model has no official ONNX. A
traced export bakes in the input's size in two places: the resize of
the positional embedding, and the head's upsample. We patched both to
take their sizes from the tensor (the embedding's resize becomes a
cubic Resize with its scales computed in the graph), and the script
asserts that the patched model answers exactly as the original before
it exports. Against torch on the CPU the file is within 5e-6 of the
depth's range at every shape we tried, portrait, square, and 3:1.
The exporter is `tools/ai/da3_export.py`; it checks the hashes of the
weights and of the config, which names code to import, before it
builds anything.

**The map.** The model's depth is far-large and its scale unknown, so
the map is log depth between the 1st and 99th percentiles of the
ground (what the model's sky score leaves). Raw inverse depth lets
one near object take the whole range, and rank spreads a flat wall's
noise across the wall's share of the frame. A scene shallower than a
depth ratio of 1.4 keeps that span, widened about its own middle, so
a wall or a copy stand lands as a narrow band rather than noise
stretched from 0 to 1; widening about the middle, not the median,
keeps the map continuous as a scene crosses the floor. Sky goes to 1
through a soft step over the sky score, since a hard threshold flips
edge pixels between full and half precision. The map is relative to
each frame: equal slider values on two frames are not equal
distances.

**Until it is hosted** the registry entry sits in an unlisted table
with a placeholder address the store refuses before any request, so
no listing, fetch, or sheet offers it; a file placed in the store by
hand is found like any other. Hosting it moves the entry to the
listed table with its address.

Measured: 0.6 s a frame on the CPU. ONNX Runtime's WebGPU provider
runs the free-shape graph and agrees with the CPU on a software
rasterizer; a real card and Core ML are not yet measured.
