"""Export Depth Anything 3 Metric Large to ONNX with a free height and
width, for greycard's Depth mask.

The weights are `depth-anything/DA3METRIC-LARGE` (Depth Anything 3,
ByteDance Seed, Apache-2.0, Copyright 2025 The Depth Anything 3 Team),
published on Hugging Face as `config.json` and `model.safetensors`.
The network is built from that config by the `depth-anything-3`
package's model code (0.1.1, installed without its dependencies; only
its modules are imported) and written as one fp32 ONNX file, opset 17,
with the weights inside, then converted to fp16 for Core ML:

    input   image   1 x 3 x H x W, float32: the picture resized to 504
                    on its long side, each side to the nearest multiple
                    of 14, ImageNet-normalized ((v / 255 - mean) / std)
    output  depth   1 x H x W, float32, positive, far large; metric
                    metres are focal_px * depth / 300, the focal length
                    in pixels at the input's size
    output  sky     1 x H x W, float32, about 0 to 1.3; DA3 calls 0.3
                    and over sky

Two changes make the shape free, each the same computation in the
graph that the model code does in Python, so torch's numbers are
untouched (the script checks it):

- DINOv2's positional embedding is interpolated by a scale factor of
  (n + 0.1) / 37 that the model code works out in Python floats, which
  a trace bakes into constants for the one size it ran at ("Add
  broadcast 865 vs 3457" at any other). It is an autograd Function
  here whose forward is the original call and whose ONNX form is a
  Resize with those scales computed from the image's shape: cubic,
  a = -0.75, half-pixel, no antialias, as torch's bicubic is.
- The head's `custom_interpolate` turns its sizes into Python ints;
  it is replaced by the same interpolation with the sizes left as the
  trace's values.

The exported graph is then checked against torch at five shapes (3:2
both ways, 4:3, about 16:9, and the square): the fp32 file within 1e-5
of the depth's range, the fp16 one within 2e-2 (it gives 2e-3).

Usage, in a venv with torch, onnx, onnxruntime, onnxconverter-common,
safetensors, omegaconf, einops, addict, and depth-anything-3 0.1.1
(`pip install --no-deps depth-anything-3==0.1.1`), with the two files
from the Hugging Face repository at revision 4010e39 in DIR:

    python da3_export.py DIR OUT_DIR

The registry's files (`DEPTH`) were made with torch 2.15.0, onnx
1.23.2, onnxconverter-common 1.16.0 and onnxruntime 1.32.0. Part of
greycard, GPL-3.0-or-later.
"""

import argparse
import hashlib
import json
import math
import os

import numpy as np
import torch
import torch.nn.functional as F

PATCH = 14
# The positions DINOv2 was trained with, a side.
GRID = 37
FP32 = "da3-metric-large.onnx"
FP16 = "da3-metric-large-fp16.onnx"
SHAPES = [(336, 504), (504, 336), (378, 504), (280, 504), (504, 504)]
# The two files of depth-anything/DA3METRIC-LARGE at revision 4010e39.
WEIGHTS = {
    "config.json": "a336f3e76fe375aaae17a9aed9130c9f2aa061535d317ec57dcb2f1f02e1dd53",
    "model.safetensors": "bbea5b0b3ee389849cffa7ddae89de064a90abd2b055fc5aa99aac68db324776",
}

CURRENT = {}


class PosInterp(torch.autograd.Function):
    """The positional grid resized for the image: the original call, and
    in the graph a Resize whose scales come from the image's shape."""

    @staticmethod
    def forward(ctx, grid, image, offset):
        h0 = int(image.shape[-2]) // PATCH
        w0 = int(image.shape[-1]) // PATCH
        m = int(grid.shape[-1])
        return F.interpolate(
            grid,
            mode="bicubic",
            antialias=False,
            scale_factor=(float(h0 + offset) / m, float(w0 + offset) / m),
        )

    @staticmethod
    def symbolic(g, grid, image, offset):
        const = lambda v, dt=torch.float32: g.op("Constant", value_t=torch.tensor(v, dtype=dt))
        shape = g.op("Shape", image)
        hw = g.op("Slice", shape, const([2], torch.int64), const([4], torch.int64))
        hw0 = g.op("Cast", g.op("Div", hw, const([PATCH], torch.int64)), to_i=1)
        scales = g.op("Div", g.op("Add", hw0, const([offset])), const([float(GRID)]))
        scales = g.op("Concat", const([1.0, 1.0]), scales, axis_i=0)
        return g.op(
            "Resize",
            grid,
            const([]),
            scales,
            mode_s="cubic",
            cubic_coeff_a_f=-0.75,
            coordinate_transformation_mode_s="half_pixel",
            exclude_outside_i=0,
        )


def interpolate_pos_encoding(self, x, w, h):
    # `w` and `h` are the image's height and width here, as the model
    # code names them.
    dtype = x.dtype
    pos = self.pos_embed.float()
    n = pos.shape[1] - 1
    m = int(math.sqrt(n))
    assert m == GRID and m * m == n
    assert self.interpolate_offset == 0.1 and not self.interpolate_antialias
    dim = x.shape[-1]
    grid = pos[:, 1:].reshape(1, m, m, dim).permute(0, 3, 1, 2)
    grid = PosInterp.apply(grid, CURRENT["image"], float(self.interpolate_offset))
    patches = grid.permute(0, 2, 3, 1).reshape(1, -1, dim)
    return torch.cat((pos[:, 0].unsqueeze(0), patches), dim=1).to(dtype)


