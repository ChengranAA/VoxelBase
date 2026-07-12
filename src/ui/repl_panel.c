#include <stdio.h>
#include <string.h>

#include "raygui.h"
#include "ui/repl_panel.h"
#include "plugins/vbl/vbl_bridge.h"

/* ── VBL keywords for highlighting and completion ────────────── */
static const char *vbl_keywords[] = {
    "def", "print", "show", "slot", "save", "load", "exit", "help",
    "+", "-", "*", "/", "bc+", "bc-", "bc*", "bc/",
    "mean", "tmean", "stdev", "min", "max", "sum", "tstd",
    "add", "sub", "mul", "div",
    "smooth", "crop", "pad", "threshold", "mask", "mask-int",
    "correlate", "seed", "noise", "vol3d", "vol4d",
    "bandpass", "detrend", "drift",
    "slice", "tslice", "ts-range", "copy", "voxel",
    "eq", "gt", "lt", "and", "or",
    "affine", "translate", "rotate", "scale", "apply",
    "plot-line", "plot-hist", "add-line", "clear",
    "load-script", "repl-reset",
    "if", "vars",
    "vol3d", "vol4d", "timeseries", "corrmap", "mask", "scalar", "affine",
    NULL
};

static int is_vbl_keyword(const char *word, int len) {
    for (int i = 0; vbl_keywords[i]; i++) {
        if ((int)strlen(vbl_keywords[i]) == len &&
            strncmp(vbl_keywords[i], word, (size_t)len) == 0)
            return 1;
    }
    return 0;
}

/* ── syntax-highlighted REPL input rendering (with wrapping) ── */
/* returns number of visual lines drawn */
static int draw_repl_input_hl(const char *text, int cursor, const char *hint,
                               int x, int y, int max_width,
                               int font_size, int line_height) {
    int len = (int)strlen(text);
    int px = x;
    int py = y;
    int vlines = 1;
    Color c;

    for (int i = 0; i <= len; i++) {
        char ch = (i < len) ? text[i] : '_';
        int is_cursor = (i == cursor);
        int ch_w;

        if (ch == '_' && i >= len) {
            ch_w = 8;
        } else {
            char tmp[2] = {ch, 0};
            ch_w = MeasureText(tmp, font_size) + 2;
        }

        /* wrap before drawing if this char would overflow */
        if (px + ch_w > x + max_width && px > x) {
            px = x;
            py += line_height;
            vlines++;
        }

        if (is_cursor) {
            /* draw cursor block */
            DrawRectangle(px, py, 8, font_size + 2, (Color){100, 220, 100, 180});
            if (i >= len) {
                /* cursor at end — draw hint as ghost text after cursor */
                if (hint && hint[0]) {
                    int hint_x = px + 10;
                    int hint_w = MeasureText(hint, font_size);
                    if (hint_x + hint_w > x + max_width) {
                        hint_x = x;
                        py += line_height;
                        vlines++;
                    }
                    DrawText(hint, hint_x, py, font_size, (Color){90, 90, 100, 180});
                }
                break;
            }
            ch = text[i];
        }

        /* determine color by context */
        if (ch == '(' || ch == ')') {
            c = (Color){140, 140, 155, 255};
        } else if (ch == '"') {
            c = (Color){255, 180, 80, 255};
        } else if ((ch >= '0' && ch <= '9') || ch == '-' || ch == '.') {
            int j = i;
            while (j > 0 && text[j-1] != ' ' && text[j-1] != '(' && text[j-1] != ')') j--;
            int is_num = 0;
            for (int k = j; k < len && text[k] != ' ' && text[k] != '(' && text[k] != ')'; k++) {
                if ((text[k] >= '0' && text[k] <= '9') || text[k] == '.' ||
                    (text[k] == '-' && k == j)) is_num = 1;
                else { is_num = 0; break; }
            }
            c = is_num ? (Color){255, 220, 100, 255} : (Color){200, 200, 200, 255};
        } else if (ch == ';') {
            c = (Color){100, 160, 100, 255};
        } else if (ch == ' ' || ch == '\t') {
            c = (Color){200, 200, 200, 255};
        } else {
            int wstart = i;
            while (wstart > 0 && text[wstart-1] != ' ' && text[wstart-1] != '(' &&
                   text[wstart-1] != ')' && text[wstart-1] != '"') wstart--;
            int wlen = 0;
            while (wstart + wlen < len && text[wstart + wlen] != ' ' &&
                   text[wstart + wlen] != '(' && text[wstart + wlen] != ')' &&
                   text[wstart + wlen] != '"') wlen++;
            c = is_vbl_keyword(text + wstart, wlen)
                ? (Color){100, 220, 180, 255}
                : (Color){200, 200, 200, 255};
        }

        char buf[2] = {ch, 0};
        DrawText(buf, px, py, font_size, c);
        px += MeasureText(buf, font_size) + 2;
    }
    return vlines;
}

