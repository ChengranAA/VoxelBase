#include "app_state.h"
#include "load/loader.h"

static int clamp_index(int value, int dimension) {
    if (dimension <= 0) return 0;
    if (value < 0) return 0;
    if (value >= dimension) return dimension - 1;
    return value;
}

static void sync_active_crosshair(App *app) {
    ImageSlot *slot = &app->slots[app->active_slot];
    if (slot->cross_sync) {
        slot->cx = clamp_index((int)(app->ch_fx * slot->nx + 0.5), slot->nx);
        slot->cy = clamp_index((int)(app->ch_fy * slot->ny + 0.5), slot->ny);
        slot->cz = clamp_index((int)(app->ch_fz * slot->nz + 0.5), slot->nz);
        app->cx = slot->cx;
        app->cy = slot->cy;
        app->cz = slot->cz;
    }
}

void app_get_effective_crosshair(const App *app, int *x, int *y, int *z) {
    const ImageSlot *slot = &app->slots[app->active_slot];
    *x = slot->cross_sync ? app->cx : slot->cx;
    *y = slot->cross_sync ? app->cy : slot->cy;
    *z = slot->cross_sync ? app->cz : slot->cz;
}

void app_set_crosshair(App *app, int x, int y, int z) {
    if (!app || app->active_slot < 0 || app->active_slot >= app->num_slots) return;

    ImageSlot *active = &app->slots[app->active_slot];
    x = clamp_index(x, active->nx);
    y = clamp_index(y, active->ny);
    z = clamp_index(z, active->nz);

    if (active->cross_sync) {
        app->cx = x;
        app->cy = y;
        app->cz = z;
        app->ch_fx = active->nx > 1 ? (double)x / active->nx : 0.5;
        app->ch_fy = active->ny > 1 ? (double)y / active->ny : 0.5;
        app->ch_fz = active->nz > 1 ? (double)z / active->nz : 0.5;
        for (int i = 0; i < app->num_slots; i++) {
            ImageSlot *slot = &app->slots[i];
            if (!slot->cross_sync) continue;
            slot->cx = clamp_index((int)(app->ch_fx * slot->nx + 0.5), slot->nx);
            slot->cy = clamp_index((int)(app->ch_fy * slot->ny + 0.5), slot->ny);
            slot->cz = clamp_index((int)(app->ch_fz * slot->nz + 0.5), slot->nz);
        }
    } else {
        active->cx = x;
        active->cy = y;
        active->cz = z;
    }
    app->dirty_slices = 1;
}

void app_init_defaults(App *app) {
    app->sidebar_expanded = 0;
    app->sidebar_w = 100;
    app->sidebar_at_bottom = 0;
    app->sidebar_scroll_y = 0;
    app->sidebar_scroll_x = 0;
    app->active_panel_tab = 0;
    app->zoom = 1.0;
    app->seg_opacity = 0.5;
    app->ovl_opacity = 0.5;
    app->ovl_thresh = 0.0;
    app->pending_remove_slot = -1;
    app->dirty_slices = 1;
}

