#include "ops.h"

#include <string.h>

/* Op table — load/save handled in graph.c, not here */
static OpDef g_ops[] = {
    {"mean",      op_mean,      1, 1},
    {"tmean",     op_tmean,     3, 3},
    {"add",       op_add,       2, 2},
    {"sub",       op_sub,       2, 2},
    {"mul",       op_mul,       2, 2},
    {"div",       op_div,       2, 2},
    {"seed",      op_seed,      4, 4},
    {"correlate", op_correlate, 2, 2},
    {"threshold", op_threshold, 2, 2},
    {"mask",      op_mask,      2, 2},
    {"mask-int",  op_mask_int,  3, 3},
    {"vol3d",     op_vol3d,     3, 4},
    {"vol4d",     op_vol4d,     5, 6},
    {"noise",     op_noise,     3, 4},
    {"stdev",     op_stdev,     1, 1},
    {"min",       op_min,       1, 1},
    {"max",       op_max,       1, 1},
    {"sum",       op_sum,       1, 1},
    {"smooth",    op_smooth,    2, 2},
    {"crop",      op_crop,      7, 7},
    {"pad",       op_pad,       7, 7},
    {"bandpass",  op_bandpass,  3, 3},
    {"detrend",   op_detrend,   1, 1},
    {"drift",       op_drift,       1, 2},
    {"tstd",      op_tstd,      1, 1},
    {"eq",        op_eq,        2, 2},
    {"gt",        op_gt,        2, 2},
    {"lt",        op_lt,        2, 2},
    {"and",       op_and,       2, 2},
    {"or",        op_or,        2, 2},
    {"bc+",       op_bcadd,     2, 2},
    {"bc-",       op_bcsub,     2, 2},
    {"bc*",       op_bcmul,     2, 2},
    {"bc/",       op_bcdiv,     2, 2},
    {"slice",     op_slice,     3, 3},
    {"tslice",    op_tslice,    2, 2},
    {"ts-range",  op_ts_range,  3, 3},
    {"copy",      op_copy,      1, 1},
    {"voxel",     op_voxel,     3, 4},
    {"affine",    op_affine,    0, 0},
    {"translate", op_translate, 3, 3},
    {"rotate",    op_rotate,    4, 4},
    {"scale",     op_scale,     3, 4},
    {"apply",     op_apply,     2, 2},
    {NULL, NULL, 0, 0},
};

OpDef *op_find(const char *name) {
    for (int i = 0; g_ops[i].name; i++)
        if (strcmp(g_ops[i].name, name) == 0) return &g_ops[i];
    return NULL;
}
