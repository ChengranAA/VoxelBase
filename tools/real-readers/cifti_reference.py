"""CIFTI-2 files written by NiBabel, with what they hold, for the
real-reader tests (CIFTI is read here; NiBabel is an independent writer).

    python cifti_reference.py OUT            # files written by NiBabel
    python cifti_reference.py OUT FILE ...   # existing files, described

Writes OUT/cifti-{dscalar,dtseries,dlabel}.{d*.nii,cifref}: per surface
structure its vertex count and the first map's value at every vertex
(nan where the file has none), and the label table.
"""
import sys

import nibabel as nib
import numpy as np
from nibabel import cifti2 as ci

out = sys.argv[1]
rng = np.random.default_rng(7)


def models():
    # Two cortices with a gap (a medial wall) and one subcortical structure.
    left = ci.BrainModelAxis.from_mask(np.arange(1200) % 5 != 0, name="CortexLeft")
    right = ci.BrainModelAxis.from_mask(np.arange(900) % 7 != 3, name="CortexRight")
    mask = np.zeros((4, 5, 6), bool)
    mask[1:3, 2:4, 3:5] = True
    thal = ci.BrainModelAxis.from_mask(mask, name="ThalamusLeft", affine=np.diag([2, 2, 2, 1]))
    return left + right + thal


def describe(name, path, img, labels=None):
    data = np.asanyarray(img.get_fdata(dtype=np.float32))
    bm = img.header.get_axis(1)
    lines = [f"path {path}"]
    first = data[0]
    for _, slc, part in bm.iter_structures():
        for struct, nv in part.nvertices.items():
            vals = np.full(nv, np.nan, np.float32)
            vals[part.vertex[part.surface_mask]] = first[slc][part.surface_mask]
            lines.append(f"surface {struct} {nv}")
            lines.append("values " + " ".join("nan" if np.isnan(v) else repr(float(v)) for v in vals))
    rows = img.header.get_axis(0)
    if isinstance(rows, ci.LabelAxis):
        labels = [(k, [round(255 * c) for c in v[1][:3]]) for k, v in sorted(rows.label[0].items())]
    for key, rgb in (labels or []):
        lines.append(f"label {key} {rgb[0]} {rgb[1]} {rgb[2]}")
    open(f"{out}/cifti-{name}.cifref", "w").write("\n".join(lines) + "\n")
    print(name, path)


def write(kind, row_axis, data, labels=None):
    bm = models()
    img = ci.Cifti2Image(data.astype(np.float32), header=(row_axis, bm))
    ext = {"dscalar": "dscalar.nii", "dtseries": "dtseries.nii", "dlabel": "dlabel.nii"}[kind]
    path = f"{out}/cifti-{kind}.{ext}"
    img.to_filename(path)
    lines = [f"path {path}"]
    first = data[0]
    for name, slc, part in bm.iter_structures():
        if part.surface_mask.any() is False or part.nvertices == {}:
            continue
        for struct, nv in part.nvertices.items():
            vals = np.full(nv, np.nan, np.float32)
            idx = part.vertex[part.surface_mask]
            vals[idx] = first[slc][part.surface_mask]
            lines.append(f"surface {struct} {nv}")
            lines.append("values " + " ".join("nan" if np.isnan(v) else repr(float(v)) for v in vals))
    for key, rgb in (labels or []):
        lines.append(f"label {key} {rgb[0]} {rgb[1]} {rgb[2]}")
    open(f"{out}/cifti-{kind}.cifref", "w").write("\n".join(lines) + "\n")
    print(kind, path)


if len(sys.argv) > 2:
    import os
    for path in sys.argv[2:]:
        name = "real-" + os.path.basename(path).replace(".nii", "").replace(".", "-")
        describe(name, path, nib.load(path))
    sys.exit()
n = len(models())
write("dscalar", ci.ScalarAxis(["thickness", "myelin"]), rng.normal(size=(2, n)))
write("dtseries", ci.SeriesAxis(start=0, step=0.72, size=5), rng.normal(size=(5, n)))
table = {0: ("???", (0, 0, 0, 0)), 3: ("V1", (1, 0, 0, 1)), 8: ("MT", (0, 0.5, 1, 1))}
keys = rng.choice([0, 3, 8], size=(1, n))
write("dlabel", ci.LabelAxis(["parcels"], table), keys,
      labels=[(k, [round(255 * c) for c in v[1][:3]]) for k, v in sorted(table.items())])
