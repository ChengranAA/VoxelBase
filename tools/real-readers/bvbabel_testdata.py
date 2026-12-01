"""References from bvbabel's own test data (its `test_data` folder).

    python bvbabel_testdata.py OUT BVBABEL_DIR

bvbabel ships small BrainVoyager files, gzipped to save space: VMRs
(file versions 2 and 4, a cube), a VTC, VMPs (a partial bounding box, lag
and correlation maps on a 512 grid), SRFs and an SMP. Each is unpacked to
OUT/bvbabel/ and read by bvbabel:

- volumes: OUT/bv-tdNAME.bvref + .f32 (the first and the last frame, RAS
  order, x fastest), as bv_reference.py writes them;
- surfaces: OUT/bv-tdNAME.meshref (counts) + .xyz.f32 (vertices in the BV
  system, as stored) + .tri.u32;
- surface maps: OUT/bv-tdNAME.smpref (counts, names) + .f32 (map after map).
"""
import gzip
import os
import shutil
import sys

sys.path.insert(0, sys.argv[2])
import bvbabel  # noqa: E402
import numpy as np  # noqa: E402

out, bvbabel_dir = sys.argv[1:3]
src = os.path.join(bvbabel_dir, "test_data")
unpacked = os.path.join(out, "bvbabel")
os.makedirs(unpacked, exist_ok=True)


def unpack(name):
    path = os.path.join(unpacked, name[:-3])
    with gzip.open(os.path.join(src, name)) as a, open(path, "wb") as b:
        shutil.copyfileobj(a, b)
    return path


def stem(path):
    return "td" + os.path.basename(path).split(".")[0].replace("sub-test", "")


def volume(name, path, data, frames):
    # One reference per checked frame: the first and the last.
    for frame in sorted({0, frames - 1}):
        ras = data[..., frame] if data.ndim == 4 else data
        tag = f"{name}-f{frame}"
        np.asarray(ras, "<f4").ravel(order="F").tofile(f"{out}/bv-{tag}.f32")
        with open(f"{out}/bv-{tag}.bvref", "w") as f:
            f.write(f"path {path}\nshape {' '.join(map(str, ras.shape[:3]))}\n"
                    f"frames {frames}\nframe {frame}\n")
    print(name, data.shape, frames)


for file in sorted(os.listdir(src)):
    if not file.endswith(".gz"):
        continue
    kind = file.split(".")[-2]
    if kind not in ("vmr", "vtc", "vmp", "srf", "smp"):
        continue
    path = unpack(file)
    name = stem(path) + "-" + kind
    if kind == "vmr":
        _, d = bvbabel.vmr.read_vmr(path)
        volume(name, path, d, 1)
    elif kind == "vtc":
        _, d = bvbabel.vtc.read_vtc(path)
        volume(name, path, d, d.shape[3])
    elif kind == "vmp":
        h, d = bvbabel.vmp.read_vmp(path)
        volume(name, path, d, d.shape[3] if d.ndim == 4 else 1)
    elif kind == "srf":
        h, m = bvbabel.srf.read_srf(path)
        v = np.asarray(m["vertices"], "<f4")
        t = np.asarray(m["faces"], "<u4")
        v.tofile(f"{out}/bv-{name}.xyz.f32")
        t.tofile(f"{out}/bv-{name}.tri.u32")
        with open(f"{out}/bv-{name}.meshref", "w") as f:
            f.write(f"path {path}\nvertices {len(v)}\ntriangles {len(t)}\n")
        print(name, v.shape, t.shape)
    elif kind == "smp":
        h, d = bvbabel.smp.read_smp(path)
        np.asarray(d, "<f4").T.tofile(f"{out}/bv-{name}.f32")
        names = "\t".join(m["Name"] for m in h["Map"])
        with open(f"{out}/bv-{name}.smpref", "w") as f:
            f.write(f"path {path}\nvertices {d.shape[0]}\nmaps {d.shape[1]}\n"
                    f"names {names}\n")
        print(name, d.shape)
