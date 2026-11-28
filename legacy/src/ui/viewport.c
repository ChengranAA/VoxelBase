#include "ui/viewport.h"
#include "app_state.h"

static Rectangle fit_image(Rectangle bounds, int image_width, int image_height) {
    float aspect = (float)image_width / (float)image_height;
    float bounds_aspect = bounds.width / bounds.height;
    Rectangle fit = bounds;

    if (bounds_aspect > aspect) {
        fit.width = bounds.height * aspect;
        fit.x += (bounds.width - fit.width) / 2.0f;
    } else {
        fit.height = bounds.width / aspect;
        fit.y += (bounds.height - fit.height) / 2.0f;
    }
    return fit;
}

static int map_to_voxel(Rectangle bounds, int image_width, int image_height,
                        int mouse_x, int mouse_y, int *voxel_x, int *voxel_y) {
    Rectangle fit = fit_image(bounds, image_width, image_height);

    if (mouse_x < fit.x || mouse_x >= fit.x + fit.width ||
        mouse_y < fit.y || mouse_y >= fit.y + fit.height) return 0;

    float fraction_x = (mouse_x - fit.x) / fit.width;
    float fraction_y = (mouse_y - fit.y) / fit.height;
    *voxel_x = (int)(fraction_x * image_width);
    *voxel_y = (int)(fraction_y * image_height);
    if (*voxel_x < 0) *voxel_x = 0;
    if (*voxel_x >= image_width) *voxel_x = image_width - 1;
    if (*voxel_y < 0) *voxel_y = 0;
    if (*voxel_y >= image_height) *voxel_y = image_height - 1;
    return 1;
}

Rectangle viewport_navigation_rect(const App *app, int viewport_id, Rectangle cell) {
    const ImageSlot *slot = &app->slots[app->active_slot];
    int image_width, image_height;

    switch (viewport_id) {
    case 0: image_width = slot->nx; image_height = slot->ny; break;
    case 1: image_width = slot->ny; image_height = slot->nz; break;
    case 2: image_width = slot->nx; image_height = slot->nz; break;
    default: return (Rectangle){0, 0, 0, 0};
    }

    double zoom_level = slot->zoom_sync ? app->zoom : slot->zoom;
    if (zoom_level <= 1.01) return (Rectangle){0, 0, 0, 0};

    int preview_width = (int)(cell.width * 0.22f);
    int preview_height = (int)(cell.height * 0.22f);
    if (preview_width > 80) preview_width = 80;
    if (preview_height > 80) preview_height = 80;
    if (preview_width <= 24 || preview_height <= 24)
        return (Rectangle){0, 0, 0, 0};

    Rectangle preview = {cell.x + cell.width - preview_width - 8,
                         cell.y + cell.height - preview_height - 8,
                         preview_width, preview_height};
    return fit_image(preview, image_width, image_height);
}

