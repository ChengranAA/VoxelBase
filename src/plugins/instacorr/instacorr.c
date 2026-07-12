/*
 *  InstaCorr Plugin — instantaneous correlation mapping
 *
 *  This plugin replaces the legacy src/instacorr/instacorr.c module.
 *  All per-slot state lives in InstaCorrSlot, allocated on init.
 */

#include "instacorr_internal.h"

extern void draw_corr_overlay(gf_fb *fb, gf_irect r, const float *corr,
                              int corr_w, int corr_h, double thresh);

Plugin instacorr_plugin;

static int ica_init(App *a) {
    InstaCorrState *st = (InstaCorrState *)calloc(1, sizeof(InstaCorrState));
    if (!st) return 1;
    st->max_slots = a->num_slots > 0 ? a->num_slots : MAX_PLUGINS;
    st->slots = (InstaCorrSlot *)calloc((size_t)st->max_slots, sizeof(InstaCorrSlot));
    if (!st->slots) { free(st); return 1; }
    instacorr_plugin.ctx = st;
    return 0;
}

static int ica_keyboard(App *a, int key, int mod, int pressed) {
    (void)mod;
    if (!pressed) return 0;
    InstaCorrState *st = (InstaCorrState *)instacorr_plugin.ctx;
    if (!st) return 0;
    if (a->active_slot < 0 || a->active_slot >= st->max_slots) return 0;
    InstaCorrSlot *c = &st->slots[a->active_slot];

    if (key == BK_KEY_I) {
        ImageSlot *cs = &CUR_SLOT(a);
        if (!c->corr_setup_done && cs->nt > 1) {
            /* lazy setup on first press */
            if (!instacorr_setup(a, st)) {
                fprintf(stderr, "InstaCorr: setup failed\n");
                return 1; /* consumed even on failure */
            }
        }
        if (c->corr_setup_done) {
            c->corr_mode = !c->corr_mode;
            /* swap raw/smoothed data on toggle */
            if (c->corr_vol_backup) {
                float *tmp = cs->vol;
                cs->vol = c->corr_vol_backup;
                c->corr_vol_backup = tmp;
            }
        } else {
            fprintf(stderr, "InstaCorr: not available (need 4D dataset)\n");
        }
        return 1; /* consumed */
    }

    if (key == BK_KEY_U) {
        if (c->corr_mode) { c->corr_thresh += 0.05f; if (c->corr_thresh > 0.95f) c->corr_thresh = 0.95f; }
        return 1;
    }

    if (key == BK_KEY_J) {
        if (c->corr_mode) { c->corr_thresh -= 0.05f; if (c->corr_thresh < 0.0f) c->corr_thresh = 0.0f; }
        return 1;
    }

    return 0;
}

static int ica_mouse_click(App *a, int btn, int mod, int pressed) {
    (void)mod;
    if (btn != BK_MOUSE_LEFT || !pressed) return 0;
    InstaCorrState *st = (InstaCorrState *)instacorr_plugin.ctx;
    if (!st) return 0;
    if (a->active_slot < 0 || a->active_slot >= st->max_slots) return 0;
    InstaCorrSlot *c = &st->slots[a->active_slot];
    if (c->corr_mode && c->corr_setup_done) {
        instacorr_compute(a, st, a->cx, a->cy, a->cz);
        return 1; /* consumed */
    }
    return 0;
}