int app_init_buffers(App *app) {
    int max_nx = 1, max_ny = 1, max_nz = 1;
    for (int i = 0; i < app->num_slots; i++) {
        if (app->slots[i].nx > max_nx) max_nx = app->slots[i].nx;
        if (app->slots[i].ny > max_ny) max_ny = app->slots[i].ny;
        if (app->slots[i].nz > max_nz) max_nz = app->slots[i].nz;
    }

    if (app->ch_fx == 0.0 && app->ch_fy == 0.0 && app->ch_fz == 0.0 && app->num_slots > 0)
        app->ch_fx = app->ch_fy = app->ch_fz = 0.5;
    if (app->num_slots > 0 && app->cx == 0 && app->cy == 0 && app->cz == 0) {
        ImageSlot *slot = &app->slots[0];
        app->cx = slot->nx / 2; app->cy = slot->ny / 2; app->cz = slot->nz / 2;
        app->ch_fx = app->ch_fy = app->ch_fz = 0.5;
    }
    for (int i = 0; i < app->num_slots; i++) {
        ImageSlot *slot = &app->slots[i];
        if (!slot->cross_sync) continue;
        slot->cx = clamp_index((int)(app->ch_fx * slot->nx + 0.5), slot->nx);
        slot->cy = clamp_index((int)(app->ch_fy * slot->ny + 0.5), slot->ny);
        slot->cz = clamp_index((int)(app->ch_fz * slot->nz + 0.5), slot->nz);
    }
    if (app->num_slots > 0 && app->active_slot >= 0 && app->active_slot < app->num_slots) {
        ImageSlot *slot = &app->slots[app->active_slot];
        if (slot->cross_sync) app->cx = slot->cx, app->cy = slot->cy, app->cz = slot->cz;
    }

    float *axial_slice = malloc((size_t)max_nx * max_ny * sizeof(float));
    float *sagittal_slice = malloc((size_t)max_ny * max_nz * sizeof(float));
    float *coronal_slice = malloc((size_t)max_nx * max_nz * sizeof(float));
    float *seg_axial_slice = calloc((size_t)max_nx * max_ny, sizeof(float));
    float *seg_sagittal_slice = calloc((size_t)max_ny * max_nz, sizeof(float));
    float *seg_coronal_slice = calloc((size_t)max_nx * max_nz, sizeof(float));
    float *ovl_axial_slice = calloc((size_t)max_nx * max_ny, sizeof(float));
    float *ovl_sagittal_slice = calloc((size_t)max_ny * max_nz, sizeof(float));
    float *ovl_coronal_slice = calloc((size_t)max_nx * max_nz, sizeof(float));
    uint8_t *rgba_axial = malloc((size_t)max_nx * max_ny * 4);
    uint8_t *rgba_sagittal = malloc((size_t)max_ny * max_nz * 4);
    uint8_t *rgba_coronal = malloc((size_t)max_nx * max_nz * 4);

    if (!axial_slice || !sagittal_slice || !coronal_slice ||
        !seg_axial_slice || !seg_sagittal_slice || !seg_coronal_slice ||
        !ovl_axial_slice || !ovl_sagittal_slice || !ovl_coronal_slice ||
        !rgba_axial || !rgba_sagittal || !rgba_coronal) {
        free(axial_slice); free(sagittal_slice); free(coronal_slice);
        free(seg_axial_slice); free(seg_sagittal_slice); free(seg_coronal_slice);
        free(ovl_axial_slice); free(ovl_sagittal_slice); free(ovl_coronal_slice);
        free(rgba_axial); free(rgba_sagittal); free(rgba_coronal);
        return 0;
    }

    free(app->axial_slice); free(app->sagittal_slice); free(app->coronal_slice);
    free(app->seg_axial_slice); free(app->seg_sagittal_slice); free(app->seg_coronal_slice);
    free(app->ovl_axial_slice); free(app->ovl_sagittal_slice); free(app->ovl_coronal_slice);
    free(app->rgba_axial); free(app->rgba_sagittal); free(app->rgba_coronal);
    app->axial_slice = axial_slice;
    app->sagittal_slice = sagittal_slice;
    app->coronal_slice = coronal_slice;
    app->seg_axial_slice = seg_axial_slice;
    app->seg_sagittal_slice = seg_sagittal_slice;
    app->seg_coronal_slice = seg_coronal_slice;
    app->ovl_axial_slice = ovl_axial_slice;
    app->ovl_sagittal_slice = ovl_sagittal_slice;
    app->ovl_coronal_slice = ovl_coronal_slice;
    app->rgba_axial = rgba_axial;
    app->rgba_sagittal = rgba_sagittal;
    app->rgba_coronal = rgba_coronal;
    return 1;
}

int app_select_slot(App *app, int slot_index) {
    if (!app || slot_index < 0 || slot_index >= app->num_slots) return 0;
    app->active_slot = slot_index;
    sync_active_crosshair(app);
    app->force_texture_recreate = 1;
    app->dirty_slices = 1;
    return 1;
}

static void destroy_slot(ImageSlot *slot) {
    progressive_cleanup_slot(slot);
    nifti_image_free(slot->nim);
    free(slot->vol);
    free(slot->ts_data);
    if (slot->thumbnail.id > 0) UnloadTexture(slot->thumbnail);
    for (int i = 0; i < slot->num_segs; i++) {
        nifti_image_free(slot->segs[i].nim);
        free(slot->segs[i].vol);
    }
    for (int i = 0; i < slot->num_ovls; i++) {
        nifti_image_free(slot->ovls[i].nim);
        free(slot->ovls[i].vol);
    }
}

int app_remove_slot(App *app, int slot_index) {
    if (!app || slot_index < 0 || slot_index >= app->num_slots) return 0;
    destroy_slot(&app->slots[slot_index]);
    for (int i = slot_index; i < app->num_slots - 1; i++) app->slots[i] = app->slots[i + 1];
    app->num_slots--;
    memset(&app->slots[app->num_slots], 0, sizeof(ImageSlot));
    if (app->num_slots == 0) {
        app->active_slot = 0;
    } else {
        if (app->active_slot >= app->num_slots) app->active_slot = app->num_slots - 1;
        app_select_slot(app, app->active_slot);
        if (!app->slots[app->active_slot].cross_sync) {
            ImageSlot *slot = &app->slots[app->active_slot];
            app->cx = clamp_index(slot->cx, slot->nx);
            app->cy = clamp_index(slot->cy, slot->ny);
            app->cz = clamp_index(slot->cz, slot->nz);
        }
        if (!app_init_buffers(app)) app->should_close = 1;
    }
    app->pending_remove_slot = -1;
    return 1;
}

void app_destroy(App *app) {
    if (!app) return;
    for (int i = 0; i < app->num_slots; i++) destroy_slot(&app->slots[i]);
    if (app->tex_axial.id > 0) UnloadTexture(app->tex_axial);
    if (app->tex_sagittal.id > 0) UnloadTexture(app->tex_sagittal);
    if (app->tex_coronal.id > 0) UnloadTexture(app->tex_coronal);
    free(app->axial_slice); free(app->sagittal_slice); free(app->coronal_slice);
    free(app->seg_axial_slice); free(app->seg_sagittal_slice); free(app->seg_coronal_slice);
    free(app->ovl_axial_slice); free(app->ovl_sagittal_slice); free(app->ovl_coronal_slice);
    free(app->rgba_axial); free(app->rgba_sagittal); free(app->rgba_coronal);
    free(app->repl_pending_vol);
    app->repl_pending_vol = NULL;
    app->repl_pending_has_data = 0;
}