def custom_interpolate(x, size=None, scale_factor=None, mode="bilinear", align_corners=True):
    if size is None:
        return F.interpolate(x, scale_factor=scale_factor, mode=mode, align_corners=align_corners)
    image = CURRENT.get("image")
    if image is not None and tuple(int(s) for s in size) == tuple(int(s) for s in image.shape[-2:]):
        size = image.shape[-2:]
    return F.interpolate(x, size=size, mode=mode, align_corners=align_corners)


def patch():
    from depth_anything_3.model import dpt
    from depth_anything_3.model.dinov2 import vision_transformer

    vision_transformer.DinoVisionTransformer.interpolate_pos_encoding = interpolate_pos_encoding
    dpt.custom_interpolate = custom_interpolate


class Wrapped(torch.nn.Module):
    """Depth and sky for one image, the sky clamp left to greycard."""

    def __init__(self, net):
        super().__init__()
        self.net = net

    def forward(self, image):
        CURRENT["image"] = image
        h, w = image.shape[-2], image.shape[-1]
        feats, _ = self.net.backbone(image[:, None], cam_token=None, export_feat_layers=[])
        out = self.net.head(feats, h, w, patch_start_idx=0)
        return out["depth"][:, 0], out["sky"][:, 0]


def build(folder):
    # The config names the objects to import and build, and the package
    # registers an `eval` resolver: it is code. Both files are checked
    # against revision 4010e39's before the package is even imported.
    for name, want in WEIGHTS.items():
        got = sha(os.path.join(folder, name))
        if got != want:
            raise SystemExit(f"{name} is not revision 4010e39's: sha256 {got}, expected {want}")
    from depth_anything_3.cfg import create_object
    from omegaconf import OmegaConf
    from safetensors.torch import load_file

    with open(os.path.join(folder, "config.json")) as f:
        cfg = json.load(f)["config"]
    net = create_object(OmegaConf.create(cfg))
    weights = load_file(os.path.join(folder, "model.safetensors"))
    weights = {k.removeprefix("model."): v for k, v in weights.items()}
    missing, unexpected = net.load_state_dict(weights, strict=False)
    assert not missing and not unexpected, (missing[:4], unexpected[:4])
    return Wrapped(net.eval()).eval()


def to_fp16(src, dst):
    """fp16 weights and activations, fp32 in and out. The exporter's own
    Casts to float are retargeted to float16; the converter leaves them,
    which breaks type inference on this graph."""
    import onnx
    from onnx import TensorProto
    from onnxconverter_common import float16

    m = onnx.load(src)
    casts = {n.name for n in m.graph.node if n.op_type == "Cast"}
    m16 = float16.convert_float_to_float16(m, keep_io_types=True)
    for n in m16.graph.node:
        if n.op_type == "Cast" and n.name in casts:
            for a in n.attribute:
                if a.name == "to" and a.i == TensorProto.FLOAT:
                    a.i = TensorProto.FLOAT16
    onnx.save(m16, dst)


def check(model, path, tolerance):
    import onnxruntime as ort

    options = ort.SessionOptions()
    options.log_severity_level = 3
    session = ort.InferenceSession(path, options, providers=["CPUExecutionProvider"])
    torch.manual_seed(1)
    for hw in SHAPES:
        x = torch.randn(1, 3, *hw)
        with torch.no_grad():
            want = [v.numpy() for v in model(x)]
        got = session.run(None, {"image": x.numpy()})
        depth = np.abs(got[0] - want[0]).max() / np.abs(want[0]).max()
        sky = np.abs(got[1] - want[1]).max()
        print(f"  {hw[0]}x{hw[1]}: depth within {depth:.1e} of its range, sky within {sky:.1e}")
        assert got[0].shape == want[0].shape and depth < tolerance and sky < 100 * tolerance


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 24), b""):
            h.update(chunk)
    return h.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("weights", help="the folder holding config.json and model.safetensors")
    parser.add_argument("out", help="the folder to write the two ONNX files to")
    args = parser.parse_args()
    os.makedirs(args.out, exist_ok=True)

    model = build(args.weights)
    x = torch.randn(1, 3, 378, 504)
    with torch.no_grad():
        before = model(x)
    patch()
    with torch.no_grad():
        after = model(x)
    assert all(torch.equal(a, b) for a, b in zip(before, after)), "the patch changed torch's answer"

    fp32 = os.path.join(args.out, FP32)
    fp16 = os.path.join(args.out, FP16)
    with torch.no_grad():
        torch.onnx.export(
            model,
            (torch.zeros(1, 3, 336, 504),),
            fp32,
            input_names=["image"],
            output_names=["depth", "sky"],
            dynamic_axes={
                "image": {2: "height", 3: "width"},
                "depth": {1: "height", 2: "width"},
                "sky": {1: "height", 2: "width"},
            },
            opset_version=17,
            dynamo=False,
        )
    to_fp16(fp32, fp16)
    print(f"{FP32} against torch:")
    check(model, fp32, 1e-5)
    print(f"{FP16} against torch:")
    check(model, fp16, 2e-2)
    for p in (fp32, fp16):
        print(f"{p}: {os.path.getsize(p)} bytes, sha256 {sha(p)}")


if __name__ == "__main__":
    main()
