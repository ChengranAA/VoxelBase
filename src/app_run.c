#include "app_run.h"

#include "app_state.h"
#include "extract/extract.h"
#include "input/hotkeys.h"
#include "load/loader.h"
#include "raylib.h"
#include "render/render.h"
#include "ui/panel.h"
#include "ui/sidebar.h"
#include "ui/viewport.h"

#include <stdio.h>
#include <ctype.h>
#include <string.h>

typedef struct {
    Rectangle axial;
    Rectangle sagittal;
    Rectangle coronal;
    Rectangle panel;
    Rectangle nav_axial;
    Rectangle nav_sagittal;
    Rectangle nav_coronal;
} FrameLayout;

static void update_window(App *app) {
    app->win_w = GetScreenWidth();
    app->win_h = GetScreenHeight();
    progressive_poll(app);
}

static int is_nifti_path(const char *path) {
    size_t length = strlen(path);
    if (length < 4) return 0;
    const char *extension = path + length - 4;
    if (tolower((unsigned char)extension[0]) == '.' &&
        tolower((unsigned char)extension[1]) == 'n' &&
        tolower((unsigned char)extension[2]) == 'i' &&
        tolower((unsigned char)extension[3]) == 'i') return 1;
    if (length < 7) return 0;
    extension = path + length - 7;
    return tolower((unsigned char)extension[0]) == '.' &&
           tolower((unsigned char)extension[1]) == 'n' &&
           tolower((unsigned char)extension[2]) == 'i' &&
           tolower((unsigned char)extension[3]) == 'i' &&
           tolower((unsigned char)extension[4]) == '.' &&
           tolower((unsigned char)extension[5]) == 'g' &&
           tolower((unsigned char)extension[6]) == 'z';
}

static void report_drop_error(App *app, const char *message, const char *path) {
    if (app->repl_out_count >= 200) return;
    const char *filename = strrchr(path, '/');
    filename = filename ? filename + 1 : path;
    snprintf(app->repl_output[app->repl_out_count++], 128, "%s: %.100s", message, filename);
}

static void collect_dropped_files(App *app) {
    if (!IsFileDropped()) return;

    FilePathList dropped = LoadDroppedFiles();
    app->drop_count = 0;
    for (unsigned int i = 0; i < dropped.count && app->drop_count < 10; i++) {
        const char *path = dropped.paths[i];
        if (is_nifti_path(path)) {
            snprintf(app->drop_paths[app->drop_count], sizeof(app->drop_paths[0]), "%s", path);
            app->drop_count++;
        } else report_drop_error(app, "Unsupported file (use .nii or .nii.gz)", path);
    }
    UnloadDroppedFiles(dropped);
}

static void initialize_active_buffers(App *app) {
    if (!app_init_buffers(app)) app->should_close = 1;
}

static void load_dropped_slots(App *app) {
    if (app->drop_count == 0 || app->pending_attach) return;

    int previous_count = app->num_slots;
    for (int i = 0; i < app->drop_count && app->num_slots < MAX_SLOTS; i++) {
        if (add_slot_from_file(app, app->drop_paths[i]) < 0)
            report_drop_error(app, "Could not load NIfTI image", app->drop_paths[i]);
    }
    app->drop_count = 0;
    if (app->num_slots > previous_count) {
        app_select_slot(app, app->num_slots - 1);
        app->active_panel_tab = 0;
        initialize_active_buffers(app);
    }
}

static int sidebar_row_at(const App *app, int mouse_y) {
    int thumbnail_size = app->sidebar_expanded ? 160 : 64;
    int text_lines = app->sidebar_expanded ? 3 : 1;
    int row_height = thumbnail_size + text_lines * 16 + 8;
    return (mouse_y - 8 + app->sidebar_scroll_y) / row_height;
}

