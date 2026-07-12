#ifndef VOXELBASE_INSTACORR_INTERNAL_H
#define VOXELBASE_INSTACORR_INTERNAL_H

/*
 * Private contract between the plugin hooks and correlation engine.
 * The public plugin ABI remains entirely in instacorr.c.
 */
#include "core/app.h"
#include "core/plugin.h"
#include "widgets/widgets.h"

#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CORR_CLIP_FRACTION 0.3f
#define CORR_SMOOTH_FWHM   0.2f
#define CORR_PEELS         1
#define CORR_NN            2

typedef struct {
    int corr_mode;
    int corr_setup_done;
    double *corr_sum, *corr_sum2, *corr_std, *corr_std_dt;
    uint8_t *corr_mask;
    int64_t *corr_idx;
    int corr_nbrain;
    double *corr_map;
    int corr_seed_x, corr_seed_y, corr_seed_z;
    int corr_seed_valid;
    float *corr_seed_ts;
    float corr_thresh;
    float *corr_vol_backup;
    float *corr_axial_buf, *corr_sagittal_buf, *corr_coronal_buf;
    float *corr_zoom_axial_buf, *corr_zoom_sagittal_buf, *corr_zoom_coronal_buf;
} InstaCorrSlot;

typedef struct {
    InstaCorrSlot *slots;
    int max_slots;
} InstaCorrState;

int instacorr_setup(App *app, InstaCorrState *state);
void instacorr_compute(App *app, InstaCorrState *state, int x, int y, int z);
void instacorr_extract_axial_slice(ImageSlot *slot, InstaCorrSlot *corr, int z);
void instacorr_extract_sagittal_slice(ImageSlot *slot, InstaCorrSlot *corr, int x);
void instacorr_extract_coronal_slice(ImageSlot *slot, InstaCorrSlot *corr, int y);

#endif
