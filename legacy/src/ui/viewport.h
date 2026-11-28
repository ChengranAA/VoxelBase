#ifndef VOXELBASE_UI_VIEWPORT_H
#define VOXELBASE_UI_VIEWPORT_H

#include "app.h"

void render_viewport(App *app, int viewport_id, Rectangle cell,
                     Rectangle *out_navigation_rect);
Rectangle viewport_navigation_rect(const App *app, int viewport_id, Rectangle cell);
void viewport_handle_click(App *app, int viewport_id, Rectangle cell,
                           int mouse_x, int mouse_y);

#endif