static int handle_sidebar_press(App *app, int mouse_x, int mouse_y) {
    if (app->num_slots <= 1 || mouse_x >= app->sidebar_w || app->sctx_visible || app->sctx_block_click)
        return 0;
    if (mouse_x >= app->sidebar_w - 12) {
        app->sidebar_expanded = !app->sidebar_expanded;
        app->sidebar_w = app->sidebar_expanded ? 240 : 100;
        app->sidebar_scroll_y = 0;
        return 1;
    }
    if (app->sidebar_at_bottom) return 0;

    int slot = sidebar_row_at(app, mouse_y);
    if (slot >= 0 && slot < app->num_slots) {
        app->sidebar_state = 1;
        app->sidebar_drag_slot = slot;
        app->sidebar_drag_dst = slot;
        app->sidebar_drag_ox = mouse_x;
        app->sidebar_drag_oy = mouse_y;
    }
    return 0;
}

static void commit_sidebar_reorder(App *app) {
    int source = app->sidebar_drag_slot;
    int destination = app->sidebar_drag_dst;
    if (source == destination || destination < 0 || destination > app->num_slots) return;

    ImageSlot moved = app->slots[source];
    if (destination < source) {
        memmove(&app->slots[destination + 1], &app->slots[destination],
                (size_t)(source - destination) * sizeof(ImageSlot));
        app->slots[destination] = moved;
        app_select_slot(app, destination);
    } else {
        memmove(&app->slots[source], &app->slots[source + 1],
                (size_t)(destination - source - 1) * sizeof(ImageSlot));
        app->slots[destination - 1] = moved;
        app_select_slot(app, destination - 1);
    }
}

static void update_sidebar_drag(App *app, int mouse_x, int mouse_y) {
    if (IsMouseButtonReleased(MOUSE_LEFT_BUTTON)) {
        if (app->sidebar_state == 2) commit_sidebar_reorder(app);
        else if (app->sidebar_state == 1 && app->sidebar_drag_slot != app->active_slot)
            app_select_slot(app, app->sidebar_drag_slot);
        app->sidebar_state = 0;
        return;
    }
    if (app->sidebar_state == 1) {
        int dx = mouse_x - app->sidebar_drag_ox;
        int dy = mouse_y - app->sidebar_drag_oy;
        if (dx * dx + dy * dy >= 100) app->sidebar_state = 2;
    }
    if (app->sidebar_state != 2) return;

    app->sidebar_drag_mx = mouse_x;
    app->sidebar_drag_my = mouse_y;
    int row_height = (app->sidebar_expanded ? 160 : 64) + (app->sidebar_expanded ? 3 : 1) * 16 + 8;
    int destination = (mouse_y - 8 + app->sidebar_scroll_y + row_height / 2) / row_height;
    app->sidebar_drag_dst = destination < 0 ? 0 : destination > app->num_slots ? app->num_slots : destination;

    int edge_zone = 48;
    int max_scroll = 8 + app->num_slots * row_height - app->win_h;
    if (max_scroll < 0) max_scroll = 0;
    if (mouse_y < edge_zone) app->sidebar_scroll_y -= (edge_zone - mouse_y) / 4 + 1;
    else if (mouse_y > app->win_h - edge_zone)
        app->sidebar_scroll_y += (mouse_y - (app->win_h - edge_zone)) / 4 + 1;
    if (app->sidebar_scroll_y < 0) app->sidebar_scroll_y = 0;
    if (app->sidebar_scroll_y > max_scroll) app->sidebar_scroll_y = max_scroll;
}

static void calculate_layout(const App *app, FrameLayout *layout) {
    int sidebar_width = app->num_slots > 1 ? app->sidebar_w : 0;
    int main_width = app->win_w - sidebar_width;
    int column_width = main_width / 2;
    int row_height = app->win_h / 2;
    layout->axial = (Rectangle){sidebar_width, 0, column_width, row_height};
    layout->sagittal = (Rectangle){sidebar_width + column_width, 0, column_width, row_height};
    layout->coronal = (Rectangle){sidebar_width, row_height, column_width, row_height};
    layout->panel = (Rectangle){sidebar_width + column_width, row_height, column_width, row_height};
}

