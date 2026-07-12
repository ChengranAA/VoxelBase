#ifndef VOXELBASE_APP_STATE_H
#define VOXELBASE_APP_STATE_H

#include "app.h"

void app_init_defaults(App *app);
int app_init_buffers(App *app);
int app_select_slot(App *app, int slot_index);
void app_get_effective_crosshair(const App *app, int *x, int *y, int *z);
void app_set_crosshair(App *app, int x, int y, int z);
int app_remove_slot(App *app, int slot_index);
void app_destroy(App *app);

#endif
