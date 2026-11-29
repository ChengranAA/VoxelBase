"""Crude rim segmentation (1 CSF border, 2 WM border, 3 GM) from a 4D EPI's
mean, for demonstrating laminar sampling. Not a substitute for a real
segmentation."""
import gzip, struct, sys
import numpy as np
from scipy import ndimage as ndi

src, dst = sys.argv[1], sys.argv[2]
raw = gzip.open(src, 'rb').read()
h = bytearray(raw[:348])
dim = struct.unpack('<8h', h[40:56]); dt = struct.unpack('<h', h[70:72])[0]
off = int(struct.unpack('<f', h[108:112])[0])
slope, inter = struct.unpack('<2f', h[112:120])
types = {2: np.uint8, 4: np.int16, 16: np.float32, 512: np.uint16}
nx, ny, nz, nt = dim[1:5]
data = np.frombuffer(raw, dtype=types[dt], offset=off, count=nx*ny*nz*nt).astype(np.float32)
if slope not in (0.0,):
    data = data * slope + inter
vol = data.reshape((nt, nz, ny, nx)).mean(axis=0).transpose(2, 1, 0)  # x, y, z
sm = ndi.gaussian_filter(vol, 1.0)
mask = sm > 0.2 * np.percentile(sm, 99)
mask = ndi.binary_fill_holes(ndi.binary_opening(mask, iterations=2))
vals = sm[mask]
wm = mask & (sm < np.percentile(vals, 35))
wm = ndi.binary_opening(wm, iterations=1)
lab, n = ndi.label(wm)
if n:
    sizes = ndi.sum(wm, lab, range(1, n + 1))
    wm = np.isin(lab, 1 + np.flatnonzero(sizes >= 0.02 * sizes.max()))
dist = ndi.distance_transform_edt(~wm)
gm = mask & ~wm & (dist <= 3.5) & (sm < np.percentile(vals, 92))
st = ndi.generate_binary_structure(3, 1)
inner = wm & ndi.binary_dilation(gm, st)
outer = ~wm & ~gm & ndi.binary_dilation(gm, st) & (dist > 1.5)
out = np.zeros(vol.shape, np.uint16)
out[gm] = 3; out[inner] = 2; out[outer] = 1
print('gm', int(gm.sum()), 'inner', int(inner.sum()), 'outer', int(outer.sum()))
h[40:56] = struct.pack('<8h', 3, nx, ny, nz, 1, 1, 1, 1)
h[70:72] = struct.pack('<h', 512); h[72:74] = struct.pack('<h', 16)
h[108:112] = struct.pack('<f', 352.0); h[112:120] = struct.pack('<2f', 1.0, 0.0)
with gzip.open(dst, 'wb') as f:
    f.write(bytes(h) + b'\0\0\0\0' + out.transpose(2, 1, 0).astype('<u2').tobytes())
