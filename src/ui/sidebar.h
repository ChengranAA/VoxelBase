#ifndef VOXELBASE_UI_SIDEBAR_H
#define VOXELBASE_UI_SIDEBAR_H

#include "app.h"

void generate_thumbnail(App *app, int slot_idx, int z_slice, int timepoint, int size);
void draw_sidebar(App *app, Rectangle bounds);

#endif