/* ── tab completion ─────────────────────────────────────────── */
/* Compute ghost hint for the word at cursor. Tab accepts it. */
static void repl_update_hint(App *app) {
    app->repl_hint[0] = '\0';
    int len = (int)strlen(app->repl_input);
    if (len == 0) return;

    /* find word start before cursor */
    int wstart = app->repl_cursor;
    while (wstart > 0 && app->repl_input[wstart - 1] != ' ' &&
           app->repl_input[wstart - 1] != '(' && app->repl_input[wstart - 1] != ')')
        wstart--;
    int wlen = app->repl_cursor - wstart;
    if (wlen == 0) return;

    /* find first match that extends the current word */
    for (int i = 0; vbl_keywords[i]; i++) {
        if (strncmp(vbl_keywords[i], app->repl_input + wstart, (size_t)wlen) == 0 &&
            (int)strlen(vbl_keywords[i]) > wlen) {
            /* store the remainder as hint */
            snprintf(app->repl_hint, sizeof(app->repl_hint),
                     "%s", vbl_keywords[i] + wlen);
            return;
        }
    }
}

/* Accept the ghost hint (Tab key) */
static void repl_accept_hint(App *app) {
    if (app->repl_hint[0] == '\0') return;
    int len = (int)strlen(app->repl_input);
    int hlen = (int)strlen(app->repl_hint);
    if (len + hlen >= 250) return;
    memmove(app->repl_input + app->repl_cursor + hlen,
            app->repl_input + app->repl_cursor,
            len - app->repl_cursor + 1);
    memcpy(app->repl_input + app->repl_cursor, app->repl_hint, (size_t)hlen);
    app->repl_cursor += hlen;
    app->repl_hint[0] = '\0';
}

/* ── syntax-highlighted output line ─────────────────────────── */
static void draw_output_hl(const char *text, int x, int y, int font_size) {
    int len = (int)strlen(text);
    int px = x;
    for (int i = 0; i < len; i++) {
        char ch = text[i];
        Color c = (Color){180, 180, 190, 255};
        if (ch == '(' || ch == ')') {
            c = (Color){140, 140, 155, 255};
        } else if (ch == '"') {
            c = (Color){255, 180, 80, 255};
        } else if ((ch >= '0' && ch <= '9') || ch == '-' || ch == '.') {
            int j = i;
            while (j > 0 && text[j-1] != ' ' && text[j-1] != '(' && text[j-1] != ')') j--;
            int is_num = 1;
            for (int k = j; k < len && text[k] != ' ' && text[k] != '(' && text[k] != ')'; k++) {
                if (!((text[k] >= '0' && text[k] <= '9') || text[k] == '.' ||
                      (text[k] == '-' && k == j))) { is_num = 0; break; }
            }
            if (is_num) c = (Color){255, 220, 100, 255};
        } else if (ch == ';') {
            c = (Color){100, 160, 100, 255};
        } else {
            int wstart = i;
            while (wstart > 0 && text[wstart-1] != ' ' && text[wstart-1] != '(' &&
                   text[wstart-1] != ')' && text[wstart-1] != '"') wstart--;
            int wlen = 0;
            while (wstart + wlen < len && text[wstart + wlen] != ' ' &&
                   text[wstart + wlen] != '(' && text[wstart + wlen] != ')' &&
                   text[wstart + wlen] != '"') wlen++;
            if (is_vbl_keyword(text + wstart, wlen))
                c = (Color){100, 220, 180, 255};
        }
        char buf[2] = {ch, 0};
        DrawText(buf, px, y, font_size, c);
        px += MeasureText(buf, font_size) + 2;
    }
}

