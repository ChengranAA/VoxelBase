#include "ops_internal.h"

#include <cblas.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

/* ── Mean ───────────────────────────────────────────────────── */

typedef struct {
    Value *v;
    Value *r;
    int64_t n3;
    int nt;
} MeanArg;

static void mean_worker(void *arg, int start, int end, int tid) {
    MeanArg *a = (MeanArg *)arg;
    (void)tid;
    for (int64_t i = start; i < end; i++) {
        double sum = 0.0;
        for (int t = 0; t < a->nt; t++)
            sum += (double)a->v->data[t * a->n3 + i];
        a->r->data[i] = (float)(sum / (double)a->nt);
    }
}

Value *op_mean(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("mean", a[0], TYPE_VOLUME4D, TYPE_VOLUME3D)) return val_new_nil();
    Value *v = a[0];
    int64_t n3 = (int64_t)v->nx*v->ny*v->nz;
    int nt = v->nt > 0 ? v->nt : 1;
    /* vol3d → global scalar */
    if (v->type == TYPE_VOLUME3D) {
        Value *r = val_new_volume3d(1, 1, 1, 1.0, 1.0, 1.0);
        double sum = 0.0;
        for (int64_t i = 0; i < n3; i++) sum += (double)v->data[i];
        r->data[0] = (float)(sum / (double)n3);
        snprintf(r->label, sizeof(r->label), "(mean %s)", v->label);
        return r;
    }
    Value *r = val_new_volume3d(v->nx,v->ny,v->nz, v->dx,v->dy,v->dz);

    if (g_pool && n3 > 10000) {
        MeanArg ma = {v, r, n3, nt};
        pool_submit(g_pool, mean_worker, &ma, (int)n3);
    } else {
        for (int64_t i = 0; i < n3; i++) {
            double sum = 0.0;
            for (int t = 0; t < nt; t++) sum += (double)v->data[t*n3 + i];
            r->data[i] = (float)(sum / (double)nt);
        }
    }
    snprintf(r->label, sizeof(r->label), "(mean %s)", v->label);
    return r;
}

/* ── TMean ──────────────────────────────────────────────────── */

Value *op_tmean(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("tmean", a[0], TYPE_VOLUME4D, TYPE_VOLUME3D)) return val_new_nil();
    Value *v = a[0];
    int t0 = (int)a[1]->data[0], t1 = (int)a[2]->data[0];
    if (t0 < 0) t0 = 0; if (t1 > v->nt) t1 = v->nt;
    int nt = t1 - t0; if (nt < 1) nt = 1;
    int64_t n3 = (int64_t)v->nx*v->ny*v->nz;
    Value *r = val_new_volume3d(v->nx,v->ny,v->nz, v->dx,v->dy,v->dz);
    for (int64_t i = 0; i < n3; i++) {
        double sum = 0.0;
        for (int t = t0; t < t1; t++) sum += (double)v->data[t*n3 + i];
        r->data[i] = (float)(sum / (double)nt);
    }
    snprintf(r->label, sizeof(r->label), "(tmean %s %d %d)", v->label, t0, t1);
    return r;
}

/* ── Stdev ──────────────────────────────────────────────────── */

Value *op_stdev(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("stdev", a[0], TYPE_VOLUME4D, TYPE_VOLUME3D)) return val_new_nil();
    Value *v = a[0];
    int64_t n3 = (int64_t)v->nx * v->ny * v->nz;
    int nt = v->nt > 0 ? v->nt : 1;
    if (v->type == TYPE_VOLUME3D) {
        Value *r = val_new_volume3d(1, 1, 1, 1.0, 1.0, 1.0);
        double sum = 0.0, sum2 = 0.0;
        for (int64_t i = 0; i < n3; i++) {
            float x = v->data[i];
            sum += x; sum2 += (double)x * x;
        }
        double var = sum2 / n3 - (sum / n3) * (sum / n3);
        r->data[0] = (float)(var > 0 ? sqrt(var) : 0);
        snprintf(r->label, sizeof(r->label), "(stdev %s)", v->label);
        return r;
    }
    Value *r = val_new_volume3d(v->nx, v->ny, v->nz, v->dx, v->dy, v->dz);
    for (int64_t i = 0; i < n3; i++) {
        double sum = 0.0, sum2 = 0.0;
        for (int t = 0; t < nt; t++) {
            float x = v->data[t * n3 + i];
            sum += x; sum2 += x * x;
        }
        double var = sum2 / nt - (sum / nt) * (sum / nt);
        r->data[i] = (float)(var > 0 ? sqrt(var) : 0);
    }
    snprintf(r->label, sizeof(r->label), "(stdev %s)", v->label);
    return r;
}

