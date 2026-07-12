#ifndef VOXELBASE_LOAD_PROGRESSIVE_LOADER_INTERNAL_H
#define VOXELBASE_LOAD_PROGRESSIVE_LOADER_INTERNAL_H

#include "load/loader.h"

/* Shared by ordinary and progressive file loading; not part of the public API. */
float *loader_convert_volume_float32(nifti_image *nim, ImageSlot *slot);
void loader_init_slot_metadata(ImageSlot *slot, nifti_image *nim, const char *path);

/* Starts with the first volume available and loads the remainder asynchronously. */
int progressive_load_slot(ImageSlot *slot, const char *path);

#endif