static int count_input_lines(const char *text, int cursor, const char *hint,
                             int max_width, int font_size) {
    int len = (int)strlen(text);
    int px = 0;
    int lines = 1;
    for (int i = 0; i <= len; i++) {
        char ch = (i < len) ? text[i] : '_';
        int is_cursor = (i == cursor);
        int ch_w;

        if (ch == '_' && i >= len) {
            ch_w = 8;
        } else {
            char tmp[2] = {ch, 0};
            ch_w = MeasureText(tmp, font_size) + 2;
        }

        if (px + ch_w > max_width && px > 0) { px = 0; lines++; }

        if (is_cursor && i >= len) {
            if (hint && hint[0]) {
                int hint_x = px + 10 + 8;
                int hint_w = MeasureText(hint, font_size);
                if (hint_x + hint_w > max_width) lines++;
            }
            break;
        }
        px += ch_w;
    }
    return lines;
}



/* ── REPL panel (shared between zero-slot and normal mode) ──── */
void draw_repl_panel(App *app, Rectangle bounds) {
    const int input_font = 14;
    const int output_font = 14;
    const int output_lh  = 22;  /* line height for output */
    const int inp_pad = 8;

    Rectangle inner = {bounds.x + 6, bounds.y + 6,
                       bounds.width - 12, bounds.height - 12};

    /* header: show "BareMRI REPL" when no slots */
    if (app->num_slots == 0) {
        DrawText("VoxelBase REPL  (drop .nii to load)", (int)inner.x, (int)inner.y, 14,
                 (Color){100, 220, 180, 255});
        inner.y += 20;
        inner.height -= 20;
    }

    int out_w = (int)inner.width - 8;
    int max_text_w = out_w - 4;
    /* fixed char width at this font size (~8px avg for raylib default) */
    int char_w = 9;
    int max_chars = max_text_w / char_w;
    if (max_chars < 20) max_chars = 20;

    /* ── dynamic input bar height from wrapped lines ────────── */
    int inp_text_w = max_text_w - 30;
    if (inp_text_w < 80) inp_text_w = 80;
    int inp_lines = count_input_lines(app->repl_input, app->repl_cursor,
                                      app->repl_hint, inp_text_w, input_font);
    if (inp_lines < 1) inp_lines = 1;
    int bar_h = inp_lines * output_lh + inp_pad;
    if (bar_h < 28) bar_h = 28;

    int out_area_h = (int)inner.height - bar_h - 8;
    if (out_area_h < 40) out_area_h = 40;

    /* output area */
    DrawRectangleRec((Rectangle){inner.x, inner.y, inner.width, out_area_h},
                     (Color){18, 18, 22, 255});
    DrawRectangleLines((int)inner.x, (int)inner.y, (int)inner.width, out_area_h,
                        (Color){50, 50, 55, 255});

    Vector2 mp = GetMousePosition();

    if (app->repl_mode == 0) {
        /* ── text mode with wrapping ────────────────────────── */
        int wrapped_lines[1024], wrapped_offs[1024];
        int wrapped_count = 0;
        for (int li = 0; li < app->repl_out_count && wrapped_count < 1023; li++) {
            const char *line = app->repl_output[li];
            int line_len = (int)strlen(line);
            int offset = 0;
            do {
                wrapped_lines[wrapped_count] = li;
                wrapped_offs[wrapped_count] = offset;
                wrapped_count++;
                int fit = line_len - offset;
                if (fit > max_chars) fit = max_chars;
                offset += fit;
            } while (offset < line_len);
        }

        /* mouse wheel scroll */
        int max_vis = out_area_h / output_lh;
        int max_scroll = wrapped_count - max_vis;
        if (max_scroll < 0) max_scroll = 0;
        if (CheckCollisionPointRec(mp, (Rectangle){inner.x, inner.y, inner.width, (float)out_area_h})) {
            static float wheel_acc = 0;
            wheel_acc += GetMouseWheelMove();
            int steps = (int)wheel_acc;
            if (steps != 0) {
                wheel_acc -= (float)steps;
                app->repl_scroll += steps;
                if (app->repl_scroll < 0) app->repl_scroll = 0;
                if (app->repl_scroll > max_scroll) app->repl_scroll = max_scroll;
            }
        }
        /* auto-scroll to bottom when new output appears */
        static int last_out_count = 0;
        if (app->repl_out_count != last_out_count) {
            app->repl_scroll = 0;
            last_out_count = app->repl_out_count;
        }

        int start = wrapped_count - max_vis - app->repl_scroll;
        if (start < 0) start = 0;
        int oy = (int)inner.y + 4;
        for (int wi = start; wi < wrapped_count && oy < (int)inner.y + out_area_h - output_lh; wi++) {
            const char *line = app->repl_output[wrapped_lines[wi]] + wrapped_offs[wi];
            int len = (int)strlen(line);
            int fit = len;
            if (fit > max_chars) fit = max_chars;
            char tmp[128];
            int n = fit < 127 ? fit : 127;
            memcpy(tmp, line, (size_t)n);
            tmp[n] = '\0';
            draw_output_hl(tmp, (int)inner.x + 4, oy, output_font);
            oy += output_lh;
        }

        /* scrollbar */
        if (max_scroll > 0) {
            int sb_x = (int)inner.x + out_w - 6;
            int sb_h = out_area_h * max_vis / wrapped_count;
            if (sb_h < 8) sb_h = 8;
            int sb_y = (int)inner.y + (out_area_h - sb_h) * app->repl_scroll / max_scroll;
            DrawRectangle(sb_x, sb_y, 4, sb_h, (Color){80, 80, 90, 200});
        }

        DrawText("Ctrl+T canvas", (int)inner.x + out_w - 80, (int)inner.y + out_area_h - 14, 10,
                 (Color){70, 70, 80, 255});
    } else {
        /* ── canvas mode ─────────────────────────────────────── */
        int cx = (int)inner.x + 4, cy = (int)inner.y + 4;
        int cw = out_w, ch = out_area_h - 16;
        int margin = 30;
        int px0 = cx + margin, py0 = cy + ch - margin;
        int pw = cw - margin - 8, ph = ch - margin - 4;

        /* axes */
        DrawLine(px0, cy + 4, px0, py0, (Color){100, 100, 110, 255});
        DrawLine(px0, py0, px0 + pw, py0, (Color){100, 100, 110, 255});

        /* axis labels */
        if (app->plot_xlabel[0])
            DrawText(app->plot_xlabel, px0 + pw/2 - 20, py0 + 8, 10, (Color){120, 120, 130, 255});
        if (app->plot_ylabel[0])
            DrawText(app->plot_ylabel, cx + 2, cy + 8, 10, (Color){120, 120, 130, 255});

        if (app->plot_hist_count > 0 && app->plot_hist_count <= 64) {
            /* histogram */
            int nb = app->plot_hist_count;
            int bar_w = pw / nb;
            if (bar_w < 2) bar_w = 2;
            int max_h = 0;
            for (int i = 0; i < nb; i++)
                if (app->plot_hist[i] > max_h) max_h = app->plot_hist[i];
            if (max_h < 1) max_h = 1;
            for (int i = 0; i < nb; i++) {
                int bh = (int)((float)app->plot_hist[i] / (float)max_h * (float)ph);
                if (bh < 1 && app->plot_hist[i] > 0) bh = 1;
                int bx = px0 + i * bar_w;
                DrawRectangle(bx, py0 - bh, bar_w - 1, bh, (Color){100, 180, 220, 220});
                if (nb <= 16 && bar_w > 20) {
                    char blbl[8];
                    float bv = app->plot_hist_min + (float)i / (float)(nb - 1) *
                               (app->plot_hist_max - app->plot_hist_min);
                    snprintf(blbl, sizeof(blbl), "%.1f", bv);
                    DrawText(blbl, bx, py0 + 2, 8, (Color){120, 120, 130, 255});
                }
            }
        } else if (app->plot_series_count > 0) {
            /* multi-series line/scatter with legend */
            float xmin, xmax, ymin, ymax;
            int has_data = 0;
            for (int s = 0; s < app->plot_series_count; s++) {
                for (int i = 0; i < app->plot_series[s].count; i++) {
                    float vx = app->plot_series[s].xs[i];
                    float vy = app->plot_series[s].ys[i];
                    if (!has_data) {
                        xmin = xmax = vx; ymin = ymax = vy; has_data = 1;
                    } else {
                        if (vx < xmin) xmin = vx; if (vx > xmax) xmax = vx;
                        if (vy < ymin) ymin = vy; if (vy > ymax) ymax = vy;
                    }
                }
            }
            if (!has_data) { xmin = 0; xmax = 1; ymin = 0; ymax = 1; }
            float xr = xmax - xmin; if (xr < 0.0001f) xr = 1.0f;
            float yr = ymax - ymin; if (yr < 0.0001f) yr = 1.0f;

            for (int s = 0; s < app->plot_series_count; s++) {
                Color lc = app->plot_series[s].color;
                for (int i = 0; i < app->plot_series[s].count - 1; i++) {
                    int sx0 = px0 + (int)((app->plot_series[s].xs[i] - xmin) / xr * (float)pw);
                    int sy0 = py0 - (int)((app->plot_series[s].ys[i] - ymin) / yr * (float)ph);
                    int sx1 = px0 + (int)((app->plot_series[s].xs[i+1] - xmin) / xr * (float)pw);
                    int sy1 = py0 - (int)((app->plot_series[s].ys[i+1] - ymin) / yr * (float)ph);
                    DrawLine(sx0, sy0, sx1, sy1, lc);
                }
                for (int i = 0; i < app->plot_series[s].count; i++) {
                    int sx = px0 + (int)((app->plot_series[s].xs[i] - xmin) / xr * (float)pw);
                    int sy = py0 - (int)((app->plot_series[s].ys[i] - ymin) / yr * (float)ph);
                    DrawCircle(sx, sy, 2, lc);
                }
            }
            /* legend — top-left of plot area */
            int lx = px0 + 4, ly = cy + 4;
            for (int s = 0; s < app->plot_series_count && ly < py0 - 10; s++) {
                DrawRectangle(lx, ly, 10, 10, app->plot_series[s].color);
                DrawText(app->plot_series[s].name, lx + 14, ly, 10, (Color){220,220,220,255});
                ly += 14;
            }
        } else {
            DrawText("No plot data. Try (plot-line xs ys) or (plot-hist data bins)",
                     cx + 8, cy + 8, 12, (Color){90, 90, 100, 255});
        }
        /* toggle hint */
        DrawText("Ctrl+T text", (int)inner.x + out_w - 70, (int)inner.y + out_area_h - 14, 10,
                 (Color){70, 70, 80, 255});
    }

    /* input bar at bottom */
    int inp_y = (int)inner.y + out_area_h + 4;
    DrawRectangleRec((Rectangle){inner.x, inp_y, inner.width, bar_h}, (Color){28, 28, 33, 255});
    DrawRectangleLines((int)inner.x, inp_y, (int)inner.width, bar_h, (Color){60, 120, 60, 255});
    DrawText(">", (int)inner.x + 4, inp_y + 5, input_font, (Color){100, 220, 100, 255});

    /* syntax-highlighted input with cursor + ghost hint */
    draw_repl_input_hl(app->repl_input, app->repl_cursor, app->repl_hint,
                       (int)inner.x + 22, inp_y + 4, inp_text_w,
                       input_font, output_lh);


    /* ── keyboard input ──────────────────────────────────────── */
    int len = (int)strlen(app->repl_input);

    /* cursor movement */
    if (IsKeyPressed(KEY_LEFT) && app->repl_cursor > 0) {
        app->repl_cursor--;
        repl_update_hint(app);
    }
    if (IsKeyPressed(KEY_RIGHT) && app->repl_cursor < len) {
        app->repl_cursor++;
        repl_update_hint(app);
    }
    if (IsKeyPressed(KEY_HOME)) { app->repl_cursor = 0; repl_update_hint(app); }
    if (IsKeyPressed(KEY_END))  { app->repl_cursor = len; repl_update_hint(app); }

    /* Ctrl+A: beginning of line  /  Ctrl+E: end of line */
    if (IsKeyPressed(KEY_A) && (IsKeyDown(KEY_LEFT_CONTROL) || IsKeyDown(KEY_RIGHT_CONTROL)))
        { app->repl_cursor = 0; repl_update_hint(app); }
    if (IsKeyPressed(KEY_E) && (IsKeyDown(KEY_LEFT_CONTROL) || IsKeyDown(KEY_RIGHT_CONTROL)))
        { app->repl_cursor = len; repl_update_hint(app); }

    /* Ctrl+T: toggle canvas/text mode */
    if (IsKeyPressed(KEY_T) && (IsKeyDown(KEY_LEFT_CONTROL) || IsKeyDown(KEY_RIGHT_CONTROL)))
        app->repl_mode = !app->repl_mode;

    /* clipboard paste (Cmd+V / Ctrl+V) */
    if (IsKeyPressed(KEY_V) && (IsKeyDown(KEY_LEFT_SUPER) || IsKeyDown(KEY_RIGHT_SUPER) ||
                                 IsKeyDown(KEY_LEFT_CONTROL) || IsKeyDown(KEY_RIGHT_CONTROL))) {
        const char *clip = GetClipboardText();
        if (clip) {
            int clen = (int)strlen(clip);
            /* trim trailing newline */
            while (clen > 0 && (clip[clen-1] == '\n' || clip[clen-1] == '\r')) clen--;
            if (len + clen < 250) {
                memmove(app->repl_input + app->repl_cursor + clen,
                        app->repl_input + app->repl_cursor,
                        len - app->repl_cursor + 1);
                memcpy(app->repl_input + app->repl_cursor, clip, (size_t)clen);
                app->repl_cursor += clen;
                repl_update_hint(app);
            }
        }
    }

    /* tab completion */
    if (IsKeyPressed(KEY_TAB)) {
        repl_accept_hint(app);
        repl_update_hint(app);
    }

    int old_len = len;
    int key = GetCharPressed();
    while (key > 0) {
        if (len < 250) {
            memmove(app->repl_input + app->repl_cursor + 1,
                    app->repl_input + app->repl_cursor, len - app->repl_cursor + 1);
            app->repl_input[app->repl_cursor] = (char)key;
            app->repl_cursor++;
        }
        key = GetCharPressed();
        len = (int)strlen(app->repl_input);
    }
    if (len != old_len) repl_update_hint(app);
    if (IsKeyPressed(KEY_BACKSPACE) && app->repl_cursor > 0) {
        memmove(app->repl_input + app->repl_cursor - 1,
                app->repl_input + app->repl_cursor, len - app->repl_cursor + 1);
        app->repl_cursor--;
        repl_update_hint(app);
    }
    if (IsKeyPressed(KEY_DELETE) && app->repl_cursor < len) {
        memmove(app->repl_input + app->repl_cursor,
                app->repl_input + app->repl_cursor + 1, len - app->repl_cursor);
        repl_update_hint(app);
    }

    /* Ctrl+W: delete word backward */
    if (IsKeyPressed(KEY_W) && (IsKeyDown(KEY_LEFT_CONTROL) || IsKeyDown(KEY_RIGHT_CONTROL))) {
        int wend = app->repl_cursor;
        while (wend > 0 && app->repl_input[wend - 1] == ' ') wend--;
        while (wend > 0 && app->repl_input[wend - 1] != ' ') wend--;
        int n = app->repl_cursor - wend;
        if (n > 0) {
            memmove(app->repl_input + wend, app->repl_input + app->repl_cursor,
                    len - app->repl_cursor + 1);
            app->repl_cursor = wend;
            repl_update_hint(app);
        }
    }

    /* Ctrl+U: delete to beginning of line */
    if (IsKeyPressed(KEY_U) && (IsKeyDown(KEY_LEFT_CONTROL) || IsKeyDown(KEY_RIGHT_CONTROL))) {
        if (app->repl_cursor > 0) {
            memmove(app->repl_input, app->repl_input + app->repl_cursor,
                    len - app->repl_cursor + 1);
            app->repl_cursor = 0;
            repl_update_hint(app);
        }
    }

    if (IsKeyPressed(KEY_ENTER) && strlen(app->repl_input) > 0) {
        /* exec command */
        if (app->repl_out_count < 200) {
            snprintf(app->repl_output[app->repl_out_count], 128, "> %s", app->repl_input);
            app->repl_out_count++;
        }

        /* VBL → delegate to bridge */
        if (app->repl_input[0] == '(' || app->repl_input[0] == ';' ||
            app->repl_input[0] == '"') {
            vbl_bridge_eval(app, app->repl_input);
        } else {
            if (app->repl_out_count < 200)
                snprintf(app->repl_output[app->repl_out_count++], 128,
                         "  Type (help) for VBL commands");
        }
        app->repl_input[0] = 0;
        app->repl_cursor = 0;
        app->repl_hint[0] = '\0';
    }
}