static void handle_panel_tab_input(App *app, Rectangle panel, Vector2 mouse, int mouse_pressed) {
    if (app->num_slots == 0 || !mouse_pressed) return;
    Rectangle tabs = {panel.x, panel.y, panel.width, 22};
    if (!CheckCollisionPointRec(mouse, tabs)) return;
    int tab = (int)((mouse.x - tabs.x) / (tabs.width / 6.0f));
    if (tab >= 0 && tab < 6) app->active_panel_tab = tab;
}

static void scrub_timeseries(App *app, Rectangle panel, int mouse_x, int mouse_y) {
    if (app->num_slots == 0 || app->active_panel_tab != 1) return;
    ImageSlot *slot = &app->slots[app->active_slot];
    if (slot->nt <= 1 || slot->loaded_t_count < slot->nt || !slot->ts_valid) return;

    /* Match the drawable plot area in draw_panel(). */
    int chart_x = (int)panel.x + 16;
    int chart_width = (int)panel.width - 32;
    int chart_height = 90;
    int chart_y = (int)panel.y + (int)panel.height - 100;
    if (mouse_x < chart_x || mouse_x >= chart_x + chart_width ||
        mouse_y < chart_y || mouse_y >= chart_y + chart_height) return;
    int timepoint = (int)((float)(mouse_x - chart_x) / (chart_width - 1) * (slot->nt - 1) + 0.5f);
    if (timepoint < 0) timepoint = 0;
    if (timepoint >= slot->nt) timepoint = slot->nt - 1;
    if (timepoint != slot->ct) {
        slot->ct = timepoint;
        app->dirty_slices = 1;
    }
}

static int update_navigation_crosshair(App *app, Rectangle navigation, int view,
                                       Vector2 mouse, int *x, int *y, int *z) {
    ImageSlot *slot = &app->slots[app->active_slot];
    if (navigation.width <= 0 || !CheckCollisionPointRec(mouse, navigation)) return 0;
    float fx = (mouse.x - navigation.x) / navigation.width;
    float fy = (mouse.y - navigation.y) / navigation.height;
    if (fx < 0 || fx > 1 || fy < 0 || fy > 1) return 0;

    if (view == 0) { *x = (int)(fx * slot->nx); *y = slot->ny - 1 - (int)(fy * slot->ny); }
    if (view == 1) { *y = slot->ny - 1 - (int)(fx * slot->ny); *z = slot->nz - 1 - (int)(fy * slot->nz); }
    if (view == 2) { *x = (int)(fx * slot->nx); *z = slot->nz - 1 - (int)(fy * slot->nz); }
    app->focus = view;
    return 1;
}

static void handle_viewport_input(App *app, const FrameLayout *layout, Vector2 mouse) {
    if (app->num_slots == 0 || !IsMouseButtonDown(MOUSE_LEFT_BUTTON) || app->sidebar_state != 0)
        return;
    ImageSlot *slot = &app->slots[app->active_slot];
    int x, y, z;
    app_get_effective_crosshair(app, &x, &y, &z);
    int navigation_hit = 0;
    if ((slot->zoom_sync ? app->zoom : slot->zoom) > 1.01) {
        Rectangle nav_axial = viewport_navigation_rect(app, 0, layout->axial);
        Rectangle nav_sagittal = viewport_navigation_rect(app, 1, layout->sagittal);
        Rectangle nav_coronal = viewport_navigation_rect(app, 2, layout->coronal);
        navigation_hit = update_navigation_crosshair(app, nav_axial, 0, mouse, &x, &y, &z) ||
                         update_navigation_crosshair(app, nav_sagittal, 1, mouse, &x, &y, &z) ||
                         update_navigation_crosshair(app, nav_coronal, 2, mouse, &x, &y, &z);
        if (navigation_hit) app_set_crosshair(app, x, y, z);
    }
    if (navigation_hit) return;
    if (CheckCollisionPointRec(mouse, layout->axial)) viewport_handle_click(app, 0, layout->axial, (int)mouse.x, (int)mouse.y);
    else if (CheckCollisionPointRec(mouse, layout->sagittal)) viewport_handle_click(app, 1, layout->sagittal, (int)mouse.x, (int)mouse.y);
    else if (CheckCollisionPointRec(mouse, layout->coronal)) viewport_handle_click(app, 2, layout->coronal, (int)mouse.x, (int)mouse.y);
}

