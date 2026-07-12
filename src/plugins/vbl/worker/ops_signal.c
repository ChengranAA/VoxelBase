#include "ops_internal.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* ── Bandpass: frequency-domain filter (simple: mean subtraction + boxcar) ── */
Value *op_bandpass(int c, Value **a) {
    (void)c;
    /* accept timeseries directly */
    if (a[0]->type == TYPE_TIMESERIES) {
        Value *v = a[0];
        if (!v->data || v->nt < 1) return val_new_nil();
        float lo = a[1]->data[0];
        float hi = a[2]->data[0];
        if (lo <= 0) lo = 0;
        int nt = v->nt;
        int lo_w = (int)(lo > 0 ? v->tr > 0 ? lo / v->tr : lo : 0);
        int hi_w = (int)(hi > 0 ? v->tr > 0 ? hi / v->tr : hi : nt / 4);
        if (lo_w < 0) lo_w = 0;
        if (hi_w < 1) hi_w = 1;
        if (hi_w > nt / 2) hi_w = nt / 2;
        float *tmp = malloc(nt * sizeof(float));
        if (!tmp) return val_new_nil();
        memcpy(tmp, v->data, nt * sizeof(float));
        if (lo_w > 0) {
            float *run = calloc(nt, sizeof(float));
            if (!run) { free(tmp); return val_new_nil(); }
            for (int t = 0; t < nt; t++) {
                int w0 = t - lo_w; if (w0 < 0) w0 = 0;
                int w1 = t + lo_w; if (w1 >= nt) w1 = nt - 1;
                float sum = 0; int cnt = 0;
                for (int j = w0; j <= w1; j++) { sum += v->data[j]; cnt++; }
                run[t] = sum / cnt;
            }
            for (int t = 0; t < nt; t++) tmp[t] -= run[t];
            free(run);
        }
        if (hi_w > 0 && hi_w < nt / 2) {
            float *lp = calloc(nt, sizeof(float));
            if (!lp) { free(tmp); return val_new_nil(); }
            for (int t = 0; t < nt; t++) {
                int w0 = t - hi_w; if (w0 < 0) w0 = 0;
                int w1 = t + hi_w; if (w1 >= nt) w1 = nt - 1;
                float sum = 0; int cnt = 0;
                for (int j = w0; j <= w1; j++) { sum += tmp[j]; cnt++; }
                lp[t] = sum / cnt;
            }
            memcpy(tmp, lp, nt * sizeof(float));
            free(lp);
        }
        Value *r = val_new_timeseries(nt, v->tr);
        memcpy(r->data, tmp, nt * sizeof(float));
        free(tmp);
        return r;
    }
    if (!ops_typechk_any("bandpass", a[0], TYPE_VOLUME4D, TYPE_VOLUME3D)) return val_new_nil();
    Value *v = a[0];
    float lo = a[1]->data[0];
    float hi = a[2]->data[0];
    if (lo <= 0) lo = 0;
    int64_t n3 = (int64_t)v->nx * v->ny * v->nz;
    int nt = v->nt;
    Value *r = val_new_volume4d(v->nx, v->ny, v->nz, nt, v->dx, v->dy, v->dz, v->tr);

    /* Simple approach: detrend + moving-average bandpass */
    for (int64_t i = 0; i < n3; i++) {
        /* Extract timeseries */
        double *ts = malloc(nt * sizeof(double));
        for (int t = 0; t < nt; t++) ts[t] = v->data[t * n3 + i];

        /* Subtract linear trend */
        double sx=0, sy=0, sxx=0, sxy=0;
        for (int t=0; t<nt; t++) { double tx=t; sx+=tx; sy+=ts[t]; sxx+=tx*tx; sxy+=tx*ts[t]; }
        double a_slope = (nt*sxy - sx*sy) / (nt*sxx - sx*sx + 1e-10);
        double a_int = (sy - a_slope*sx) / nt;
        for (int t=0; t<nt; t++) ts[t] -= (a_slope*t + a_int);

        /* Low-pass: moving average with window = lo */
        int win = (int)lo;
        if (win < 1) win = 1;
        if (win >= nt) win = nt - 1;
        double *lp = malloc(nt * sizeof(double));
        for (int t=0; t<nt; t++) {
            int t0 = t - win/2, t1 = t0 + win;
            if (t0 < 0) t0 = 0; if (t1 > nt) { t1 = nt; t0 = nt - win; }
            double s = 0; for (int u=t0; u<t1; u++) s += ts[u];
            lp[t] = s / (t1 - t0);
        }

        /* High-pass: subtract low-pass */
        for (int t=0; t<nt; t++) r->data[t * n3 + i] = (float)(ts[t] - (hi > 0 ? lp[t] : 0));
        free(ts); free(lp);
    }
    snprintf(r->label, sizeof(r->label), "(bandpass %s lo=%.1f hi=%.1f)", v->label, lo, hi);
    return r;
}