/* ── Min ────────────────────────────────────────────────────── */

Value *op_min(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("min", a[0], TYPE_VOLUME4D, TYPE_VOLUME3D)) return val_new_nil();
    Value *v = a[0];
    int64_t n3 = (int64_t)v->nx * v->ny * v->nz;
    int nt = v->nt > 0 ? v->nt : 1;
    if (v->type == TYPE_VOLUME3D) {
        Value *r = val_new_volume3d(1, 1, 1, 1.0, 1.0, 1.0);
        float mn = v->data[0];
        for (int64_t i = 1; i < n3; i++)
            if (v->data[i] < mn) mn = v->data[i];
        r->data[0] = mn;
        snprintf(r->label, sizeof(r->label), "(min %s)", v->label);
        return r;
    }
    Value *r = val_new_volume3d(v->nx, v->ny, v->nz, v->dx, v->dy, v->dz);
    for (int64_t i = 0; i < n3; i++) {
        float mn = v->data[i];
        for (int t = 1; t < nt; t++) {
            float x = v->data[t * n3 + i];
            if (x < mn) mn = x;
        }
        r->data[i] = mn;
    }
    snprintf(r->label, sizeof(r->label), "(min %s)", v->label);
    return r;
}

/* ── Max ────────────────────────────────────────────────────── */

Value *op_max(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("max", a[0], TYPE_VOLUME4D, TYPE_VOLUME3D)) return val_new_nil();
    Value *v = a[0];
    int64_t n3 = (int64_t)v->nx * v->ny * v->nz;
    int nt = v->nt > 0 ? v->nt : 1;
    if (v->type == TYPE_VOLUME3D) {
        Value *r = val_new_volume3d(1, 1, 1, 1.0, 1.0, 1.0);
        float mx = v->data[0];
        for (int64_t i = 1; i < n3; i++)
            if (v->data[i] > mx) mx = v->data[i];
        r->data[0] = mx;
        snprintf(r->label, sizeof(r->label), "(max %s)", v->label);
        return r;
    }
    Value *r = val_new_volume3d(v->nx, v->ny, v->nz, v->dx, v->dy, v->dz);
    for (int64_t i = 0; i < n3; i++) {
        float mx = v->data[i];
        for (int t = 1; t < nt; t++) {
            float x = v->data[t * n3 + i];
            if (x > mx) mx = x;
        }
        r->data[i] = mx;
    }
    snprintf(r->label, sizeof(r->label), "(max %s)", v->label);
    return r;
}

/* ── Sum ────────────────────────────────────────────────────── */

Value *op_sum(int c, Value **a) {
    (void)c;
    if (!ops_typechk_any("sum", a[0], TYPE_VOLUME4D, TYPE_VOLUME3D)) return val_new_nil();
    Value *v = a[0];
    int64_t n3 = (int64_t)v->nx * v->ny * v->nz;
    int nt = v->nt > 0 ? v->nt : 1;
    if (v->type == TYPE_VOLUME3D) {
        Value *r = val_new_volume3d(1, 1, 1, 1.0, 1.0, 1.0);
        double s = 0.0;
        for (int64_t i = 0; i < n3; i++) s += (double)v->data[i];
        r->data[0] = (float)s;
        snprintf(r->label, sizeof(r->label), "(sum %s)", v->label);
        return r;
    }
    Value *r = val_new_volume3d(v->nx, v->ny, v->nz, v->dx, v->dy, v->dz);
    for (int64_t i = 0; i < n3; i++) {
        double s = 0.0;
        for (int t = 0; t < nt; t++) s += (double)v->data[t * n3 + i];
        r->data[i] = (float)s;
    }
    snprintf(r->label, sizeof(r->label), "(sum %s)", v->label);
    return r;
}

/* ── Seed ───────────────────────────────────────────────────── */

