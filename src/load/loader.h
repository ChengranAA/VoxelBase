#ifndef VOXELBASE_LOAD_LOADER_H
#define VOXELBASE_LOAD_LOADER_H

#include "app.h"
#include "cli/cli.h"

/* Progressive-load eligibility helpers. */
int voxelbase_is_gz_path(const char *path);
size_t voxelbase_raw_data_bytes(const nifti_image *nim);
int voxelbase_should_progressive_load(const nifti_image *nim, const char *path);
int voxelbase_progressive_uses_persistent_cache(const char *path);

void progressive_poll(App *app);
void progressive_cleanup_slot(ImageSlot *slot);
int load_slots(App *app, CliArgs *args);
int add_slot_from_file(App *app, const char *path);
int add_slot_from_pending(App *app);
int add_attachment_to_slot(App *app, int slot_idx, const char *path, int is_seg);

#endif
