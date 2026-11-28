#include "ops_internal.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* ── Threshold ──────────────────────────────────────────────── */

Value *op_threshold(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("threshold", a[0], TYPE_VOLUME3D, TYPE_CORRMAP)) return val_new_nil();
    Value *v=a[0]; float th=a[1]->data[0];
    int64_t n=val_voxel_count(v);
    Value *r=val_new_mask(v->nx,v->ny,v->nz,v->dx,v->dy,v->dz);
    for(int64_t i=0;i<n;i++) r->idata[i]=v->data[i]>=th?1:0;
    snprintf(r->label,sizeof(r->label),"(threshold %s %.2f)",v->label,th);
    return r;
}

/* ── Mask ───────────────────────────────────────────────────── */

Value *op_mask(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("mask", a[0], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil();
    if (!ops_typechk("mask", a[1], TYPE_MASK)) return val_new_nil();
    Value *vol=a[0],*msk=a[1];
    int64_t n=val_voxel_count(vol);
    Value *r=val_new_volume3d(vol->nx,vol->ny,vol->nz,vol->dx,vol->dy,vol->dz);
    for(int64_t i=0;i<n;i++) r->data[i]=msk->idata[i]>0?vol->data[i]:0;
    snprintf(r->label,sizeof(r->label),"(mask %s %s)",vol->label,msk->label);
    return r;
}

Value *op_mask_int(int c, Value **a) {
    (void)c;
    int nx = (int)a[0]->data[0];
    int ny = (int)a[1]->data[0];
    int nz = (int)a[2]->data[0];
    return val_new_mask(nx, ny, nz, 1.0, 1.0, 1.0);
}

/* ── Vol3d / Vol4d ──────────────────────────────────────────── */

Value *op_vol3d(int c, Value **a) {
    int nx = (int)a[0]->data[0];
    int ny = (int)a[1]->data[0];
    int nz = (int)a[2]->data[0];
    float fill = (c >= 4) ? a[3]->data[0] : 0.0f;
    Value *r = val_new_volume3d(nx, ny, nz, 1.0, 1.0, 1.0);
    int64_t n = val_voxel_count(r);
    for (int64_t i = 0; i < n; i++) r->data[i] = fill;
    snprintf(r->label, sizeof(r->label), "#<volume3d %dx%dx%d>", nx, ny, nz);
    return r;
}

Value *op_vol4d(int c, Value **a) {
    int nx = (int)a[0]->data[0];
    int ny = (int)a[1]->data[0];
    int nz = (int)a[2]->data[0];
    int nt = (int)a[3]->data[0];
    float tr  = (c >= 6) ? a[4]->data[0] : 2.0f;
    float fill = (c >= 5 && c < 6) ? a[4]->data[0] : 0.0f;
    if (c >= 6) fill = a[5]->data[0];
    Value *r = val_new_volume4d(nx, ny, nz, nt, 1.0, 1.0, 1.0, tr);
    int64_t n = val_voxel_count(r);
    for (int64_t i = 0; i < n; i++) r->data[i] = fill;
    snprintf(r->label, sizeof(r->label), "#<volume4d %dx%dx%dx%d>", nx, ny, nz, nt);
    return r;
}

/* ── Noise ──────────────────────────────────────────────────── */

Value *op_noise(int c, Value **a) {
    int nx = (int)a[0]->data[0];
    int ny = (int)a[1]->data[0];
    int nz = (int)a[2]->data[0];
    float sigma = (c >= 4) ? a[3]->data[0] : 1.0f;
    Value *r = val_new_volume3d(nx, ny, nz, 1.0, 1.0, 1.0);
    int64_t n = val_voxel_count(r);
    for (int64_t i = 0; i < n; i += 2) {
        float u1 = (float)rand() / (float)RAND_MAX;
        float u2 = (float)rand() / (float)RAND_MAX;
        if (u1 < 1e-10f) u1 = 1e-10f;
        float z1 = sqrtf(-2.0f * logf(u1)) * cosf(2.0f * 3.14159265f * u2);
        r->data[i] = z1 * sigma;
        if (i + 1 < n) {
            float z2 = sqrtf(-2.0f * logf(u1)) * sinf(2.0f * 3.14159265f * u2);
            r->data[i + 1] = z2 * sigma;
        }
    }
    snprintf(r->label, sizeof(r->label), "#<volume3d %dx%dx%d noise σ=%.1f>", nx, ny, nz, sigma);
    return r;
}

/* ── Smooth: 3D Gaussian blur (separable: 3-pass 1D convolution) ── */
Value *op_smooth(int c, Value **a) {
    (void)c;
    /* accept timeseries directly */
    if (a[0]->type == TYPE_TIMESERIES) {
        Value *v = a[0];
        if (!v->data || v->nt < 1) return val_new_nil();
        float sigma = a[1]->data[0];
        if (sigma <= 0 || sigma != sigma) { sigma = 1.0f; } /* NaN check */
        int nt = v->nt;
        int r2 = (int)(sigma * 4.0f); if (r2 < 1) r2 = 1;
        if (r2 > nt/2) r2 = nt/2; /* cap kernel to data length */
        int kw = 2 * r2 + 1;
        float *kern = malloc(kw * sizeof(float));
        if (!kern) return val_new_nil();
        float *tmp = malloc(nt * sizeof(float));
        if (!tmp) { free(kern); return val_new_nil(); }
        float ksum = 0;
        for (int i = -r2; i <= r2; i++) {
            float w = expf(-(float)(i*i) / (2.0f * sigma * sigma));
            kern[i + r2] = w; ksum += w;
        }
        for (int i = 0; i < kw; i++) kern[i] /= ksum;
        for (int t = 0; t < nt; t++) {
            float s = 0;
            for (int k = -r2; k <= r2; k++) {
                int tt = t + k;
                if (tt < 0) tt = 0; if (tt >= nt) tt = nt - 1;
                s += v->data[tt] * kern[k + r2];
            }
            tmp[t] = s;
        }
        Value *r = val_new_timeseries(nt, v->tr);
        memcpy(r->data, tmp, nt * sizeof(float));
        free(kern); free(tmp);
        return r;
    }
    if (!ops_typechk_any("smooth", a[0], TYPE_VOLUME3D, TYPE_CORRMAP)) return val_new_nil();
    Value *v = a[0];
    float sigma = a[1]->data[0];
    if (sigma <= 0) { sigma = 1.0f; }
    int nx = v->nx, ny = v->ny, nz = v->nz;
    int64_t n3 = (int64_t)nx * ny * nz;
    Value *r = val_new_volume3d(nx, ny, nz, v->dx, v->dy, v->dz);
    memcpy(r->data, v->data, n3 * sizeof(float));

    /* Build 1D Gaussian kernel */
    int r2 = (int)(sigma * 4.0f);
    if (r2 < 1) r2 = 1;
    int kw = 2 * r2 + 1;
    float *kern = malloc(kw * sizeof(float));
    float ksum = 0;
    for (int i = -r2; i <= r2; i++) {
        float w = expf(-(float)(i*i) / (2.0f * sigma * sigma));
        kern[i + r2] = w; ksum += w;
    }
    for (int i = 0; i < kw; i++) kern[i] /= ksum;

    float *tmp = malloc(n3 * sizeof(float));

    /* Pass 1: X direction */
    for (int z = 0; z < nz; z++) {
        for (int y = 0; y < ny; y++) {
            for (int x = 0; x < nx; x++) {
                float s = 0;
                for (int k = -r2; k <= r2; k++) {
                    int xx = x + k;
                    if (xx < 0) xx = 0; if (xx >= nx) xx = nx - 1;
                    s += r->data[(int64_t)z*ny*nx + (int64_t)y*nx + xx] * kern[k + r2];
                }
                tmp[(int64_t)z*ny*nx + (int64_t)y*nx + x] = s;
            }
        }
    }
    /* Pass 2: Y direction */
    for (int z = 0; z < nz; z++) {
        for (int y = 0; y < ny; y++) {
            for (int x = 0; x < nx; x++) {
                float s = 0;
                for (int k = -r2; k <= r2; k++) {
                    int yy = y + k;
                    if (yy < 0) yy = 0; if (yy >= ny) yy = ny - 1;
                    s += tmp[(int64_t)z*ny*nx + (int64_t)yy*nx + x] * kern[k + r2];
                }
                r->data[(int64_t)z*ny*nx + (int64_t)y*nx + x] = s;
            }
        }
    }
    /* Pass 3: Z direction */
    for (int z = 0; z < nz; z++) {
        for (int y = 0; y < ny; y++) {
            for (int x = 0; x < nx; x++) {
                float s = 0;
                for (int k = -r2; k <= r2; k++) {
                    int zz = z + k;
                    if (zz < 0) zz = 0; if (zz >= nz) zz = nz - 1;
                    s += r->data[(int64_t)zz*ny*nx + (int64_t)y*nx + x] * kern[k + r2];
                }
                tmp[(int64_t)z*ny*nx + (int64_t)y*nx + x] = s;
            }
        }
    }
    memcpy(r->data, tmp, n3 * sizeof(float));
    free(kern); free(tmp);
    snprintf(r->label, sizeof(r->label), "(smooth %s σ=%.1f)", v->label, sigma);
    return r;
}

/* ── Crop: extract subvolume ── */
Value *op_crop(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("crop", a[0], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil();
    Value *v = a[0];
    int x0=(int)a[1]->data[0], y0=(int)a[2]->data[0], z0=(int)a[3]->data[0];
    int x1=(int)a[4]->data[0], y1=(int)a[5]->data[0], z1=(int)a[6]->data[0];
    if (x0 < 0) x0=0; if (x1 > v->nx) x1=v->nx;
    if (y0 < 0) y0=0; if (y1 > v->ny) y1=v->ny;
    if (z0 < 0) z0=0; if (z1 > v->nz) z1=v->nz;
    int nx=x1-x0, ny=y1-y0, nz=z1-z0;
    if (nx<1||ny<1||nz<1) return val_new_volume3d(1,1,1,1,1,1);
    Value *r = val_new_volume3d(nx, ny, nz, v->dx, v->dy, v->dz);
    for (int zz=0; zz<nz; zz++)
        for (int yy=0; yy<ny; yy++)
            memcpy(r->data + (int64_t)zz*ny*nx + (int64_t)yy*nx,
                   v->data + (int64_t)(z0+zz)*v->ny*v->nx + (int64_t)(y0+yy)*v->nx + x0,
                   nx * sizeof(float));
    snprintf(r->label, sizeof(r->label), "(crop %s %d..%d %d..%d %d..%d)", v->label, x0,x1,y0,y1,z0,z1);
    return r;
}

/* ── Pad: extend volume to new dimensions ── */
Value *op_pad(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("pad", a[0], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil();
    Value *v = a[0];
    int nx=(int)a[1]->data[0], ny=(int)a[2]->data[0], nz=(int)a[3]->data[0];
    int x0=(int)a[4]->data[0], y0=(int)a[5]->data[0], z0=(int)a[6]->data[0];
    if (nx<v->nx) nx=v->nx; if (ny<v->ny) ny=v->ny; if (nz<v->nz) nz=v->nz;
    Value *r = val_new_volume3d(nx, ny, nz, v->dx, v->dy, v->dz);
    memset(r->data, 0, (int64_t)nx*ny*nz*sizeof(float));
    for (int z=0; z<v->nz; z++)
        for (int y=0; y<v->ny; y++)
            memcpy(r->data + (int64_t)(z0+z)*ny*nx + (int64_t)(y0+y)*nx + x0,
                   v->data + (int64_t)z*v->ny*v->nx + (int64_t)y*v->nx,
                   v->nx * sizeof(float));
    snprintf(r->label, sizeof(r->label), "(pad %s %dx%dx%d)", v->label, nx, ny, nz);
    return r;
}


/* ── Slice: extract 2D slice (view or copy) from a 3D/4D volume ── */
/* (slice vol axis z) — axis: 0=axial(xy), 1=sagittal(yz), 2=coronal(xz) */
Value *op_slice(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("slice", a[0], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil();
    Value *v = a[0];
    int axis = (int)a[1]->data[0];
    int coord = (int)a[2]->data[0];
    return val_view_slice(v, axis, coord);
}

/* ── Tslice: extract timepoint (3D view from 4D) ── */
/* (tslice vol t) */
Value *op_tslice(int c, Value **a) {
    (void)c;
    if (!ops_typechk("tslice", a[0], TYPE_VOLUME4D)) return val_new_nil();
    Value *v = a[0];
    int t = (int)a[1]->data[0];
    return val_view_tslice(v, t);
}

/* (ts-range ts t0 t1) */
Value *op_ts_range(int c, Value **a) {
    (void)c;
    if (a[0]->type != TYPE_TIMESERIES) {
        fprintf(stderr, "ERROR: ts-range expects timeseries\n");
        return val_new_nil();
    }
    Value *v = a[0];
    if (!v->data || v->nt < 1) return val_new_nil();
    int t0 = (int)a[1]->data[0];
    int t1 = (int)a[2]->data[0];
    if (t0 < 0) t0 = 0;
    if (t1 >= v->nt) t1 = v->nt - 1;
    if (t0 > t1) { int tmp = t0; t0 = t1; t1 = tmp; }
    int n = t1 - t0 + 1;
    Value *r = val_new_timeseries(n, v->tr);
    memcpy(r->data, v->data + t0, (size_t)n * sizeof(float));
    return r;
}

/* ── Copy: deep copy a value ── */
/* (copy v) */
Value *op_copy(int c, Value **a) {
    (void)c;
    return val_copy(a[0]);
}

/* ── Voxel: read a single voxel value ── */
/* (voxel vol x y z [t]) */
Value *op_voxel(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("voxel", a[0], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil();
    Value *v = a[0];
    int x = (int)a[1]->data[0];
    int y = (int)a[2]->data[0];
    int z = (int)a[3]->data[0];
    if (x < 0) x = 0; if (x >= v->nx) x = v->nx - 1;
    if (y < 0) y = 0; if (y >= v->ny) y = v->ny - 1;
    if (z < 0) z = 0; if (z >= v->nz) z = v->nz - 1;
    int64_t off = (int64_t)z * v->ny * v->nx + (int64_t)y * v->nx + x;
    float val = v->data[off];
    Value *r = val_new_volume3d(1, 1, 1, 1, 1, 1);
    r->data[0] = val;
    snprintf(r->label, sizeof(r->label), "(voxel %s %d,%d,%d)=%.3g", v->label, x, y, z, val);
    return r;
}

/* ── Affine transform ── */

Value *op_affine(int c, Value **a) {
    (void)c; (void)a;
    return val_new_affine();
}

Value *op_translate(int c, Value **a) {
    (void)c;
    float tx = a[0]->data[0], ty = a[1]->data[0], tz = a[2]->data[0];
    Value *r = val_new_affine();
    r->data[3] = tx; r->data[7] = ty; r->data[11] = tz;
    snprintf(r->label, sizeof(r->label), "#<affine translate(%.1f,%.1f,%.1f)>", tx, ty, tz);
    return r;
}

Value *op_rotate(int c, Value **a) {
    (void)c;
    float angle = a[0]->data[0] * 3.1415926535f / 180.0f;
    int axis = (int)a[1]->data[0]; /* 0=x, 1=y, 2=z */
    float s = sinf(angle), cs = cosf(angle);
    Value *r = val_new_affine();
    if (axis == 0) {
        r->data[5] = cs; r->data[6] = -s;
        r->data[9] = s; r->data[10] = cs;
    } else if (axis == 1) {
        r->data[0] = cs; r->data[2] = s;
        r->data[8] = -s; r->data[10] = cs;
    } else {
        r->data[0] = cs; r->data[1] = -s;
        r->data[4] = s; r->data[5] = cs;
    }
    snprintf(r->label, sizeof(r->label), "#<affine rotate(%.1f°, axis=%d)>", angle*180/3.1415926535, axis);
    return r;
}

Value *op_scale(int c, Value **a) {
    (void)c;
    float sx = a[0]->data[0], sy = a[1]->data[0], sz = a[2]->data[0];
    Value *r = val_new_affine();
    r->data[0] = sx; r->data[5] = sy; r->data[10] = sz;
    snprintf(r->label, sizeof(r->label), "#<affine scale(%.1f,%.1f,%.1f)>", sx, sy, sz);
    return r;
}

/* ── Apply affine to volume ── */
Value *op_apply(int c, Value **a) {
    (void)c;
    if (!ops_typechk("apply", a[0], TYPE_AFFINE)) return val_new_nil();
    if (!ops_typechk_any("apply", a[1], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil();
    Value *aff = a[0];
    Value *vol = a[1];

    Value *r;
    if (vol->type == TYPE_VOLUME4D)
        r = val_new_volume4d(vol->nx, vol->ny, vol->nz, vol->nt, vol->dx, vol->dy, vol->dz, vol->tr);
    else
        r = val_new_volume3d(vol->nx, vol->ny, vol->nz, vol->dx, vol->dy, vol->dz);

    int64_t n3 = (int64_t)vol->nx * vol->ny * vol->nz;
    int nt = vol->nt > 0 ? vol->nt : 1;

    /* Extract only the scale+translate part for simplicity */
    float sx = aff->data[0], sy = aff->data[5], sz = aff->data[10];
    float tx = aff->data[3], ty = aff->data[7], tz = aff->data[11];

    for (int t = 0; t < nt; t++) {
        float *src = vol->data + t * n3;
        float *dst = r->data + t * n3;
        for (int z = 0; z < vol->nz; z++) {
            for (int y = 0; y < vol->ny; y++) {
                for (int x = 0; x < vol->nx; x++) {
                    /* Apply inverse: find where this voxel came from */
                    float sx_v = (x - tx) / (sx + 1e-10f);
                    float sy_v = (y - ty) / (sy + 1e-10f);
                    float sz_v = (z - tz) / (sz + 1e-10f);
                    int ix = (int)(sx_v + 0.5f);
                    int iy = (int)(sy_v + 0.5f);
                    int iz = (int)(sz_v + 0.5f);
                    if (ix >= 0 && ix < vol->nx && iy >= 0 && iy < vol->ny && iz >= 0 && iz < vol->nz)
                        dst[z*n3/vol->nt + y*vol->nx + x] = src[iz*vol->ny*vol->nx + iy*vol->nx + ix];
                }
            }
        }
    }
    snprintf(r->label, sizeof(r->label), "(apply %s %s)", aff->label, vol->label);
    return r;
}
