"""Rim (1 CSF border, 2 WM border, 3 GM) from a 7T MP2RAGE T1 map, for the
user manual's cortical-layer pictures: better than the crude autorim, still
automatic and not a real segmentation (needs numpy + scipy).

  python3 tools/manual/t1map_rim.py T1map.nii.gz inv-2_mp2rage.nii.gz out_dseg.nii.gz

WM: T1 800-1450 ms, its largest component; GM: T1 1450-2500 ms within
4 mm (6 voxels of 0.7 mm) of WM.
"""
import gzip
import struct
import sys

import numpy as np
from scipy import ndimage as ndi

TYPES = {2: 'u1', 4: 'i2', 8: 'i4', 16: 'f4', 64: 'f8', 512: 'u2'}


def load(path):
    """(volume as z, y, x float32, header bytes up to the data, byte order)."""
    raw = gzip.open(path).read()
    e = '<' if struct.unpack('<i', raw[:4])[0] == 348 else '>'
    dim = struct.unpack(e + '8h', raw[40:56])
    dt = struct.unpack(e + 'h', raw[70:72])[0]
    off = int(struct.unpack(e + 'f', raw[108:112])[0])
    slope, inter = struct.unpack(e + '2f', raw[112:120])
    n = dim[1] * dim[2] * dim[3]
    v = np.frombuffer(raw, np.dtype(e + TYPES[dt]), n, off).astype(np.float32)
    if slope:
        v = v * slope + inter
    return v.reshape(dim[3], dim[2], dim[1]), raw[:off], e


def save_labels(path, vol, hdr, e):
    h = bytearray(hdr)
    struct.pack_into(e + '2h', h, 70, 512, 16)          # uint16
    struct.pack_into(e + 'f', h, 108, float(len(h)))    # vox_offset
    struct.pack_into(e + '2f', h, 112, 1.0, 0.0)        # scl_slope, scl_inter
    struct.pack_into(e + '2f', h, 124, 0.0, 0.0)        # cal_max, cal_min
    gzip.open(path, 'wb').write(bytes(h) + vol.astype(e + 'u2').tobytes())


def largest(mask):
    lab, n = ndi.label(mask)
    return lab == 1 + int(np.argmax(ndi.sum(mask, lab, range(1, n + 1))))


t1, hdr, e = load(sys.argv[1])
inv2, _, _ = load(sys.argv[2])
head = ndi.binary_fill_holes(
    ndi.binary_opening(inv2 > np.percentile(inv2, 99) * 0.2, iterations=2))
t = ndi.median_filter(t1, 3)
wm = ndi.binary_fill_holes(largest(ndi.binary_opening(head & (t > 800) & (t < 1450))))
dist = ndi.distance_transform_edt(~wm)
gm = head & ~wm & (dist <= 6) & (t >= 1450) & (t < 2500)
lab, n = ndi.label(gm)
sizes = ndi.sum(gm, lab, range(1, n + 1))
gm = np.isin(lab, 1 + np.flatnonzero(sizes >= 0.05 * sizes.max()))
st = ndi.generate_binary_structure(3, 1)
inner = wm & ndi.binary_dilation(gm, st)
outer = ~wm & ~gm & ndi.binary_dilation(gm, st)
out = np.zeros(t.shape, np.uint16)
out[gm] = 3
out[inner] = 2
out[outer] = 1
print('gm', int(gm.sum()), 'inner', int(inner.sum()), 'outer', int(outer.sum()))
save_labels(sys.argv[3], out, hdr, e)