static void ica_slice_override(App *a, int view, int coord, float *buf) {
    InstaCorrState *st = (InstaCorrState *)instacorr_plugin.ctx;
    if (!st) return;
    if (a->active_slot < 0 || a->active_slot >= st->max_slots) return;
    InstaCorrSlot *c = &st->slots[a->active_slot];
    if (!c->corr_mode || !c->corr_seed_valid) return;

    ImageSlot *cs = &CUR_SLOT(a);

    /* Ensure corr buffers are allocated (depends on slot dimensions) */
    int nx = cs->nx, ny = cs->ny, nz = cs->nz;
    if (!c->corr_axial_buf) {
        int max_xy = nx * ny;
        int max_xz = nx * nz;
        int max_yz = ny * nz;
        c->corr_axial_buf   = (float *)calloc((size_t)max_xy, sizeof(float));
        c->corr_sagittal_buf = (float *)calloc((size_t)max_yz, sizeof(float));
        c->corr_coronal_buf  = (float *)calloc((size_t)max_xz, sizeof(float));
        c->corr_zoom_axial_buf   = (float *)calloc((size_t)max_xy, sizeof(float));
        c->corr_zoom_sagittal_buf = (float *)calloc((size_t)max_yz, sizeof(float));
        c->corr_zoom_coronal_buf  = (float *)calloc((size_t)max_xz, sizeof(float));
        c->corr_seed_ts = (float *)calloc((size_t)cs->nt, sizeof(float));
    }

    int src_w, src_h;
    float *corr_buf;

    if (view == 0) {
        /* axial: coord = z */
        if (!c->corr_axial_buf) return;
        instacorr_extract_axial_slice(cs, c, coord);
        corr_buf = c->corr_axial_buf;
        src_w = nx; src_h = ny;
    } else if (view == 1) {
        /* sagittal: coord = x */
        if (!c->corr_sagittal_buf) return;
        instacorr_extract_sagittal_slice(cs, c, coord);
        corr_buf = c->corr_sagittal_buf;
        src_w = ny; src_h = nz;
    } else {
        /* coronal: coord = y */
        if (!c->corr_coronal_buf) return;
        instacorr_extract_coronal_slice(cs, c, coord);
        corr_buf = c->corr_coronal_buf;
        src_w = nx; src_h = nz;
    }

    /* Copy corr data into the main slice buffer */
    for (int row = 0; row < src_h; row++)
        memcpy(buf + (size_t)row * src_w,
               corr_buf + (size_t)row * src_w,
               (size_t)src_w * sizeof(float));
}

static void ica_render_overlay(App *a) {
    InstaCorrState *st = (InstaCorrState *)instacorr_plugin.ctx;
    if (!st) return;
    if (a->active_slot < 0 || a->active_slot >= st->max_slots) return;
    InstaCorrSlot *c = &st->slots[a->active_slot];
    if (!c->corr_mode || !c->corr_seed_valid) return;

    ImageSlot *cs = &CUR_SLOT(a);

    /* Draw threshold overlay using corr data in the main slice buffers,
     * which was filled by slice_override.  The draw_corr_overlay function
     * handles colormap and thresholding. */
    if (c->corr_axial_buf && a->axial_rect.x1 > a->axial_rect.x0)
        draw_corr_overlay(&a->plm_fb, a->axial_rect,
                          c->corr_axial_buf, cs->nx, cs->ny, c->corr_thresh);
    if (c->corr_sagittal_buf && a->sagittal_rect.x1 > a->sagittal_rect.x0)
        draw_corr_overlay(&a->plm_fb, a->sagittal_rect,
                          c->corr_sagittal_buf, cs->ny, cs->nz, c->corr_thresh);
    if (c->corr_coronal_buf && a->coronal_rect.x1 > a->coronal_rect.x0)
        draw_corr_overlay(&a->plm_fb, a->coronal_rect,
                          c->corr_coronal_buf, cs->nx, cs->nz, c->corr_thresh);
}

static void ica_shutdown(App *a) {
    (void)a;
    InstaCorrState *st = (InstaCorrState *)instacorr_plugin.ctx;
    if (st) {
        if (st->slots) {
            for (int i = 0; i < st->max_slots; i++) {
                InstaCorrSlot *c = &st->slots[i];
                free(c->corr_sum); free(c->corr_sum2); free(c->corr_std);
                free(c->corr_mask); free(c->corr_map); free(c->corr_idx);
                free(c->corr_vol_backup); free(c->corr_seed_ts); free(c->corr_std_dt);
                free(c->corr_axial_buf); free(c->corr_sagittal_buf); free(c->corr_coronal_buf);
                free(c->corr_zoom_axial_buf); free(c->corr_zoom_sagittal_buf); free(c->corr_zoom_coronal_buf);
            }
            free(st->slots);
        }
        free(st);
    }
    instacorr_plugin.ctx = NULL;
}

/* ═══════════════════════════════════════════════════════════════════
 *  Plugin descriptor
 * ═══════════════════════════════════════════════════════════════════ */

Plugin instacorr_plugin = {
    .name           = "instacorr",
    .ctx            = NULL,
    .init           = ica_init,
    .keyboard       = ica_keyboard,
    .mouse_click    = ica_mouse_click,
    .slice_override = ica_slice_override,
    .render_overlay = ica_render_overlay,
    .shutdown       = ica_shutdown,
};
