"""Reference values for the real-reader tests, from NiBabel.

    python reference.py OUT NAME=PATH[@KIND] ...

For each file: OUT/NAME.txt (shape, frames, RAS affine of voxel centres,
one `key values…` per line)
and OUT/NAME.f32 (frame 0 as float32, x fastest). KIND `data` keeps only
the data and voxel sizes (formats without orientation, like Analyze).
"""
import sys

import nibabel as nib
import numpy as np


def main():
    out = sys.argv[1]
    for arg in sys.argv[2:]:
        name, rest = arg.split("=", 1)
        path, _, kind = rest.partition("@")
        img = nib.load(path)
        data = np.asanyarray(img.get_fdata(dtype=np.float32))
        # NiBabel keeps MINC's time axis first (MINC stores it slowest).
        if path.endswith((".mnc", ".mnc.gz")) and data.ndim == 4:
            data = np.moveaxis(data, 0, -1)
        while data.ndim > 4:
            data = data.reshape(data.shape[:3] + (-1,))
        frames = data.shape[3] if data.ndim == 4 else 1
        first = data[..., 0] if data.ndim == 4 else data
        first.astype("<f4").ravel(order="F").tofile(f"{out}/{name}.f32")
        zooms = [float(z) for z in img.header.get_zooms()[:3]]
        affine = np.asarray(img.affine, dtype=float).ravel()
        lines = [
            f"path {path}",
            f"kind {kind or 'full'}",
            "shape " + " ".join(str(int(v)) for v in first.shape),
            f"frames {int(frames)}",
            "zooms " + " ".join(repr(z) for z in zooms),
            "affine " + " ".join(repr(float(v)) for v in affine),
        ]
        with open(f"{out}/{name}.txt", "w") as f:
            f.write("\n".join(lines) + "\n")
        print(name, list(first.shape), frames)


main()
