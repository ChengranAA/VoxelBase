"""BrainVoyager references from bvbabel (an independent reader / writer).

    python bv_reference.py OUT BVBABEL_DIR VMR VMP BOLD.nii.gz

bvbabel reads the VMR and the VMP into RAS-ordered arrays, and writes a
VTC (short ints, 3 mm) from a crop of a real BOLD run reoriented to RAS.
Each case: OUT/bv-NAME.bvref (file, shape, frames, which frame) and
OUT/bv-NAME.f32 (that frame in RAS order, x fastest).
"""
import sys

sys.path.insert(0, sys.argv[2])
import bvbabel  # noqa: E402
import nibabel as nib  # noqa: E402
import numpy as np  # noqa: E402

out, _, vmr, vmp, bold = sys.argv[1:6]


def save(name, path, ras, frames, frame):
    np.asarray(ras, "<f4").ravel(order="F").tofile(f"{out}/bv-{name}.f32")
    with open(f"{out}/bv-{name}.bvref", "w") as f:
        f.write(f"path {path}\nshape {' '.join(map(str, ras.shape[:3]))}\n"
                f"frames {frames}\nframe {frame}\n")
    print(name, ras.shape, frames)


_, d = bvbabel.vmr.read_vmr(vmr)
save("vmr", vmr, d, 1, 0)

h, d = bvbabel.vmp.read_vmp(vmp)
save("vmp", vmp, d[..., 0] if d.ndim == 4 else d, h["NrOfSubMaps"], 0)

# A real BOLD run, in RAS, cropped to fit BrainVoyager's 256 mm box at 3 mm.
img = nib.as_closest_canonical(nib.load(bold))
run = np.asarray(img.dataobj[..., :8], dtype=np.float32)
c = [s // 2 for s in run.shape[:3]]
n = [min(s, 60) for s in run.shape[:3]]
run = run[c[0] - n[0] // 2:c[0] - n[0] // 2 + n[0],
          c[1] - n[1] // 2:c[1] - n[1] // 2 + n[1],
          c[2] - n[2] // 2:c[2] - n[2] // 2 + n[2]]
run = np.round(run / max(run.max(), 1.0) * 30000).astype(np.int16)
hdr, _ = bvbabel.vtc.create_vtc()
res = 3
dx, dy, dz = run.shape[:3]  # R, A, S
hdr["Nr time points"] = run.shape[3]
hdr["VTC resolution relative to VMR (1, 2, or 3)"] = res
# BV X runs front to back (A), Y top to bottom (S), Z right to left (R).
hdr["XStart"], hdr["XEnd"] = 40, 40 + dy * res
hdr["YStart"], hdr["YEnd"] = 30, 30 + dz * res
hdr["ZStart"], hdr["ZEnd"] = 35, 35 + dx * res
vtc = f"{out}/bold.vtc"
bvbabel.vtc.write_vtc(vtc, hdr, run, rearrange_data_axes=True)
save("vtc", vtc, run[..., 5], run.shape[3], 5)
