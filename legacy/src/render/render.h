#ifndef VOXELBASE_RENDER_RENDER_H
#define VOXELBASE_RENDER_RENDER_H

#include "app.h"

void upload_texture(Texture2D *texture, const uint8_t *rgba, int width, int height,
                    int force_recreate);
void render_and_upload(App *app, int force_recreate);

#endif