static void rebuild_viewports(App *app) {
    if (app->num_slots == 0) return;
    if (app->dirty_slices || app->dirty_contrast) {
        extract_slices(app);
        extract_seg_slices(app);
        extract_ovl_slices(app);
        render_and_upload(app, app->force_texture_recreate);
        app->force_texture_recreate = 0;
        app->dirty_slices = 0;
        app->dirty_contrast = 0;
    }
    if (app->active_panel_tab == 1) extract_timeseries(app);
}

static void draw_frame(App *app, FrameLayout *layout) {
    BeginDrawing();
    ClearBackground((Color){30, 30, 30, 255});
    if (app->num_slots == 0) {
        draw_panel(app, (Rectangle){0, 0, (float)app->win_w, (float)app->win_h});
        EndDrawing();
        return;
    }
    render_viewport(app, 0, layout->axial, &layout->nav_axial);
    render_viewport(app, 1, layout->sagittal, &layout->nav_sagittal);
    render_viewport(app, 2, layout->coronal, &layout->nav_coronal);
    draw_panel(app, layout->panel);
    if (app->num_slots > 1)
        draw_sidebar(app, (Rectangle){0, 0, (float)app->sidebar_w, (float)app->win_h});
    EndDrawing();
}

static void process_deferred_actions(App *app) {
    if (app->pending_remove_slot >= 0 && app->pending_remove_slot < app->num_slots)
        app_remove_slot(app, app->pending_remove_slot);

    if (app->repl_pending_has_data && app->num_slots < MAX_SLOTS) {
        int slot = add_slot_from_pending(app);
        if (slot >= 0) {
            app_select_slot(app, slot);
            app->active_panel_tab = 0;
            initialize_active_buffers(app);
        }
    }
    if (app->repl_pending_load[0] && app->num_slots < MAX_SLOTS) {
        int slot = add_slot_from_file(app, app->repl_pending_load);
        if (slot >= 0) {
            app_select_slot(app, slot);
            app->active_panel_tab = 0;
            initialize_active_buffers(app);
            if (app->repl_out_count < 200)
                snprintf(app->repl_output[app->repl_out_count++], 128, "  loaded slot %d", slot);
        }
        app->repl_pending_load[0] = '\0';
        app->repl_pending_vol = NULL;
        app->repl_pending_has_data = 0;
    }
    if (app->drop_count > 0 && app->num_slots > 0 && app->pending_attach) {
        int is_segmentation = app->pending_attach == 1;
        for (int i = 0; i < app->drop_count; i++)
            add_attachment_to_slot(app, app->active_slot, app->drop_paths[i], is_segmentation);
        app->dirty_contrast = 1;
        app->drop_count = 0;
        app->pending_attach = 0;
    }
}

int app_run(App *app) {
    while (!WindowShouldClose() && !app->should_close) {
        update_window(app);
        collect_dropped_files(app);
        load_dropped_slots(app);
        process_hotkeys(app);

        Vector2 mouse = GetMousePosition();
        int mouse_pressed = IsMouseButtonPressed(MOUSE_LEFT_BUTTON);
        int mouse_down = IsMouseButtonDown(MOUSE_LEFT_BUTTON);
        if (mouse_pressed && !app->sctx_visible) app->sctx_block_click = 0;
        int sidebar_consumed = mouse_pressed && handle_sidebar_press(app, (int)mouse.x, (int)mouse.y);
        update_sidebar_drag(app, (int)mouse.x, (int)mouse.y);

        FrameLayout layout = {0};
        calculate_layout(app, &layout);
        handle_panel_tab_input(app, layout.panel, mouse, mouse_pressed);
        if (mouse_down && !sidebar_consumed) scrub_timeseries(app, layout.panel, (int)mouse.x, (int)mouse.y);
        if (mouse_down && !sidebar_consumed) handle_viewport_input(app, &layout, mouse);
        rebuild_viewports(app);
        draw_frame(app, &layout);
        process_deferred_actions(app);
    }
    return 0;
}
