#ifndef VBL_OPS_INTERNAL_H
#define VBL_OPS_INTERNAL_H

#include "ops.h"
#include "pool.h"

#include <stdio.h>

static inline const char *ops_type_name(VblType type) {
    switch (type) {
        case TYPE_VOLUME4D:   return "volume4d";
        case TYPE_VOLUME3D:   return "volume3d";
        case TYPE_CORRMAP:    return "corrmap";
        case TYPE_TIMESERIES: return "timeseries";
        case TYPE_MASK:       return "mask";
        case TYPE_AFFINE:     return "affine";
        default:              return "?";
    }
}

static inline int ops_typechk(const char *op, Value *value, VblType expected) {
    if (value->type != expected) {
        fprintf(stderr, "ERROR: %s expects %s, got %s\n",
                op, ops_type_name(expected), ops_type_name(value->type));
        return 0;
    }
    return 1;
}

static inline int ops_typechk_any(const char *op, Value *value,
                                  VblType first, VblType second) {
    if (value->type != first && value->type != second) {
        fprintf(stderr, "ERROR: %s expects %s or %s, got %s\n",
                op, ops_type_name(first), ops_type_name(second),
                ops_type_name(value->type));
        return 0;
    }
    return 1;
}

#endif
