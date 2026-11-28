#include "ops_internal.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* ── Element-wise binary op helpers ─────────────────────────── */

static float fn_add(float a, float b) { return a+b; }
static float fn_sub(float a, float b) { return a-b; }
static float fn_mul(float a, float b) { return a*b; }
static float fn_div(float a, float b) { return b!=0.0f ? a/b : 0.0f; }

typedef struct {
    Value *a, *b, *r;
    int64_t n;
    float (*fn)(float, float);
} EwArg;

static void ew_worker(void *arg, int start, int end, int tid) {
    EwArg *ea = (EwArg *)arg;
    (void)tid;
    for (int64_t i = start; i < end; i++)
        ea->r->data[i] = ea->fn(ea->a->data[i], ea->b->data[i]);
}

/* Element-wise binary op — strict shapes */

/* Multiply two 4x4 matrices: r = a * b */
static void mat4_mul(float *r, const float *a, const float *b) {
    for (int i = 0; i < 4; i++)
        for (int j = 0; j < 4; j++) {
            float s = 0;
            for (int k = 0; k < 4; k++) s += a[i*4 + k] * b[k*4 + j];
            r[i*4 + j] = s;
        }
}

static Value *ew_binop(Value *a, Value *b, VblType rt, float (*fn)(float,float)) {
    /* Special case: affine * affine = matrix multiply */
    if (a->type == TYPE_AFFINE && b->type == TYPE_AFFINE) {
        Value *r = val_new_affine();
        mat4_mul(r->data, a->data, b->data);
        snprintf(r->label, sizeof(r->label), "(* affine affine)");
        return r;
    }

    int64_t n = val_voxel_count(a);
    Value *r = (rt == TYPE_VOLUME4D)
        ? val_new_volume4d(a->nx,a->ny,a->nz,a->nt, a->dx,a->dy,a->dz,a->tr)
        : val_new_volume3d(a->nx,a->ny,a->nz, a->dx,a->dy,a->dz);

    if (a->nx != b->nx || a->ny != b->ny || a->nz != b->nz || a->nt != b->nt) {
        fprintf(stderr, "ERROR: shape mismatch (%dx%dx%dx%d vs %dx%dx%dx%d)\n",
                a->nx, a->ny, a->nz, a->nt, b->nx, b->ny, b->nz, b->nt);
        return val_new_nil();
    }

    if (g_pool && n > 10000) {
        EwArg ea = {a, b, r, n, fn};
        pool_submit(g_pool, ew_worker, &ea, (int)n);
    } else {
        for (int64_t i = 0; i < n; i++)
            r->data[i] = fn(a->data[i], b->data[i]);
    }
    return r;
}

Value *op_add(int c, Value **a) { (void)c; Value *r = ew_binop(a[0],a[1], a[0]->type, fn_add); snprintf(r->label, sizeof(r->label), "(+ ...)"); return r; }
Value *op_sub(int c, Value **a) { (void)c; Value *r = ew_binop(a[0],a[1], a[0]->type, fn_sub); snprintf(r->label, sizeof(r->label), "(- ...)"); return r; }
Value *op_mul(int c, Value **a) { (void)c; Value *r = ew_binop(a[0],a[1], a[0]->type, fn_mul); snprintf(r->label, sizeof(r->label), "(* ...)"); return r; }
Value *op_div(int c, Value **a) { (void)c; Value *r = ew_binop(a[0],a[1], a[0]->type, fn_div); snprintf(r->label, sizeof(r->label), "(/ ...)"); return r; }

/* ── Explicit broadcast ops: scalar → volume ────────────────── */
static Value *ew_bc(Value *vol, Value *scalar, float (*fn)(float,float)) {
    int64_t n = val_voxel_count(vol);
    float sv = scalar->data[0];
    /* If vol is a view, mutate in-place so parent sees the change */
    if (!vol->owns_data) {
        for (int64_t i = 0; i < n; i++)
            vol->data[i] = fn(vol->data[i], sv);
        return vol;
    }
    Value *r;
    if (vol->type == TYPE_VOLUME4D)
        r = val_new_volume4d(vol->nx,vol->ny,vol->nz,vol->nt, vol->dx,vol->dy,vol->dz,vol->tr);
    else
        r = val_new_volume3d(vol->nx,vol->ny,vol->nz, vol->dx,vol->dy,vol->dz);
    for (int64_t i = 0; i < n; i++)
        r->data[i] = fn(vol->data[i], sv);
    return r;
}

Value *op_bcadd(int c, Value **a) { (void)c; if (!ops_typechk_any("bc+", a[0], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil(); Value *r=ew_bc(a[0],a[1],fn_add); snprintf(r->label,sizeof(r->label),"(bc+ ...)"); return r; }
Value *op_bcsub(int c, Value **a) { (void)c; if (!ops_typechk_any("bc-", a[0], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil(); Value *r=ew_bc(a[0],a[1],fn_sub); snprintf(r->label,sizeof(r->label),"(bc- ...)"); return r; }
Value *op_bcmul(int c, Value **a) { (void)c; if (!ops_typechk_any("bc*", a[0], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil(); Value *r=ew_bc(a[0],a[1],fn_mul); snprintf(r->label,sizeof(r->label),"(bc* ...)"); return r; }
Value *op_bcdiv(int c, Value **a) { (void)c; if (!ops_typechk_any("bc/", a[0], TYPE_VOLUME3D, TYPE_VOLUME4D)) return val_new_nil(); Value *r=ew_bc(a[0],a[1],fn_div); snprintf(r->label,sizeof(r->label),"(bc/ ...)"); return r; }


/* ── Element-wise comparison ops (scalar broadcast) ── */
static Value *ew_cmp(Value *a, Value *b, int (*fn)(float,float)) {
    int64_t n = val_voxel_count(a);
    int64_t bn = val_voxel_count(b);
    int broadcast = (bn == 1);
    Value *r = val_new_mask(a->nx, a->ny, a->nz, a->dx, a->dy, a->dz);
    for (int64_t i = 0; i < n; i++) {
        float va = a->is_int ? (float)a->idata[i] : a->data[i];
        float vb = broadcast ? (b->is_int ? (float)b->idata[0] : b->data[0])
                            : (b->is_int ? (float)b->idata[i] : b->data[i]);
        r->idata[i] = fn(va, vb) ? 1 : 0;
    }
    return r;
}
static int cmp_eq(float a, float b) { return a == b; }
static int cmp_gt(float a, float b) { return a > b; }
static int cmp_lt(float a, float b) { return a < b; }
static int cmp_and(float a, float b) { return (a > 0) && (b > 0); }
static int cmp_or(float a, float b)  { return (a > 0) || (b > 0); }

Value *op_eq(int c, Value **a)  { (void)c; Value *r=ew_cmp(a[0],a[1],cmp_eq);  snprintf(r->label,sizeof(r->label),"(==)"); return r; }
Value *op_gt(int c, Value **a)  { (void)c; Value *r=ew_cmp(a[0],a[1],cmp_gt);  snprintf(r->label,sizeof(r->label),"(>)"); return r; }
Value *op_lt(int c, Value **a)  { (void)c; Value *r=ew_cmp(a[0],a[1],cmp_lt);  snprintf(r->label,sizeof(r->label),"(<)"); return r; }
Value *op_and(int c, Value **a) { (void)c; Value *r=ew_cmp(a[0],a[1],cmp_and); snprintf(r->label,sizeof(r->label),"(&&)"); return r; }
Value *op_or(int c, Value **a)  { (void)c; Value *r=ew_cmp(a[0],a[1],cmp_or);  snprintf(r->label,sizeof(r->label),"(||)"); return r; }