Value *op_seed(int c, Value **a) {
    (void)c;
    if (!ops_typechk("seed", a[0], TYPE_VOLUME4D)) return val_new_nil();
    Value *v = a[0];
    int sx=(int)a[1]->data[0], sy=(int)a[2]->data[0], sz=(int)a[3]->data[0];
    if (sx<0)sx=0; if(sx>=v->nx)sx=v->nx-1;
    if (sy<0)sy=0; if(sy>=v->ny)sy=v->ny-1;
    if (sz<0)sz=0; if(sz>=v->nz)sz=v->nz-1;
    int nt = v->nt;
    int64_t n3 = (int64_t)v->nx*v->ny*v->nz;
    int64_t vo = (int64_t)sx + (int64_t)sy*v->nx + (int64_t)sz*v->nx*v->ny;
    Value *r = val_new_timeseries(nt, v->tr);
    for (int t = 0; t < nt; t++) r->data[t] = v->data[t*n3 + vo];
    snprintf(r->label, sizeof(r->label), "(seed %s %d %d %d)", v->label, sx, sy, sz);
    return r;
}

/* ── Correlate ──────────────────────────────────────────────── */

typedef struct {
    int64_t n3;
    int nt;
    double *sY, *sY2;
    float *dot_f;
    double sumX, stdX;
    float *r_data;
} CorrArg;

static void corr_worker(void *arg, int start, int end, int tid) {
    CorrArg *ca = (CorrArg *)arg;
    (void)tid;
    for (int64_t i = start; i < end; i++) {
        double my = ca->sY[i] / ca->nt;
        double vy = ca->sY2[i] / ca->nt - my * my;
        if (vy < 0) vy = 0;
        double stdY = sqrt(vy);
        double num = (double)ca->dot_f[i] - ca->sumX * my;
        double denom = ca->nt * ca->stdX * stdY;
        if (denom > 1e-10) {
            float rr = (float)(num / denom);
            if (rr > 1) rr = 1;
            if (rr < -1) rr = -1;
            ca->r_data[i] = rr;
        } else {
            ca->r_data[i] = 0;
        }
    }
}

Value *op_correlate(int c, Value **a) {
    (void)c;
    if (!ops_typechk("correlate", a[0], TYPE_VOLUME4D)) return val_new_nil();
    if (!ops_typechk("correlate", a[1], TYPE_TIMESERIES)) return val_new_nil();
    Value *vol=a[0], *ts=a[1];
    int nt = ts->nt;
    int64_t n3 = (int64_t)vol->nx*vol->ny*vol->nz;
    double sumX=0,sumX2=0;
    for (int t=0;t<nt;t++){sumX+=ts->data[t]; sumX2+=ts->data[t]*ts->data[t];}
    double meanX=sumX/nt, varX=sumX2/nt-meanX*meanX;
    if(varX<1e-12)varX=1e-12;
    double stdX=sqrt(varX);
    Value *r = val_new_corrmap(vol->nx,vol->ny,vol->nz, vol->dx,vol->dy,vol->dz);
    double *sY  = calloc(n3, sizeof(double));
    double *sY2 = calloc(n3, sizeof(double));
    float  *dot_f = calloc(n3, sizeof(float));

    /* BLAS sgemv: dot = seed^T * data  (data is nt×n3 row-major → CblasTrans) */
    int n3_int = (int)n3;
    cblas_sgemv(CblasRowMajor, CblasTrans,
                nt, n3_int, 1.0f,
                vol->data, n3_int,
                ts->data, 1, 0.0f, dot_f, 1);

    /* Accumulate sum_Y, sum_Y2 in a separate pass */
    for (int t = 0; t < nt; t++) {
        float *vt = vol->data + t * n3;
        for (int64_t i = 0; i < n3; i++) {
            float y = vt[i];
            sY[i]  += y;
            sY2[i] += y * y;
        }
    }

    /* Compute Pearson r per voxel — parallelized */
    if (g_pool && n3 > 10000) {
        CorrArg ca = {n3, nt, sY, sY2, dot_f, sumX, stdX, r->data};
        pool_submit(g_pool, corr_worker, &ca, (int)n3);
    } else {
        for (int64_t i = 0; i < n3; i++) {
            double my = sY[i] / nt, vy = sY2[i] / nt - my * my;
            if (vy < 0) vy = 0;
            double stdY = sqrt(vy);
            double num = (double)dot_f[i] - sumX * my;
            double denom = nt * stdX * stdY;
            if (denom > 1e-10) {
                float rr = (float)(num / denom);
                if (rr > 1) rr = 1;
                if (rr < -1) rr = -1;
                r->data[i] = rr;
            } else {
                r->data[i] = 0;
            }
        }
    }
    free(sY); free(sY2); free(dot_f);
    snprintf(r->label,sizeof(r->label),"(correlate %s %s)",vol->label,ts->label);
    return r;
}
