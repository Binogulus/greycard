"""Load an ONNX Runtime library as greycard does and ask it for the API.

    python3 -I scripts/ort-loads.py target/release/libonnxruntime.so

The binaries load the runtime at first use, so a package whose library
does not load on the host, or answers no API version 27 (what ort
2.0.0-rc.13's api-27 feature asks GetApi for), still builds and starts
and only fails when a model is wanted. This opens it with dlopen, which
runs its static initializers on this processor, looks up OrtGetApiBase,
the one symbol it exports, and asks GetApi(27); the version string goes
to the log. For a leg whose package nobody has run yet: it proves the
library loads here, on the runner's processor, not on every one.
"""

import ctypes
import sys

API = 27

GET_API = ctypes.CFUNCTYPE(ctypes.c_void_p, ctypes.c_uint32)
GET_VERSION = ctypes.CFUNCTYPE(ctypes.c_char_p)


class ApiBase(ctypes.Structure):
    _fields_ = [("GetApi", GET_API), ("GetVersionString", GET_VERSION)]


def main(path):
    lib = ctypes.CDLL(path)
    lib.OrtGetApiBase.restype = ctypes.POINTER(ApiBase)
    base = lib.OrtGetApiBase()
    if not base:
        sys.exit(f"ort-loads.py: {path} gave no OrtApiBase")
    version = base.contents.GetVersionString().decode()
    if not base.contents.GetApi(API):
        sys.exit(f"ort-loads.py: {path} is ONNX Runtime {version}, with no API {API}")
    print(f"{path}: ONNX Runtime {version}, API {API}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: ort-loads.py <libonnxruntime.so>")
    main(sys.argv[1])
