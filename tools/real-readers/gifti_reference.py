"""GIfTI references from NiBabel for the real-reader tests.

    python gifti_reference.py OUT FILE.gii ...

For each file: OUT/gifti-NAME.txt (counts, label table), and the vertices
(.points.f32), triangles (.tris.u32) and other arrays (.arrays.f32, one
after another) as little-endian binaries.
"""
import os
import sys

import nibabel as nib
import numpy as np

POINTSET = nib.nifti1.intent_codes["NIFTI_INTENT_POINTSET"]
TRIANGLE = nib.nifti1.intent_codes["NIFTI_INTENT_TRIANGLE"]


def main():
    out = sys.argv[1]
    for path in sys.argv[2:]:
        name = "gifti-" + os.path.basename(path).replace(".gii", "").replace(".", "-")
        img = nib.load(path)
        points = [d.data for d in img.darrays if d.intent == POINTSET]
        tris = [d.data for d in img.darrays if d.intent == TRIANGLE]
        rest = [np.asarray(d.data, dtype=np.float32).ravel() for d in img.darrays
                if d.intent not in (POINTSET, TRIANGLE)]
        lines = [f"path {path}"]
        if points and tris:
            np.asarray(points[0], "<f4").ravel().tofile(f"{out}/{name}.points.f32")
            np.asarray(tris[0], "<u4").ravel().tofile(f"{out}/{name}.tris.u32")
            lines.append(f"mesh {len(points[0])} {len(tris[0])}")
        lines.append("arrays " + " ".join(str(len(a)) for a in rest))
        (np.concatenate(rest) if rest else np.zeros(0, np.float32)).astype("<f4").tofile(
            f"{out}/{name}.arrays.f32")
        for lab in img.labeltable.labels:
            rgb = [round(255 * (c or 0.0)) for c in lab.rgba[:3]]
            lines.append(f"label {lab.key} {rgb[0]} {rgb[1]} {rgb[2]}")
        with open(f"{out}/{name}.giftxt", "w") as f:
            f.write("\n".join(lines) + "\n")
        print(name, lines[1:3], sum(l.startswith("label") for l in lines), "labels")


main()