/* ── Detrend: remove linear trend per voxel ── */
Value *op_detrend(int c, Value **a) {
    (void)c;
    /* accept timeseries directly */
    if (a[0]->type == TYPE_TIMESERIES) {
        Value *v = a[0];
        if (!v->data || v->nt < 1) return val_new_nil();
        int nt = v->nt;
        double sx = 0, sy = 0, sxx = 0, sxy = 0;
        for (int t = 0; t < nt; t++) {
            double tx = t;
            float y = v->data[t];
            sx += tx; sy += y; sxx += tx * tx; sxy += tx * y;
        }
        double slope = (nt * sxy - sx * sy) / (nt * sxx - sx * sx + 1e-10);
        double intercept = (sy - slope * sx) / nt;
        Value *r = val_new_timeseries(nt, v->tr);
        for (int t = 0; t < nt; t++)
            r->data[t] = v->data[t] - (float)(slope * t + intercept);
        return r;
    }
    if (!ops_typechk_any("detrend", a[0], TYPE_VOLUME4D, TYPE_VOLUME3D)) return val_new_nil();
    Value *v = a[0];
    int64_t n3 = (int64_t)v->nx * v->ny * v->nz;
    int nt = v->nt;
    Value *r = val_new_volume4d(v->nx, v->ny, v->nz, nt, v->dx, v->dy, v->dz, v->tr);
    for (int64_t i = 0; i < n3; i++) {
        double sx=0, sy=0, sxx=0, sxy=0;
        for (int t=0; t<nt; t++) { double tx=t; float y=v->data[t*n3+i]; sx+=tx; sy+=y; sxx+=tx*tx; sxy+=tx*y; }
        double slope = (nt*sxy - sx*sy) / (nt*sxx - sx*sx + 1e-10);
        double inter = (sy - slope*sx) / nt;
        for (int t=0; t<nt; t++) r->data[t*n3+i] = (float)(v->data[t*n3+i] - (slope*t + inter));
    }
    snprintf(r->label, sizeof(r->label), "(detrend %s)", v->label);
    return r;
}

/* ── Drift: frame-wise displacement ──────────────────────────── */
/* RMS diff between consecutive frames, optional downsampling stride */
Value *op_drift(int c, Value **a) {
    if (!ops_typechk("drift", a[0], TYPE_VOLUME4D)) return val_new_nil();
    Value *v = a[0];
    int factor = (c >= 2) ? (int)a[1]->data[0] : 1;
    if (factor < 1) factor = 1;

    int nt = v->nt;
    int64_t n3 = (int64_t)v->nx * v->ny * v->nz;
    int64_t n_eff = (n3 + factor - 1) / factor;
    Value *r = val_new_timeseries(nt, v->tr);
    float *f0 = malloc((size_t)n3 * sizeof(float));
    for (int64_t i = 0; i < n3; i++) f0[i] = v->data[i];
    for (int t = 0; t < nt; t++) {
        double sum = 0.0;
        int64_t count = 0;
        for (int64_t i = 0; i < n3; i += factor) {
            if (fabsf(f0[i]) < 1e-6f) continue;
            sum += (double)fabsf(v->data[t * n3 + i] - f0[i]);
            count++;
        }
        r->data[t] = count > 0 ? (float)(sum / (double)count) : 0.0f;
    }
    free(f0);
    snprintf(r->label, sizeof(r->label), "(drift %s)", v->label);
    return r;
}

/* ── Tstd: temporal standard deviation ── */
Value *op_tstd(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("tstd", a[0], TYPE_VOLUME4D, TYPE_VOLUME3D)) return val_new_nil();
    Value *v = a[0];
    int64_t n3 = (int64_t)v->nx * v->ny * v->nz;
    int nt = v->nt;
    Value *r = val_new_volume3d(v->nx, v->ny, v->nz, v->dx, v->dy, v->dz);
    for (int64_t i = 0; i < n3; i++) {
        double s=0, s2=0;
        for (int t=0; t<nt; t++) { float x=v->data[t*n3+i]; s+=x; s2+=x*x; }
        double var = s2/nt - (s/nt)*(s/nt);
        r->data[i] = (float)(var > 0 ? sqrt(var) : 0);
    }
    snprintf(r->label, sizeof(r->label), "(tstd %s)", v->label);
    return r;
}
