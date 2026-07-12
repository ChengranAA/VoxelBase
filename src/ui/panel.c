#include <stdio.h>
#include "raygui.h"
#include "ui/panel.h"
#include "ui/repl_panel.h"

static const char *tab_names[] = {"File", "Cursor", "Contrast", "View", "Layers", "REPL"};

static const char *cmap_names = "Gray;Hot;Jet;Bone;Coolwarm";

void draw_panel(App *app, Rectangle bounds) {
    /* Zero-slot mode: REPL-only, no tabs */
    if (app->num_slots == 0) {
        app->active_panel_tab = 5; /* force REPL */
        draw_repl_panel(app, bounds);
        return;
    }
    ImageSlot *cs = &app->slots[app->active_slot];

    /* Tab bar — dynamic width (shrinks with panel) */
    Rectangle tab_rect = {bounds.x, bounds.y, bounds.width, 22};
    float tab_w = tab_rect.width / 6.0f;
    for (int ti = 0; ti < 6; ti++) {
        Rectangle tr = {tab_rect.x + ti * tab_w, tab_rect.y, tab_w, tab_rect.height};
        bool t_active = (ti == app->active_panel_tab) ? true : false;
        GuiToggle(tr, tab_names[ti], &t_active);
        if (t_active && ti != app->active_panel_tab) app->active_panel_tab = ti;
    }
    /* line under tabs */
    DrawRectangle((int)tab_rect.x, (int)(tab_rect.y + tab_rect.height - 1),
                  (int)tab_rect.width, 1, GetColor(GuiGetStyle(TOGGLE, BORDER_COLOR_NORMAL)));

    /* Body — plain raylib draw to avoid raygui scissor interference */
    Rectangle body = {bounds.x, bounds.y + 22, bounds.width, bounds.height - 22};
    DrawRectangleRec(body, (Color){25,25,30,255});
    DrawRectangleLinesEx(body, 1, (Color){50,50,55,255});
    Rectangle inner = {body.x + 6, body.y + 6, body.width - 12, body.height - 12};

    char buf[256];
    int y = (int)inner.y;
    int lh = 18;

    switch (app->active_panel_tab) {

    /* ── File ── */
    case 0: {
        snprintf(buf, sizeof(buf), "File: %s", cs->filename);
        GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;

        snprintf(buf, sizeof(buf), "Dims: %d x %d x %d x %d", cs->nx, cs->ny, cs->nz, cs->nt);
        GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;

        snprintf(buf, sizeof(buf), "Voxel: %.2f x %.2f x %.2f mm", cs->dx, cs->dy, cs->dz);
        GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;

        if (cs->nt > 1) {
            int available_t = cs->loaded_t_count > 0 ? cs->loaded_t_count : cs->nt;
            snprintf(buf, sizeof(buf), "TR: %.3f s   Time: %d / %d", cs->tr, cs->ct + 1, cs->nt);
            GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;
            if (available_t < cs->nt) {
                snprintf(buf, sizeof(buf), "Loaded: %d / %d timepoints", available_t, cs->nt);
                GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;
            }
        }

        if (cs->progressive || cs->loading || cs->load_failed) {
            const char *status = cs->load_status[0] ? cs->load_status :
                                 (cs->loading ? "loading full 4D" : cs->load_failed ? "load failed" : "full 4D ready");
            snprintf(buf, sizeof(buf), "Status: %s", status);
            GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;
        }

        /* intensity range */
        snprintf(buf, sizeof(buf), "Range: %.2f .. %.2f", cs->auto_vmin, cs->auto_vmax);
        GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;

        /* datatype */
        if (cs->nim) {
            const char *dt = "?";
            switch (cs->nim->datatype) {
            case 2: dt = "uint8"; break;
            case 4: dt = "int16"; break;
            case 8: dt = "int32"; break;
            case 16: dt = "float32"; break;
            case 64: dt = "float64"; break;
            case 256: dt = "int8"; break;
            case 512: dt = "uint16"; break;
            case 768: dt = "uint32"; break;
            }
            snprintf(buf, sizeof(buf), "Type: %s", dt);
            GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;
        }

        /* Remove slot button */
        if (GuiButton((Rectangle){inner.x, y, 80, 20}, "Remove")) {
            app->pending_remove_slot = app->active_slot;
            app->dirty_slices = 1;
        }
        break;
    }

    /* ── Cursor ── */
    case 1: {
        int eff_cx = cs->cross_sync ? app->cx : cs->cx;
        int eff_cy = cs->cross_sync ? app->cy : cs->cy;
        int eff_cz = cs->cross_sync ? app->cz : cs->cz;

        snprintf(buf, sizeof(buf), "X: %d / %d", eff_cx + 1, cs->nx);
        GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;

        snprintf(buf, sizeof(buf), "Y: %d / %d", cs->ny - eff_cy, cs->ny);
        GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;

        snprintf(buf, sizeof(buf), "Z: %d / %d", eff_cz + 1, cs->nz);
        GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 2;

        snprintf(buf, sizeof(buf), "Focus: %s",
                 app->focus == 0 ? "Axial" : app->focus == 1 ? "Sagittal" : "Coronal");
        GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 4;

        /* Cross Sync checkbox */
        bool cross_on = cs->cross_sync != 0;
        GuiCheckBox((Rectangle){inner.x, y, 16, 16}, "Cross Sync", &cross_on);
        if (cross_on != (cs->cross_sync != 0)) {
            cs->cross_sync = cross_on ? 1 : 0;
            if (cs->cross_sync) {
                cs->cx = app->cx; cs->cy = app->cy; cs->cz = app->cz;
            } else {
                app->cx = cs->cx; app->cy = cs->cy; app->cz = cs->cz;
            }
            app->dirty_slices = 1;
        }
        y += 22;

        /* Voxel value at crosshair */
        int available_t = cs->loaded_t_count > 0 ? cs->loaded_t_count : (cs->nt > 0 ? cs->nt : 1);
        if (cs->ct >= available_t) cs->ct = 0;
        size_t idx = (size_t)cs->ct * cs->nx * cs->ny * cs->nz
                     + (size_t)eff_cx
                     + (size_t)eff_cy * cs->nx
                     + (size_t)eff_cz * cs->nx * cs->ny;
        if (idx < (size_t)cs->nx * cs->ny * cs->nz * (size_t)available_t) {
            snprintf(buf, sizeof(buf), "Value: %.4f", cs->vol[idx]);
            GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf); y += lh + 4;
        }

        /* overlay / segmentation values at crosshair */
        for (int oi = 0; oi < cs->num_ovls; oi++) {
            Attachment *ovl = &cs->ovls[oi];
            if (!ovl->enabled || !ovl->vol) continue;
            int oz = eff_cz * ovl->nz / cs->nz;
            int oy = eff_cy * ovl->ny / cs->ny;
            int ox = eff_cx * ovl->nx / cs->nx;
            if (oz >= 0 && oz < ovl->nz && oy >= 0 && oy < ovl->ny && ox >= 0 && ox < ovl->nx) {
                float v = ovl->vol[(size_t)oz * ovl->nx * ovl->ny + (size_t)oy * ovl->nx + ox];
                snprintf(buf, sizeof(buf), "Ovl%d: %.4f", oi+1, (double)v);
                DrawText(buf, (int)inner.x, y, 10, (Color){140,170,220,255}); y += 13;
            }
        }
        for (int si = 0; si < cs->num_segs; si++) {
            Attachment *seg = &cs->segs[si];
            if (!seg->enabled || !seg->vol) continue;
            int sz = eff_cz * seg->nz / cs->nz;
            int sy = eff_cy * seg->ny / cs->ny;
            int sx = eff_cx * seg->nx / cs->nx;
            if (sz >= 0 && sz < seg->nz && sy >= 0 && sy < seg->ny && sx >= 0 && sx < seg->nx) {
                float v = seg->vol[(size_t)sz * seg->nx * seg->ny + (size_t)sy * seg->nx + sx];
                snprintf(buf, sizeof(buf), "Seg%d: %d", si+1, (int)(v + 0.5f));
                DrawText(buf, (int)inner.x, y, 10, (Color){160,210,140,255}); y += 13;
            }
        }
        break;
    }

    /* ── Contrast ── */
    case 2: {
        /* Level slider */
        GuiLabel((Rectangle){inner.x, y, 50, lh}, "Level:");
        float level = (float)((cs->vmin + cs->vmax) / 2.0);
        float minl = (float)cs->auto_vmin, maxl = (float)cs->auto_vmax;
        float old_level = level;
        GuiSliderBar((Rectangle){inner.x + 52, y, inner.width - 52, lh},
                     NULL, NULL, &level, minl, maxl);
        if (level != old_level) {
            double half = (cs->vmax - cs->vmin) / 2.0;
            cs->vmin = level - half;
            cs->vmax = level + half;
            app->dirty_contrast = 1;
        }
        y += lh + 4;

        /* Width slider */
        GuiLabel((Rectangle){inner.x, y, 50, lh}, "Width:");
        float width_val = (float)(cs->vmax - cs->vmin);
        float old_width = width_val;
        float maxw = (float)(cs->auto_vmax - cs->auto_vmin) * 3.0f;
        if (maxw < 0.01f) maxw = 0.01f;
        GuiSliderBar((Rectangle){inner.x + 52, y, inner.width - 52, lh},
                     NULL, NULL, &width_val, 0.001f * maxw, maxw);
        if (width_val != old_width) {
            double mid = (cs->vmin + cs->vmax) / 2.0;
            cs->vmin = mid - width_val / 2.0;
            cs->vmax = mid + width_val / 2.0;
            app->dirty_contrast = 1;
        }
        y += lh + 8;

        /* Reset button */
        if (GuiButton((Rectangle){inner.x, y, 80, 20}, "Reset")) {
            cs->vmin = cs->auto_vmin;
            cs->vmax = cs->auto_vmax;
            app->dirty_contrast = 1;
        }
        y += 26;

        /* Colormap dropdown — last so it draws over nothing */
        y += 4;
        GuiLabel((Rectangle){inner.x, y, 70, lh}, "Colormap:");
        static bool cmap_edit = false;
        if (GuiDropdownBox((Rectangle){inner.x + 75, y, 100, lh},
                           cmap_names, &cs->cmap, cmap_edit)) {
            cmap_edit = !cmap_edit;
            app->dirty_contrast = 1;
        }
        break;
    }

    /* ── View ── */
    case 3: {
        bool zoom_on = cs->zoom_sync != 0;
        GuiCheckBox((Rectangle){inner.x, y, 16, 16}, "Zoom Sync", &zoom_on);
        if (zoom_on != (cs->zoom_sync != 0)) {
            cs->zoom_sync = zoom_on ? 1 : 0;
            if (cs->zoom_sync)
                cs->zoom = app->zoom;           /* follow global */
            else
                app->zoom = cs->zoom;           /* preserve for re-enable */
        }
        y += 24;

        double disp_zoom = cs->zoom_sync ? app->zoom : cs->zoom;
        snprintf(buf, sizeof(buf), "Zoom: %.2fx", disp_zoom);
        GuiLabel((Rectangle){inner.x, y, inner.width, lh}, buf);
        y += lh + 8;

        if (GuiButton((Rectangle){inner.x, y, 80, 20}, "Screenshot")) {
            TakeScreenshot(
                TextFormat("%s/voxelbase_%04d.png",
                           app->out_dir[0] ? app->out_dir : ".", 0));
        }
        break;
    }

    /* ── Layers ── */
    case 4: {
        int total = cs->num_segs + cs->num_ovls;

        /* header bar */
        DrawRectangleRec((Rectangle){inner.x, y, inner.width, 20}, (Color){42,42,48,255});
        DrawText("Layers", (int)inner.x + 6, y + 3, 10, (Color){160,160,170,255});

        /* +Seg / +Ovl buttons — click again to cancel */
        if (cs->num_segs < MAX_SEGS_PER_SLOT) {
            if (GuiButton((Rectangle){inner.x + inner.width - 86, y + 1, 36, 18},
                          app->pending_attach == 1 ? "xSeg" : "+Seg"))
                app->pending_attach = (app->pending_attach == 1) ? 0 : 1;
        }
        if (cs->num_ovls < MAX_OVLS_PER_SLOT) {
            if (GuiButton((Rectangle){inner.x + inner.width - 44, y + 1, 36, 18},
                          app->pending_attach == 2 ? "xOvl" : "+Ovl"))
                app->pending_attach = (app->pending_attach == 2) ? 0 : 2;
        }
        if (app->pending_attach) {
            DrawText(app->pending_attach == 1 ? "Drop seg file..." : "Drop ovl file...",
                     (int)inner.x + 52, y + 3, 10, (Color){255,200,60,255});
        }

        DrawRectangle((int)inner.x, y + 19, (int)inner.width, 1, (Color){60,60,65,255});
        y += 24;

        if (total == 0) {
            DrawText("No overlays or segmentations",
                     (int)inner.x + 4, y + 8, 10, (Color){100,100,100,255});
            break;
        }

        int row_h = 44;
        int visible_w = (int)inner.width - 8;

        /* ── draw each layer row ── */
        for (int pass = 0; pass < 2; pass++) {
            int count = (pass == 0) ? cs->num_ovls : cs->num_segs;
            for (int li = 0; li < count; li++) {
                Attachment *att = (pass == 0) ? &cs->ovls[li] : &cs->segs[li];
                int is_seg = (pass == 1);
                int this_row_h = is_seg ? 44 : 56;  /* seg: 1 slider, ovl: 2 sliders */
                int ry = y;

                /* row background */
                Color row_bg = is_seg ? (Color){32,38,32,255} : (Color){32,32,38,255};
                DrawRectangleRec((Rectangle){inner.x + 2, ry, visible_w, this_row_h - 2}, row_bg);
                DrawRectangleLinesEx((Rectangle){inner.x + 2, ry, visible_w, this_row_h - 2}, 1,
                                     (Color){50,50,56,255});

                /* ── eye icon ── */
                int ex = (int)inner.x + 10, ey = ry + 14;
                Color eye_c = att->enabled ? (Color){200,210,220,255} : (Color){70,70,75,255};
                /* draw eye shape: outer circle + pupil */
                DrawCircleLines(ex + 7, ey + 1, 6, eye_c);        /* outer */
                if (att->enabled) {
                    DrawCircle(ex + 7, ey + 1, 3, eye_c);          /* pupil */
                } else {
                    /* X across eye when hidden */
                    DrawLine(ex + 2, ey - 4, ex + 12, ey + 6, eye_c);
                }
                /* click detection for eye */
                Vector2 mp = GetMousePosition();
                if (CheckCollisionPointRec(mp, (Rectangle){ex, ey - 5, 16, 16}) &&
                    IsMouseButtonPressed(MOUSE_LEFT_BUTTON)) {
                    att->enabled = !att->enabled;
                    app->dirty_contrast = 1;
                }

                /* ── color swatch ── */
                int sx = ex + 20, sy = ry + 12;
                if (is_seg) {
                    /* palette color by index */
                    Color seg_colors[] = {
                        {255,0,0,255},{0,255,0,255},{0,0,255,255},
                        {255,255,0,255},{0,255,255,255},{255,0,255,255},
                        {128,0,0,255},{0,128,0,255},{0,0,128,255},
                        {255,128,0,255},{128,255,0,255},{0,255,128,255},
                    };
                    int ci = li % 12;
                    Color sc = seg_colors[ci];
                    DrawRectangle(sx, sy, 16, 16, sc);
                    DrawRectangleLines(sx, sy, 16, 16, (Color){80,80,80,255});
                } else {
                    /* jet gradient swatch for overlay */
                    for (int gx = 0; gx < 16; gx++) {
                        float t = (float)gx / 15.0f;
                        uint8_t jr, jg, jb;
                        /* inline jet: blue→cyan→green→yellow→red */
                        if (t < 0.125f)      { jr=0; jg=0; jb=(uint8_t)((t+0.125f)/0.25f*255); }
                        else if (t < 0.375f) { jr=0; jg=(uint8_t)((t-0.125f)/0.25f*255); jb=255; }
                        else if (t < 0.625f) { jr=(uint8_t)((t-0.375f)/0.25f*255); jg=255; jb=(uint8_t)((0.625f-t)/0.25f*255); }
                        else if (t < 0.875f) { jr=255; jg=(uint8_t)((0.875f-t)/0.25f*255); jb=0; }
                        else                 { jr=(uint8_t)((1.125f-t)/0.25f*255); jg=0; jb=0; }
                        Color gc = {jr, jg, jb, 255};
                        DrawRectangle(sx + gx, sy, 2, 16, gc);
                    }
                    DrawRectangleLines(sx, sy, 16, 16, (Color){80,80,80,255});
                }

                /* ── layer name + type badge ── */
                int nx = sx + 22;
                /* compute slider position first so we can size the name */
                int sl_x = nx + 36 + 12;  /* badge(~32px) + gap */
                int name_w = sl_x - nx - 6;
                char name_buf[128];
                const char *fname = att->filename;
                int max_chars = name_w / 7;
                if (max_chars < 4) max_chars = 4;
                if ((int)strlen(fname) > max_chars) {
                    snprintf(name_buf, sizeof(name_buf), "%.*s...", max_chars - 3, fname);
                    fname = name_buf;
                }
                DrawText(fname, nx, ry + 3, 10, (Color){210,210,215,255});

                /* type badge */
                const char *badge = is_seg ? "SEG" : "OVL";
                Color badge_c = is_seg ? (Color){80,160,80,255} : (Color){100,100,180,255};
                int bw = MeasureText(badge, 8) + 6;
                DrawRectangle(nx, ry + 22, bw, 13, badge_c);
                DrawText(badge, nx + 3, ry + 22, 8, (Color){20,20,20,255});

                /* ── opacity slider ── */
                sl_x = nx + bw + 12;
                int sl_w = (int)(inner.x + inner.width) - sl_x - 10;

                /* right-click on row to open context menu */
                if (IsMouseButtonPressed(MOUSE_RIGHT_BUTTON) &&
                    CheckCollisionPointRec(mp, (Rectangle){inner.x + 2, ry, visible_w, this_row_h - 2})) {
                    app->ctx_visible = 1;
                    app->ctx_x = (int)mp.x; app->ctx_y = (int)mp.y;
                    app->ctx_is_seg = is_seg;
                    app->ctx_idx = li;
                }

                if (sl_w > 60) {
                    char pct[8];
                    snprintf(pct, sizeof(pct), "%.1f%%", (double)att->opacity * 100.0);
                    DrawText(pct, sl_x, ry + 5, 9, (Color){160,160,160,255});

                    float op = att->opacity;
                    float old_op = op;
                    GuiSliderBar((Rectangle){sl_x + 44, ry + 7, sl_w - 54, 10},
                                 NULL, NULL, &op, 0.0f, 1.0f);
                    if (op != old_op) {
                        att->opacity = op;
                        app->dirty_contrast = 1;
                    }
                }
                /* ── threshold (overlay) or label toggles (seg) ── */
                if (!is_seg && sl_w > 60) {
                    float thresh_max = app->ovl_abs_max;
                    if (thresh_max < 1.0f) thresh_max = 1.0f;
                    char tbuf[8];
                    snprintf(tbuf, sizeof(tbuf), "T%.0f", (double)att->threshold);
                    DrawText(tbuf, sl_x, ry + 21, 9, (Color){140,140,140,255});
                    float thr = att->threshold;
                    float old_thr = thr;
                    GuiSliderBar((Rectangle){sl_x + 44, ry + 23, sl_w - 54, 10},
                                 NULL, NULL, &thr, 0.0f, thresh_max);
                    if (thr != old_thr) {
                        att->threshold = thr;
                        app->dirty_contrast = 1;
                    }
                } else if (is_seg && att->label_count > 0) {
                    /* label toggles: small colored squares */
                    Color label_colors[] = {
                        {255,0,0,255},{0,255,0,255},{0,0,255,255},
                        {255,255,0,255},{0,255,255,255},{255,0,255,255},
                        {128,0,0,255},{0,128,0,255},{0,0,128,255},
                        {255,128,0,255},{128,255,0,255},{0,255,128,255},
                    };
                    int lx = sl_x, ly = ry + 23;
                    for (int li = 0; li < att->label_count && li < 12; li++) {
                        int lbl = att->labels[li];
                        int on = (att->label_mask & (1u << lbl)) != 0;
                        Color lc = label_colors[(lbl-1) % 12];
                        if (!on) { lc.r /= 4; lc.g /= 4; lc.b /= 4; }
                        DrawRectangle(lx, ly, 14, 14, lc);
                        DrawRectangleLines(lx, ly, 14, 14, on ? (Color){200,200,200,120} : (Color){60,60,60,255});
                        /* click to toggle */
                        Vector2 mp2 = GetMousePosition();
                        if (CheckCollisionPointRec(mp2, (Rectangle){lx, ly, 14, 14}) &&
                            IsMouseButtonPressed(MOUSE_LEFT_BUTTON)) {
                            att->label_mask ^= (1u << lbl);
                            app->dirty_contrast = 1;
                        }
                        lx += 18;
                    }
                }

                y += this_row_h;
            }
        }

        /* ── right-click context menu ── */
        if (app->ctx_visible) {
            int mx = app->ctx_x, my = app->ctx_y;
            int mw = 80, mh = 22;
            Rectangle menu_rect = {mx, my, mw, mh};
            DrawRectangleRec(menu_rect, (Color){50,50,55,255});
            DrawRectangleLinesEx(menu_rect, 1, (Color){80,80,85,255});
            if (GuiButton((Rectangle){mx + 4, my + 2, mw - 8, 18}, "Delete")) {
                /* delete the attachment */
                ImageSlot *slot = &app->slots[app->active_slot];
                if (app->ctx_is_seg) {
                    if (app->ctx_idx < slot->num_segs) {
                        nifti_image_free(slot->segs[app->ctx_idx].nim);
                        free(slot->segs[app->ctx_idx].vol);
                        for (int j = app->ctx_idx; j < slot->num_segs - 1; j++)
                            slot->segs[j] = slot->segs[j + 1];
                        memset(&slot->segs[slot->num_segs - 1], 0, sizeof(Attachment));
                        slot->num_segs--;
                        app->dirty_contrast = 1;
                    }
                } else {
                    if (app->ctx_idx < slot->num_ovls) {
                        nifti_image_free(slot->ovls[app->ctx_idx].nim);
                        free(slot->ovls[app->ctx_idx].vol);
                        for (int j = app->ctx_idx; j < slot->num_ovls - 1; j++)
                            slot->ovls[j] = slot->ovls[j + 1];
                        memset(&slot->ovls[slot->num_ovls - 1], 0, sizeof(Attachment));
                        slot->num_ovls--;
                        app->dirty_contrast = 1;
                    }
                }
                app->ctx_visible = 0;
            }
            /* click outside closes menu */
            Vector2 mpm = GetMousePosition();
            if (IsMouseButtonPressed(MOUSE_LEFT_BUTTON) &&
                !CheckCollisionPointRec(mpm, menu_rect))
                app->ctx_visible = 0;
        }

        break;
    }

    /* ── REPL ── */
    case 5: {
        Rectangle repl_rect = {inner.x, (float)y, inner.width, inner.y + inner.height - y};
        draw_repl_panel(app, repl_rect);
        break;
    }

    } /* switch */

    /* ── Timeseries chart at bottom of Cursor tab ── */
    if (app->active_panel_tab == 1 && cs->nt > 1 && cs->loaded_t_count >= cs->nt && cs->ts_valid && cs->ts_data) {
        int margin = 6, title_h = 14;
        int cw = (int)inner.width - 8, ch = 90;
        int chart_bottom = (int)(inner.y + inner.height);
        int chart_top = chart_bottom - ch - 4;
        /* only draw if chart is below text elements */
        if (cw >= 50 && ch >= 30 && chart_top >= y + 4) {
            Rectangle chart = {inner.x + 4, chart_top, cw, ch};

            DrawRectangleRec(chart, (Color){22,22,26,255});
            DrawRectangleLinesEx(chart, 1, (Color){60,60,65,255});

            int px0 = (int)chart.x + margin, py0 = (int)chart.y + margin + title_h;
            int pw = cw - 2 * margin, ph = ch - 2 * margin - title_h;

            if (pw >= 20 && ph >= 10) {
                float tmin = cs->ts_data[0], tmax = cs->ts_data[0];
                for (int t = 1; t < cs->nt; t++) {
                    if (cs->ts_data[t] < tmin) tmin = cs->ts_data[t];
                    if (cs->ts_data[t] > tmax) tmax = cs->ts_data[t];
                }
                float vrange = tmax - tmin;
                if (vrange < 0.0001f) vrange = 1.0f;
                float nt_f = (float)(cs->nt - 1);

                #define VAL2Y(v) (py0 + ph - 1 - (int)(((v) - tmin) / vrange * (float)(ph - 1)))
                #define TIME2X(t) (px0 + (int)((float)(t) / nt_f * (float)(pw - 1)))

                Color line_c = {0, 245, 170, 255};
                for (int i = 0; i < cs->nt - 1; i++) {
                    int x0 = TIME2X(i), y0 = VAL2Y(cs->ts_data[i]);
                    int x1 = TIME2X(i+1), y1 = VAL2Y(cs->ts_data[i+1]);
                    int dx = abs(x1 - x0), sx = x0 < x1 ? 1 : -1;
                    int dy = -abs(y1 - y0), sy = y0 < y1 ? 1 : -1;
                    int err = dx + dy, e2;
                    while (1) {
                        if (x0 >= px0 && x0 < px0 + pw && y0 >= py0 && y0 < py0 + ph)
                            DrawPixel(x0, y0, line_c);
                        if (x0 == x1 && y0 == y1) break;
                        e2 = 2 * err;
                        if (e2 >= dy) { err += dy; x0 += sx; }
                        if (e2 <= dx) { err += dx; y0 += sy; }
                    }
                }

                int ctx = TIME2X(cs->ct);
                if (ctx >= px0 && ctx < px0 + pw) {
                    Color mk_c = {255, 70, 50, 255};
                    for (int row = py0; row < py0 + ph; row++)
                        DrawPixel(ctx, row, mk_c);
                }

                char label_buf[32];
                snprintf(label_buf, sizeof(label_buf), "%.0f", tmax);
                DrawText(label_buf, (int)chart.x + 2, py0, 10, (Color){140,140,140,255});
                snprintf(label_buf, sizeof(label_buf), "%.0f", tmin);
                DrawText(label_buf, (int)chart.x + 2, py0 + ph - 12, 10, (Color){140,140,140,255});

                snprintf(label_buf, sizeof(label_buf), "(%d,%d,%d) t=%d/%d",
                         cs->ts_x, cs->ny - cs->ts_y, cs->ts_z, cs->ct + 1, cs->nt);
                int tw2 = MeasureText(label_buf, 10);
                DrawText(label_buf, (int)chart.x + (cw - tw2) / 2, py0 + ph, 10, (Color){160,160,160,255});

                #undef VAL2Y
                #undef TIME2X
            }
        }
    }
}