void render_viewport(App *app, int viewport_id, Rectangle cell,
                     Rectangle *out_navigation_rect) {
    ImageSlot *slot = &app->slots[app->active_slot];
    int effective_x = slot->cross_sync ? app->cx : slot->cx;
    int effective_y = slot->cross_sync ? app->cy : slot->cy;
    int effective_z = slot->cross_sync ? app->cz : slot->cz;
    int image_width, image_height, crosshair_x, crosshair_y;
    const char *label;
    Texture2D texture;
    Color border_color = (app->focus == viewport_id)
        ? (Color){0, 200, 255, 255} : (Color){60, 60, 60, 255};

    switch (viewport_id) {
    case 0:
        image_width = slot->nx; image_height = slot->ny; texture = app->tex_axial;
        crosshair_x = effective_x; crosshair_y = slot->ny - 1 - effective_y;
        label = "AXIAL  (XY)"; break;
    case 1:
        image_width = slot->ny; image_height = slot->nz; texture = app->tex_sagittal;
        crosshair_x = slot->ny - 1 - effective_y; crosshair_y = slot->nz - 1 - effective_z;
        label = "SAGITTAL  (YZ)"; break;
    case 2:
        image_width = slot->nx; image_height = slot->nz; texture = app->tex_coronal;
        crosshair_x = effective_x; crosshair_y = slot->nz - 1 - effective_z;
        label = "CORONAL  (XZ)"; break;
    default:
        return;
    }

    *out_navigation_rect = (Rectangle){0, 0, 0, 0};
    DrawRectangleRec(cell, (Color){20, 20, 20, 255});
    DrawRectangleLinesEx(cell, 1, border_color);

    Rectangle image_bounds = {cell.x + 2, cell.y + 20, cell.width - 4, cell.height - 22};
    Rectangle fit = fit_image(image_bounds, image_width, image_height);
    fit.x = (float)(int)(fit.x + 0.5f);
    fit.y = (float)(int)(fit.y + 0.5f);
    fit.width = (float)(int)(fit.width + 0.5f);
    fit.height = (float)(int)(fit.height + 0.5f);

    double zoom_level = slot->zoom_sync ? app->zoom : slot->zoom;
    int source_x = 0, source_y = 0, source_width = image_width, source_height = image_height;

    if (texture.id > 0) {
        if (zoom_level > 1.01) {
            source_width = (int)(image_width / zoom_level);
            source_height = (int)(image_height / zoom_level);
            if (source_width < 1) source_width = 1;
            if (source_height < 1) source_height = 1;
            source_x = crosshair_x - source_width / 2;
            source_y = crosshair_y - source_height / 2;
            if (source_x < 0) source_x = 0;
            if (source_y < 0) source_y = 0;
            if (source_x + source_width > image_width) source_x = image_width - source_width;
            if (source_y + source_height > image_height) source_y = image_height - source_height;

            DrawTexturePro(texture, (Rectangle){source_x, source_y, source_width, source_height},
                           fit, (Vector2){0, 0}, 0, WHITE);
            DrawRectangleLinesEx(fit, 2, ORANGE);

            Rectangle preview_fit = viewport_navigation_rect(app, viewport_id, cell);
            if (preview_fit.width > 0) {
                DrawTexturePro(texture, (Rectangle){0, 0, image_width, image_height},
                               preview_fit, (Vector2){0, 0}, 0, WHITE);
                *out_navigation_rect = preview_fit;

                Rectangle zoom_box = {
                    preview_fit.x + (float)source_x / image_width * preview_fit.width,
                    preview_fit.y + (float)source_y / image_height * preview_fit.height,
                    (float)source_width / image_width * preview_fit.width,
                    (float)source_height / image_height * preview_fit.height
                };
                DrawRectangleLinesEx(zoom_box, 1, ORANGE);
                DrawRectangleLinesEx(preview_fit, 1, (Color){100, 100, 100, 255});
            }
        } else {
            DrawTexturePro(texture, (Rectangle){0, 0, image_width, image_height},
                           fit, (Vector2){0, 0}, 0, WHITE);
        }
    }

    int label_width = MeasureText(label, 10);
    DrawText(label, (int)(cell.x + (cell.width - label_width) / 2),
             (int)cell.y + 4, 10, (Color){180, 180, 180, 255});

    int rendered_x = (int)fit.x, rendered_y = (int)fit.y;
    int rendered_width = (int)fit.width, rendered_height = (int)fit.height;
    int rendered_crosshair_x = rendered_x +
        (((int)crosshair_x - source_x) * rendered_width + rendered_width / 2) / source_width;
    int rendered_crosshair_y = rendered_y +
        (((int)crosshair_y - source_y) * rendered_height + rendered_height / 2) / source_height;
    DrawLine(rendered_crosshair_x, rendered_y, rendered_crosshair_x,
             rendered_y + rendered_height, GREEN);
    DrawLine(rendered_x, rendered_crosshair_y, rendered_x + rendered_width,
             rendered_crosshair_y, GREEN);

    if (app->focus == viewport_id) {
        Rectangle focus_border = {cell.x + 2, cell.y + 2, cell.width - 4, cell.height - 4};
        DrawRectangleLinesEx(focus_border, 2, (Color){0, 200, 255, 255});
    }
}

void viewport_handle_click(App *app, int viewport_id, Rectangle cell,
                           int mouse_x, int mouse_y) {
    ImageSlot *slot = &app->slots[app->active_slot];
    int image_width, image_height;
    switch (viewport_id) {
    case 0: image_width = slot->nx; image_height = slot->ny; break;
    case 1: image_width = slot->ny; image_height = slot->nz; break;
    case 2: image_width = slot->nx; image_height = slot->nz; break;
    default: return;
    }

    Rectangle image_bounds = {cell.x + 2, cell.y + 20, cell.width - 4, cell.height - 22};
    int voxel_x, voxel_y;
    if (!map_to_voxel(image_bounds, image_width, image_height,
                      mouse_x, mouse_y, &voxel_x, &voxel_y)) return;

    app->focus = viewport_id;

    int effective_x, effective_y, effective_z;
    app_get_effective_crosshair(app, &effective_x, &effective_y, &effective_z);
    int crosshair_x, crosshair_y, crosshair_z;
    switch (viewport_id) {
    case 0:
        crosshair_x = voxel_x; crosshair_y = slot->ny - 1 - voxel_y; crosshair_z = effective_z;
        break;
    case 1:
        crosshair_x = effective_x; crosshair_y = slot->ny - 1 - voxel_x;
        crosshair_z = slot->nz - 1 - voxel_y;
        break;
    case 2:
        crosshair_x = voxel_x; crosshair_y = effective_y; crosshair_z = slot->nz - 1 - voxel_y;
        break;
    default:
        return;
    }

    app_set_crosshair(app, crosshair_x, crosshair_y, crosshair_z);
}
